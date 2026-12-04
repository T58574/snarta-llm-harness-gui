use crate::config::PrepareConfig;
use crate::sysmon::procs::{BYTES_PER_MIB, GpuProcessMemory, query_gpu_process_memory};
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};

#[cfg(windows)]
pub const SOFT_CLOSE_TIMEOUT_MS: u64 = 350;
#[cfg(windows)]
const POST_TERMINATE_SETTLE_MS: u64 = 180;
pub use crate::sysmon::set_process_high_priority;

pub const PROTECTED_SYSTEM_PROCS: &[&str] = &[
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "smss.exe",
    "winlogon.exe",
    "dwm.exe",
    "explorer.exe",
    "fontdrvhost.exe",
    "svchost.exe",
    "system",
    "registry",
    "amdfendrsr.exe",
    "amdrsserv.exe",
    "atieclxx.exe",
    "atiesrxx.exe",
    "cncmd.exe",
    "nvdisplay.container.exe",
    "conhost.exe",
    "windowsterminal.exe",
    "openconsole.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "snarta.exe",
    "textinputhost.exe",
    "ctfmon.exe",
    "sihost.exe",
    "taskhostw.exe",
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "runtimebroker.exe",
    "lockapp.exe",
    "applicationframehost.exe",
    "audiodg.exe",
    "smartscreen.exe",
    "securityhealthsystray.exe",
    "widgets.exe",
    "widgetservice.exe",
];

/// Processes that are shown in the cleanup list when they hold notable RAM/VRAM,
/// but stay unchecked by default so users don't accidentally kill active work tools
/// or self-respawning WebView hosts.
const CAUTION_UNCHECKED_BY_DEFAULT: &[&str] = &[
    "code.exe",
    "cursor.exe",
    "windsurf.exe",
    "zed.exe",
    "devenv.exe",
    "idea64.exe",
    "rustrover64.exe",
    "clion64.exe",
    "pycharm64.exe",
    "obs64.exe",
    "msedgewebview2.exe",
    "radeonsoftware.exe",
    "sharex.exe",
    "synapse.exe",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateReason {
    OrphanServer,
    KillList,
    VramHog,
    RamHog,
}

impl CandidateReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::OrphanServer => "хвост сервера",
            Self::KillList => "из списка",
            Self::VramHog => "VRAM",
            Self::RamHog => "RAM",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PrepareCandidate {
    pub pids: Vec<u32>,
    pub name: String,
    pub ram_mib: u64,
    pub vram_mib: u64,
    pub shared_vram_mib: u64,
    pub reason: CandidateReason,
    pub recommended: bool,
}

#[derive(Debug, Clone)]
pub struct PreparePlan {
    pub candidates: Vec<PrepareCandidate>,
    pub ram_used_mib: u64,
    pub ram_total_mib: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CloseReport {
    pub closed_pids: usize,
    pub remaining_pids: usize,
}

pub fn is_protected_process(
    name: &str,
    pid: u32,
    protected_pids: &[u32],
    never_list: &[String],
) -> bool {
    if pid <= 4 || protected_pids.contains(&pid) {
        return true;
    }
    let low = name.trim().to_ascii_lowercase();
    if PROTECTED_SYSTEM_PROCS.iter().any(|&p| p == low) {
        return true;
    }
    never_list
        .iter()
        .any(|n| n.trim().eq_ignore_ascii_case(&low))
}

pub fn is_caution_process(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    CAUTION_UNCHECKED_BY_DEFAULT.iter().any(|&p| p == low)
}

fn ancestor_pids(sys: &System, mut cur: u32) -> Vec<u32> {
    let mut out = vec![cur];
    for _ in 0..16 {
        let Some(p) = sys.process(Pid::from_u32(cur)) else {
            break;
        };
        let Some(parent) = p.parent() else {
            break;
        };
        let p_u32 = parent.as_u32();
        if p_u32 == 0 || out.contains(&p_u32) {
            break;
        }
        out.push(p_u32);
        cur = p_u32;
    }
    out
}

#[derive(Default)]
struct ProcessGroup {
    name: String,
    pids: Vec<u32>,
    vram_mib: u64,
    shared_vram_mib: u64,
    ram_mib: u64,
    orphan: bool,
}

pub fn scan_prepare_candidates(
    cfg: &PrepareConfig,
    active_srv_pid: Option<u32>,
) -> PreparePlan {
    let Ok(mut sys) = System::new() else {
        return PreparePlan {
            candidates: Vec::new(),
            ram_used_mib: 0,
            ram_total_mib: 0,
        };
    };
    sys.refresh_memory();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let ram_total_mib = sys.total_memory() / BYTES_PER_MIB;
    let ram_used_mib = sys.used_memory() / BYTES_PER_MIB;

    let gpu_map = query_gpu_process_memory();
    let mut protected_pids = ancestor_pids(&sys, std::process::id());
    if let Some(srv_pid) = active_srv_pid {
        protected_pids.push(srv_pid);
    }

    let min_vram = cfg.min_vram_mib.max(1);
    let min_ram = cfg.min_ram_mib.max(64);

    let mut groups: std::collections::BTreeMap<String, ProcessGroup> =
        std::collections::BTreeMap::new();

    for (pid, proc_info) in sys.processes() {
        let p_u32 = pid.as_u32();
        let name = proc_info.name().to_string_lossy().into_owned();
        if is_protected_process(&name, p_u32, &protected_pids, &cfg.never_list) {
            continue;
        }
        let low = name.to_ascii_lowercase();
        let (gpu, r) = (gpu_map.get(&p_u32), proc_info.memory() / BYTES_PER_MIB);
        let v = gpu.map_or(0, GpuProcessMemory::dedicated_mib);
        let sv = gpu.map_or(0, GpuProcessMemory::shared_mib);
        let entry = groups.entry(low.clone()).or_insert_with(|| ProcessGroup {
            name,
            ..Default::default()
        });
        entry.pids.push(p_u32);
        entry.vram_mib += v;
        entry.shared_vram_mib += sv;
        entry.ram_mib += r;
        if low == "llama-server.exe" && active_srv_pid != Some(p_u32) {
            entry.orphan = true;
        }
    }

    let mut candidates = Vec::new();
    for (low, grp) in groups {
        if grp.pids.is_empty() {
            continue;
        }
        let in_kill_list = cfg
            .kill_list
            .iter()
            .any(|k| k.trim().eq_ignore_ascii_case(&low));

        let reason = if grp.orphan {
            Some(CandidateReason::OrphanServer)
        } else if in_kill_list && (grp.vram_mib > 0 || grp.ram_mib >= 32) {
            Some(CandidateReason::KillList)
        } else if grp.vram_mib >= min_vram {
            Some(CandidateReason::VramHog)
        } else if grp.ram_mib >= min_ram {
            Some(CandidateReason::RamHog)
        } else {
            None
        };

        if let Some(reason) = reason {
            let caution = is_caution_process(&grp.name);
            let recommended = match reason {
                CandidateReason::OrphanServer => true,
                CandidateReason::KillList => !caution,
                CandidateReason::VramHog => !caution,
                CandidateReason::RamHog => false,
            };
            candidates.push(PrepareCandidate {
                pids: grp.pids,
                name: grp.name,
                ram_mib: grp.ram_mib,
                vram_mib: grp.vram_mib,
                shared_vram_mib: grp.shared_vram_mib,
                reason,
                recommended,
            });
        }
    }

    candidates.sort_by_key(|c| {
        std::cmp::Reverse((
            u8::from(c.reason == CandidateReason::OrphanServer),
            c.vram_mib,
            c.shared_vram_mib,
            c.ram_mib,
        ))
    });

    PreparePlan {
        candidates,
        ram_used_mib,
        ram_total_mib,
    }
}

#[cfg(windows)]
fn filter_alive_pids(sys: &mut System, pids: &[u32]) -> Vec<u32> {
    if pids.is_empty() {
        return Vec::new();
    }
    let targets: Vec<Pid> = pids.iter().map(|&p| Pid::from_u32(p)).collect();
    sys.refresh_processes(ProcessesToUpdate::Some(&targets), true);
    pids.iter()
        .copied()
        .filter(|&p| sys.process(Pid::from_u32(p)).is_some())
        .collect()
}

#[cfg(windows)]
pub fn close_processes_fast(pids: &[u32]) -> CloseReport {
    use std::collections::HashSet;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    if pids.is_empty() {
        return CloseReport::default();
    }

    let my_pid = std::process::id();
    let target_set: HashSet<u32> = pids
        .iter()
        .copied()
        .filter(|&pid| pid > 4 && pid != my_pid)
        .collect();

    if target_set.is_empty() {
        return CloseReport::default();
    }

    // 1. Single pass: post WM_CLOSE to all windows belonging to target PIDs simultaneously
    unsafe extern "system" fn enum_all_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        unsafe {
            let mut win_pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut win_pid);
            let set = &*(lparam as *const HashSet<u32>);
            if set.contains(&win_pid) {
                let _ = PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            1
        }
    }

    unsafe {
        let set_ptr = &target_set as *const HashSet<u32> as isize;
        let _ = EnumWindows(Some(enum_all_cb), set_ptr);
    }

    let Ok(mut sys) = System::new() else {
        return CloseReport::default();
    };

    // 2. Wait up to SOFT_CLOSE_TIMEOUT_MS in a single batched refresh per tick
    let deadline = Instant::now() + Duration::from_millis(SOFT_CLOSE_TIMEOUT_MS);
    let mut remaining: Vec<u32> = target_set.iter().copied().collect();

    while Instant::now() < deadline && !remaining.is_empty() {
        remaining = filter_alive_pids(&mut sys, &remaining);
        if remaining.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }

    // 3. Force terminate any remaining stubborn or windowless processes
    let had_forced = !remaining.is_empty();
    for &pid in &remaining {
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }

    // 4. Brief settle so OS & GPU driver reclaim dedicated VRAM before UI rescans
    if had_forced {
        let settle_deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < settle_deadline && !remaining.is_empty() {
            remaining = filter_alive_pids(&mut sys, &remaining);
            if remaining.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
    }
    thread::sleep(Duration::from_millis(POST_TERMINATE_SETTLE_MS));

    let still_alive = filter_alive_pids(&mut sys, &target_set.iter().copied().collect::<Vec<_>>());
    let remaining_pids = still_alive.len();
    let closed_pids = target_set.len().saturating_sub(remaining_pids);
    CloseReport {
        closed_pids,
        remaining_pids,
    }
}

#[cfg(not(windows))]
pub fn close_processes_fast(pids: &[u32]) -> CloseReport {
    CloseReport {
        closed_pids: pids.len(),
        remaining_pids: 0,
    }
}
