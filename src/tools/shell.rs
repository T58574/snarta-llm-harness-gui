use crate::tools::security::is_dangerous_command;
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub const EXEC_TIMEOUT_SECS: u64 = 30;
pub const MAX_EXEC_OUTPUT_BYTES: u64 = 32_768;
pub const MAX_HEAD_LINES: usize = 60;
pub const MAX_TAIL_LINES: usize = 60;

pub type JobKiller = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

#[allow(dead_code)]
pub struct BackgroundJob {
    pub id: String,
    pub command: String,
    pub start_time: Instant,
    pub stdout_buf: Arc<Mutex<String>>,
    pub is_finished: Arc<AtomicBool>,
    pub exit_status: Arc<Mutex<Option<i32>>>,
    pub killer: JobKiller,
}

pub struct ShellJobManager {
    jobs: Mutex<HashMap<String, Arc<BackgroundJob>>>,
    next_id: Mutex<u64>,
}

impl Default for ShellJobManager {
    fn default() -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            next_id: Mutex::new(1),
        }
    }
}

impl ShellJobManager {
    pub fn global() -> &'static ShellJobManager {
        static MANAGER: OnceLock<ShellJobManager> = OnceLock::new();
        MANAGER.get_or_init(ShellJobManager::default)
    }

    pub fn start_job(&self, cwd: &Path, command: &str) -> io::Result<String> {
        let sanitized = sanitize_shell_command(command);
        if let Some(pat) = is_dangerous_command(&sanitized) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("command blocked by safety filter (pattern: '{pat}')"),
            ));
        }

        let id = {
            let mut counter = self.next_id.lock().unwrap();
            let id = format!("job-{}", *counter);
            *counter += 1;
            id
        };

        let prog = if cfg!(windows) { "powershell" } else { "sh" };
        let win_args = ["-NoProfile", "-NonInteractive", "-Command", sanitized.as_str()];
        let unix_args = ["-c", sanitized.as_str()];
        let args: &[&str] = if cfg!(windows) {
            &win_args
        } else {
            &unix_args
        };

        let mut cmd = Command::new(prog);
        cmd.current_dir(cwd)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn()?;
        let child_pid = child.id();

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let stdout_buf = Arc::new(Mutex::new(String::new()));
        let is_finished = Arc::new(AtomicBool::new(false));
        let exit_status = Arc::new(Mutex::new(None));

        const MAX_JOB_OUTPUT_BYTES: usize = 1024 * 1024;
        let out_handle = stdout.map(|mut so| {
            let buf = Arc::clone(&stdout_buf);
            thread::spawn(move || {
                let mut chunk = [0u8; 4096];
                while let Ok(n) = so.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let text = decode_shell_output(&chunk[..n]);
                    if let Ok(mut g) = buf.lock()
                        && g.len() < MAX_JOB_OUTPUT_BYTES {
                            let rem = MAX_JOB_OUTPUT_BYTES - g.len();
                            if text.len() <= rem {
                                g.push_str(&text);
                            } else {
                                let mut cut = rem;
                                while cut > 0 && !text.is_char_boundary(cut) {
                                    cut -= 1;
                                }
                                g.push_str(&text[..cut]);
                                g.push_str("\n... [output truncated at 1 MiB]\n");
                            }
                        }
                }
            })
        });

        let err_handle = stderr.map(|mut se| {
            let buf = Arc::clone(&stdout_buf);
            thread::spawn(move || {
                let mut chunk = [0u8; 4096];
                let mut wrote_header = false;
                while let Ok(n) = se.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let text = decode_shell_output(&chunk[..n]);
                    if let Ok(mut g) = buf.lock()
                        && g.len() < MAX_JOB_OUTPUT_BYTES {
                            if !wrote_header {
                                if !g.is_empty() {
                                    g.push_str("\n[stderr]\n");
                                }
                                wrote_header = true;
                            }
                            let rem = MAX_JOB_OUTPUT_BYTES.saturating_sub(g.len());
                            if text.len() <= rem {
                                g.push_str(&text);
                            } else {
                                let mut cut = rem;
                                while cut > 0 && !text.is_char_boundary(cut) {
                                    cut -= 1;
                                }
                                g.push_str(&text[..cut]);
                            }
                        }
                }
            })
        });

        let fin_clone = Arc::clone(&is_finished);
        let status_clone = Arc::clone(&exit_status);
        thread::spawn(move || {
            let status = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
            if let Some(h) = out_handle {
                let _ = h.join();
            }
            if let Some(h) = err_handle {
                let _ = h.join();
            }
            if let Ok(mut code_guard) = status_clone.lock() {
                *code_guard = Some(status);
            }
            fin_clone.store(true, Ordering::SeqCst);
        });

        let killer_fn: JobKiller = Arc::new(Mutex::new(Some(Box::new(move || {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                let _ = Command::new("taskkill")
                    .args(["/PID", &child_pid.to_string(), "/T", "/F"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output();
            }
            #[cfg(not(windows))]
            {
                let _ = Command::new("kill")
                    .args(["-9", &child_pid.to_string()])
                    .output();
            }
        }))));

        let job = Arc::new(BackgroundJob {
            id: id.clone(),
            command: command.to_string(),
            start_time: Instant::now(),
            stdout_buf,
            is_finished,
            exit_status,
            killer: killer_fn,
        });

        if let Ok(mut map) = self.jobs.lock() {
            map.insert(id.clone(), job);
        }

        Ok(id)
    }

    pub fn read_output(
        &self,
        job_id: &str,
        byte_cursor: usize,
    ) -> io::Result<(String, usize, bool, Option<i32>)> {
        let job = {
            let map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            map.get(job_id).cloned().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Задача '{job_id}' не найдена"),
                )
            })?
        };

        let is_done = job.is_finished.load(Ordering::SeqCst);
        let exit_code = *job
            .exit_status
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let full = job
            .stdout_buf
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        let available = full.len();
        let chunk = if byte_cursor >= available {
            String::new()
        } else {
            let mut start = byte_cursor;
            while !full.is_char_boundary(start) && start < available {
                start += 1;
            }
            full[start..].to_string()
        };

        Ok((strip_ansi_codes(&chunk), available, is_done, exit_code))
    }

    pub fn kill_job(&self, job_id: &str) -> io::Result<String> {
        let job = {
            let map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            map.get(job_id).cloned().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Задача '{job_id}' не найдена"),
                )
            })?
        };

        if let Ok(mut k) = job.killer.lock()
            && let Some(kill) = k.take()
        {
            kill();
        }
        job.is_finished.store(true, Ordering::SeqCst);
        Ok(format!("Фоновая задача '{job_id}' остановлена."))
    }
}

/// Decodes raw bytes from a child shell process into UTF-8.
/// Tries strict UTF-8 first, then Windows OEM codepage (e.g. CP866 on Russian Windows)
/// so PowerShell error messages are never silently dropped or garbled.
pub fn decode_shell_output(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    #[cfg(windows)]
    {
        if let Some(decoded) = decode_windows_oem(bytes) {
            return decoded;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(windows)]
fn decode_windows_oem(bytes: &[u8]) -> Option<String> {
    const CP_OEMCP: u32 = 1;
    unsafe extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            dw_flags: u32,
            lp_multi_byte_str: *const u8,
            cb_multi_byte: i32,
            lp_wide_char_str: *mut u16,
            cch_wide_char: i32,
        ) -> i32;
    }

    let len = i32::try_from(bytes.len()).ok()?;
    let wide_len = unsafe {
        MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0)
    };
    if wide_len <= 0 {
        return None;
    }
    let mut wide = vec![0u16; wide_len as usize];
    let written = unsafe {
        MultiByteToWideChar(
            CP_OEMCP,
            0,
            bytes.as_ptr(),
            len,
            wide.as_mut_ptr(),
            wide_len,
        )
    };
    if written <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&wide[..written as usize]))
}

fn strip_ascii_prefix_word<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() {
        return None;
    }
    let (head, tail) = s.split_at(prefix.len());
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    if tail.is_empty() || tail.starts_with(char::is_whitespace) {
        Some(tail)
    } else {
        None
    }
}

pub fn sanitize_shell_command(command: &str) -> String {
    let mut cmd = command.trim();

    // 1. Unwrap redundant nested powershell/pwsh invocation, e.g.
    // powershell -NoProfile -Command "..." or PowerShell.exe -ExecutionPolicy Bypass -c "..."
    if let Some(rest) = strip_ascii_prefix_word(cmd, "powershell.exe")
        .or_else(|| strip_ascii_prefix_word(cmd, "powershell"))
        .or_else(|| strip_ascii_prefix_word(cmd, "pwsh.exe"))
        .or_else(|| strip_ascii_prefix_word(cmd, "pwsh"))
    {
        let mut tokens = rest.trim_start();
        while tokens.starts_with('-') {
            if let Some(idx) = tokens.find(char::is_whitespace) {
                let flag = &tokens[..idx];
                tokens = tokens[idx..].trim_start();
                if flag.eq_ignore_ascii_case("-command") || flag.eq_ignore_ascii_case("-c") {
                    break;
                }
                // Flags that take a separate value token (e.g. -ExecutionPolicy Bypass)
                if (flag.eq_ignore_ascii_case("-executionpolicy")
                    || flag.eq_ignore_ascii_case("-ep")
                    || flag.eq_ignore_ascii_case("-windowstyle")
                    || flag.eq_ignore_ascii_case("-w")
                    || flag.eq_ignore_ascii_case("-inputformat")
                    || flag.eq_ignore_ascii_case("-outputformat"))
                    && !tokens.starts_with('-')
                    && let Some(val_end) = tokens.find(char::is_whitespace)
                {
                    tokens = tokens[val_end..].trim_start();
                }
            } else {
                break;
            }
        }
        let inner = tokens.trim();
        if (inner.starts_with('"') && inner.ends_with('"'))
            || (inner.starts_with('\'') && inner.ends_with('\''))
        {
            if inner.len() >= 2 {
                cmd = &inner[1..inner.len() - 1];
            }
        } else if !inner.is_empty() {
            cmd = inner;
        }
    }

    // 2. Windows PowerShell 5.1 rejects '&&' (ParserError: The token '&&' is not a valid statement separator).
    // Normalize ' && ' to '; ' so chaining commands succeeds cleanly.
    if cfg!(windows) {
        cmd.replace(" && ", "; ")
    } else {
        cmd.to_string()
    }
}

pub fn run_exec_cmd(cwd: &Path, command: &str, max_bytes: u64) -> io::Result<String> {
    let sanitized = sanitize_shell_command(command);
    if let Some(pat) = is_dangerous_command(&sanitized) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("команда заблокирована фильтром безопасности (паттерн: '{pat}')"),
        ));
    }

    let prog = if cfg!(windows) { "powershell" } else { "sh" };
    let win_args = ["-NoProfile", "-NonInteractive", "-Command", sanitized.as_str()];
    let unix_args = ["-c", sanitized.as_str()];
    let args: &[&str] = if cfg!(windows) {
        &win_args
    } else {
        &unix_args
    };

    let mut cmd = Command::new(prog);
    cmd.current_dir(cwd)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;

    // Read raw bytes instead of read_to_string: on Windows, PowerShell 5.1 writes
    // localized errors in OEM codepage (e.g. CP866), which would cause read_to_string
    // to fail with InvalidData and silently wipe the buffer to empty.
    let out_handle = child.stdout.take().map(|mut s| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = s.read_to_end(&mut bytes);
            decode_shell_output(&bytes)
        })
    });
    let err_handle = child.stderr.take().map(|mut s| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = s.read_to_end(&mut bytes);
            decode_shell_output(&bytes)
        })
    });

    let deadline = Instant::now() + Duration::from_secs(EXEC_TIMEOUT_SECS);
    let exit_status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("command timed out ({EXEC_TIMEOUT_SECS}s)"),
            ));
        }
        thread::sleep(Duration::from_millis(50));
    };

    let out = out_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    let err = err_handle.and_then(|h| h.join().ok()).unwrap_or_default();

    let failed = !exit_status.success();
    let exit_code = exit_status.code();

    let res = match (out.is_empty(), err.is_empty()) {
        (true, true) => {
            if failed {
                let code_str = exit_code.map_or_else(|| "unknown".to_string(), |c| c.to_string());
                return Err(io::Error::other(format!(
                    "command failed with exit code {code_str} (no output)"
                )));
            }
            return Ok("(completed with no output)".into());
        }
        (false, true) => out,
        (true, false) => err,
        (false, false) => format!("{out}\n[stderr]\n{err}"),
    };

    let cleaned = strip_ansi_codes(&res);
    let effective_max = max_bytes.min(MAX_EXEC_OUTPUT_BYTES) as usize;
    let mut final_out = truncate_head_tail(&cleaned, effective_max);
    if failed {
        let code_str = exit_code.map_or_else(|| "unknown".to_string(), |c| c.to_string());
        final_out.push_str(&format!("\n[exit code: {code_str}]"));
    }
    Ok(final_out)
}

/// Strips ANSI CSI/OSC escape sequences (colors, cursor movement, hyperlinks) from terminal output
/// so local models don't waste context tokens on escape noise.
pub fn strip_ansi_codes(input: &str) -> String {
    if !input.contains('\x1b') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                // CSI: ESC [ ... final_byte (0x40..=0x7E)
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: ESC ] ... BEL or ESC \
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => break,
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn truncate_head_tail(content: &str, max_bytes: usize) -> String {
    if content.len() <= max_bytes {
        return content.to_string();
    }

    let lines: Vec<&str> = content.lines().collect();
    if lines.len() > (MAX_HEAD_LINES + MAX_TAIL_LINES) {
        let head = &lines[..MAX_HEAD_LINES];
        let tail = &lines[lines.len() - MAX_TAIL_LINES..];
        let skipped = lines.len() - (MAX_HEAD_LINES + MAX_TAIL_LINES);
        let candidate = format!(
            "{}\n\n... [omitted {skipped} lines] ...\n\n{}",
            head.join("\n"),
            tail.join("\n")
        );
        if candidate.len() <= max_bytes {
            return candidate;
        }
    }

    // Byte-level head+tail truncation so final compiler/test errors at the end are preserved.
    let head_budget = (max_bytes * 40) / 100;
    let tail_budget = (max_bytes * 55) / 100;
    let mut head_end = head_budget.min(content.len());
    while head_end > 0 && !content.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = content.len().saturating_sub(tail_budget);
    while tail_start < content.len() && !content.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    if head_end >= tail_start {
        let mut cut = max_bytes.min(content.len());
        while cut > 0 && !content.is_char_boundary(cut) {
            cut -= 1;
        }
        return format!("{}\n... [truncated]", &content[..cut]);
    }
    let omitted_bytes = tail_start.saturating_sub(head_end);
    format!(
        "{}\n\n... [omitted {omitted_bytes} bytes] ...\n\n{}",
        &content[..head_end],
        &content[tail_start..]
    )
}
