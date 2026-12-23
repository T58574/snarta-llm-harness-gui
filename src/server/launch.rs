use crate::log::rotate_if_needed;
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs::OpenOptions, path::Path, thread};

pub const HEALTH_POLL_INTERVAL_MS: u64 = 350;

static LAST_SERVER_GEN_TPS_BITS: AtomicU64 = AtomicU64::new(0);

pub fn latest_server_gen_tps() -> f64 {
    f64::from_bits(LAST_SERVER_GEN_TPS_BITS.load(Ordering::Relaxed))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerTelemetry {
    pub offloaded_layers: Option<(u32, u32)>,
    pub model_buffer_mib: Option<f64>,
    pub kv_buffer_mib: Option<f64>,
    pub compute_buffer_mib: Option<f64>,
    pub n_ctx_slot: Option<u32>,
    pub server_listening: bool,
    pub last_gen_tps: Option<f64>,
}

pub struct ManagedServer {
    child: Child,
    pub pid: u32,
    #[cfg(windows)]
    job_handle: isize,
}

impl ManagedServer {
    pub fn spawn(
        server_exe: &Path,
        args: &[String],
        api_key: &str,
        log_path: &Path,
        log_max_bytes: u64,
    ) -> io::Result<Self> {
        let cmd_str = crate::server::args::format_cmd(server_exe, args);
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = rotate_if_needed(log_path, log_max_bytes);
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
            let _ = writeln!(f, "[snarta] starting llama-server: {cmd_str}");
        }

        let work_dir = server_exe.parent().unwrap_or_else(|| Path::new("."));
        let mut cmd = Command::new(server_exe);
        cmd.current_dir(work_dir)
            .args(args)
            .env("LLAMA_API_KEY", api_key)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
                    let _ = writeln!(f, "[snarta] failed to spawn llama-server: {e}");
                }
                return Err(e);
            }
        };

        let pid = child.id();
        #[cfg(windows)]
        let job_handle = match attach_kill_on_close_job(&child) {
            Ok(h) => h,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };

        let telemetry = Arc::new(Mutex::new(ServerTelemetry::default()));
        let log_lock = Arc::new(Mutex::new(()));
        for s in [
            child.stdout.take().map(|s| Box::new(s) as _),
            child.stderr.take().map(|s| Box::new(s) as _),
        ]
        .into_iter()
        .flatten()
        {
            spawn_log_reader(
                s,
                log_path.to_path_buf(),
                log_max_bytes,
                Arc::clone(&telemetry),
                Arc::clone(&log_lock),
            );
        }
        Ok(Self {
            child,
            pid,
            #[cfg(windows)]
            job_handle,
        })
    }

    pub fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        self.child.try_wait()
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        #[cfg(windows)]
        if self.job_handle != 0 {
            unsafe {
                let _ = windows_sys::Win32::Foundation::CloseHandle(self.job_handle as *mut _);
            }
            self.job_handle = 0;
        }
    }
}

impl Drop for ManagedServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_log_reader(
    s: Box<dyn io::Read + Send>,
    log_path: std::path::PathBuf,
    max: u64,
    t: Arc<Mutex<ServerTelemetry>>,
    log_lock: Arc<Mutex<()>>,
) {
    thread::spawn(move || {
        for line in BufReader::new(s).lines().map_while(Result::ok) {
            if is_suppressed_server_warning(&line) {
                continue;
            }
            if let Ok(mut guard) = t.lock() {
                parse_telemetry_line(&line, &mut guard);
            }
            let _guard = log_lock.lock().unwrap_or_else(|e| e.into_inner());
            let _ = rotate_if_needed(&log_path, max);
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_path) {
                let _ = writeln!(f, "{line}");
            }
        }
    });
}

pub fn is_suppressed_server_warning(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("gemma4assistant requires ctx_other to be set")
        || lower.contains("failed to measure the memory of the extra model")
        || lower.contains("override 'tokenizer.ggml.add_bos_token'")
        || lower.contains("control-looking token:")
        || lower.contains("is a normal token here, removing it from eog list")
}

pub fn parse_telemetry_line(line: &str, t: &mut ServerTelemetry) {
    let lower = line.to_ascii_lowercase();
    if let Some(pos) = lower.find("offloaded ")
        && let Some((a_str, after)) = lower[pos + 10..].split_once('/')
    {
        let end = after
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(after.len());
        if let (Ok(a), Ok(b)) = (a_str.parse::<u32>(), after[..end].parse::<u32>()) {
            t.offloaded_layers = Some((a, b));
        }
    }

    if (lower.contains("rocm0") || lower.contains("vulkan0"))
        && lower.contains("buffer size")
        && let Some(mib) = extract_mib_after_equals(line)
    {
        if lower.contains("model buffer") {
            t.model_buffer_mib = Some(mib);
        } else if lower.contains("kv buffer") {
            t.kv_buffer_mib = Some(mib);
        } else if lower.contains("compute buffer") {
            t.compute_buffer_mib = Some(mib);
        }
    }

    if let Some(pos) = lower.find("n_ctx_slot")
        && let Some((_, tail)) = lower[pos..].split_once('=')
    {
        let s = tail.trim();
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        if let Ok(val) = s[..end].parse::<u32>() {
            t.n_ctx_slot = Some(val);
        }
    }

    if lower.contains("eval time =")
        && !lower.contains("prompt eval time")
        && let Some(tps) = extract_tokens_per_second(&lower)
        && tps > 0.0
    {
        t.last_gen_tps = Some(tps);
        LAST_SERVER_GEN_TPS_BITS.store(tps.to_bits(), Ordering::Relaxed);
    }

    if lower.contains("server is listening on") || lower.contains("starting the main loop") {
        t.server_listening = true;
    }
}

fn extract_tokens_per_second(lower_line: &str) -> Option<f64> {
    let idx = lower_line.find("tokens per second")?;
    let before = lower_line[..idx].trim_end();
    let num_str = before.rsplit_once(|c: char| c.is_whitespace() || c == '(' || c == ',')
        .map(|(_, s)| s)
        .unwrap_or(before);
    num_str.parse::<f64>().ok()
}

fn extract_mib_after_equals(line: &str) -> Option<f64> {
    let (_, tail) = line.rsplit_once('=')?;
    tail.split_whitespace().next()?.parse::<f64>().ok()
}

pub fn generate_ephemeral_api_key() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    fill_os_random(&mut bytes)?;
    let mut hex = String::with_capacity(7 + bytes.len() * 2);
    hex.push_str("snarta_");
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

#[cfg(unix)]
fn fill_os_random(buf: &mut [u8]) -> io::Result<()> {
    use std::io::Read as _;
    let mut f = std::fs::File::open("/dev/urandom")?;
    f.read_exact(buf)
}

#[cfg(windows)]
fn fill_os_random(buf: &mut [u8]) -> io::Result<()> {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn SystemFunction036(random_buffer: *mut u8, random_buffer_length: u32) -> u8;
    }
    let ok = unsafe { SystemFunction036(buf.as_mut_ptr(), buf.len() as u32) };
    if ok == 0 {
        return Err(io::Error::other("Windows CSPRNG (RtlGenRandom) failed"));
    }
    Ok(())
}

pub fn format_host_for_url(host: &str) -> String {
    let h = host.trim();
    if h.contains(':') && !h.starts_with('[') && !h.ends_with(']') {
        format!("[{h}]")
    } else {
        h.to_string()
    }
}

pub fn local_http_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into()
}

pub fn is_server_healthy(host: &str, port: u16, api_key: Option<&str>) -> bool {
    if !crate::config::is_loopback_host(host) {
        return false;
    }
    let url = format!("http://{}:{port}/health", format_host_for_url(host));
    let agent = local_http_agent(Duration::from_secs(2));
    let mut req = agent.get(&url);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.header("Authorization", &format!("Bearer {key}"));
    }
    req.call().is_ok_and(|r| r.status().as_u16() == 200)
}

pub fn wait_until_healthy_cancellable(
    srv: &mut ManagedServer,
    host: &str,
    port: u16,
    api_key: &str,
    timeout_secs: u64,
    should_cancel: &dyn Fn() -> bool,
) -> io::Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(timeout_secs) {
        if should_cancel() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "server startup cancelled",
            ));
        }
        if let Some(s) = srv.try_wait()? {
            return Err(io::Error::other(format!("llama-server exited with {s}")));
        }
        if is_server_healthy(host, port, Some(api_key)) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(HEALTH_POLL_INTERVAL_MS));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!("llama-server health timeout ({timeout_secs}s)"),
    ))
}

#[cfg(windows)]
fn attach_kill_on_close_job(child: &Child) -> io::Result<isize> {
    use std::mem::{size_of, zeroed};
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::*;

    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ptr = &info as *const _ as *const _;
        let sz = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, ptr, sz) == 0 {
            let err = io::Error::last_os_error();
            let _ = CloseHandle(job);
            return Err(err);
        }
        if AssignProcessToJobObject(job, child.as_raw_handle() as *mut _) == 0 {
            let _ = CloseHandle(job);
            return Ok(0);
        }
        Ok(job as isize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stream_telemetry_lines() {
        let mut t = ServerTelemetry::default();
        parse_telemetry_line("load_tensors: offloaded 65/65 layers to GPU", &mut t);
        parse_telemetry_line("llama_kv_cache: ROCm0 KV buffer size = 512.00 MiB", &mut t);
        parse_telemetry_line("slot 0 : n_ctx_slot = 32768", &mut t);
        assert_eq!(t.offloaded_layers, Some((65, 65)));
        assert_eq!(t.kv_buffer_mib, Some(512.0));
        assert_eq!(t.n_ctx_slot, Some(32768));
    }

    #[test]
    fn generates_unique_high_entropy_api_keys() {
        let k1 = generate_ephemeral_api_key().unwrap();
        let k2 = generate_ephemeral_api_key().unwrap();
        assert_ne!(k1, k2);
        assert!(k1.starts_with("snarta_"));
        assert_eq!(k1.len(), 7 + 64);
        assert!(k1[7..].chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn does_not_suppress_security_cors_warning() {
        assert!(!is_suppressed_server_warning(
            "security: no api key is set and cors allows all origins"
        ));
    }

    #[test]
    fn health_check_sends_bearer_header_on_loopback() {
        use std::io::Read as _;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            req
        });

        assert!(is_server_healthy("127.0.0.1", port, Some("snarta_secret123")));
        let received = handle.join().unwrap();
        assert!(
            received
                .to_ascii_lowercase()
                .contains("authorization: bearer snarta_secret123"),
            "missing bearer header in request: {received}"
        );
        assert!(!is_server_healthy("0.0.0.0", port, Some("snarta_secret123")));
    }
}
