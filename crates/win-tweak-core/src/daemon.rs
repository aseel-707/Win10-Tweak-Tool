use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::ProcessStatus::{EmptyWorkingSet, EnumProcesses};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetExitCodeProcess, GetPriorityClass, GetProcessTimes, OpenProcess,
    SetPriorityClass, HIGH_PRIORITY_CLASS, PROCESS_CREATION_FLAGS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA,
    REALTIME_PRIORITY_CLASS,
};

pub const DEFAULT_KNOWN_GAMES: &[&str] = &[
    "cs2.exe",
    "valorant-win64-shipping.exe",
    "valorant.exe",
    "fortniteclient-win64-shipping.exe",
    "r5apex.exe",
    "overwatch.exe",
    "dota2.exe",
    "league of legends.exe",
    "leagueclientux.exe",
    "gta5.exe",
    "cod.exe",
    "rainbowsix.exe",
    "rocketleague.exe",
    "tslgame.exe",
    "pubg.exe",
    "destiny2.exe",
    "rustclient.exe",
    "deadlock.exe",
];

pub const CRITICAL_SYSTEM_PROCESSES: &[&str] = &[
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "explorer.exe",
    "dwm.exe",
    "winlogon.exe",
    "spoolsv.exe",
    "fontdrvhost.exe",
    "audiodg.exe",
    "sihost.exe",
    "conhost.exe",
    "taskhostw.exe",
    "msmpeng.exe",
    "vgc.exe",
    "vgtray.exe",
    "easyanticheat.exe",
    "easyanticheat_eos.exe",
    "beservice.exe",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonConfig {
    pub poll_interval_ms: u64,
    pub known_games: Vec<String>,
    pub boost_priority: bool,
    pub trim_working_sets: bool,
    pub lock_timer_resolution: bool,
    pub timer_resolution_ms: f64,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            poll_interval_ms: 5000,
            known_games: DEFAULT_KNOWN_GAMES.iter().map(|s| s.to_string()).collect(),
            boost_priority: true,
            trim_working_sets: false,
            lock_timer_resolution: false,
            timer_resolution_ms: 0.5,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        get_process_creation_time, get_process_name, run_daemon_single_cycle, AutoHandle,
        BoostedProcessInfo, DaemonConfig, DaemonEvent, DaemonState,
    };
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    #[test]
    fn defaults_avoid_background_trimming_and_timer_lock() {
        let config = DaemonConfig::default();
        assert_eq!(config.poll_interval_ms, 5000);
        assert!(!config.trim_working_sets);
        assert!(!config.lock_timer_resolution);
    }

    #[test]
    fn liveness_check_evicts_reused_pid_with_mismatched_name() {
        let pid = std::process::id();
        let fake_game = "reused_pid_fake_game.exe".to_string();

        let mut state = DaemonState::default();
        state.active_boosted.insert(
            pid,
            BoostedProcessInfo {
                pid,
                name: fake_game.clone(),
                original_priority: 0,
            },
        );
        state.boosted_creation_times.insert(pid, 12345);

        let config = DaemonConfig {
            known_games: Vec::new(),
            boost_priority: false,
            trim_working_sets: false,
            lock_timer_resolution: false,
            ..DaemonConfig::default()
        };

        let events = run_daemon_single_cycle(&mut state, &config);
        assert!(events.contains(&DaemonEvent::GameExited {
            pid,
            name: fake_game,
        }));
        assert!(!state.active_boosted.contains_key(&pid));
        assert!(!state.boosted_creation_times.contains_key(&pid));
    }

    #[test]
    fn liveness_check_evicts_reused_pid_with_mismatched_creation_time() {
        let pid = std::process::id();
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .expect("must be able to open current process");
        let guard = AutoHandle::new(handle).expect("current process handle must be valid");
        let real_name =
            get_process_name(guard.raw()).expect("must query current process image name");
        let real_ctime = get_process_creation_time(guard.raw())
            .expect("must query current process creation time");

        let mut state = DaemonState::default();
        state.active_boosted.insert(
            pid,
            BoostedProcessInfo {
                pid,
                name: real_name.clone(),
                original_priority: 0,
            },
        );
        state
            .boosted_creation_times
            .insert(pid, real_ctime.wrapping_sub(1));

        let config = DaemonConfig {
            known_games: Vec::new(),
            boost_priority: false,
            trim_working_sets: false,
            lock_timer_resolution: false,
            ..DaemonConfig::default()
        };

        let events = run_daemon_single_cycle(&mut state, &config);
        assert!(events.contains(&DaemonEvent::GameExited {
            pid,
            name: real_name,
        }));
        assert!(!state.active_boosted.contains_key(&pid));
        assert!(!state.boosted_creation_times.contains_key(&pid));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BoostedProcessInfo {
    pub pid: u32,
    pub name: String,
    pub original_priority: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum DaemonEvent {
    GameDetectedAndBoosted {
        pid: u32,
        name: String,
        original_priority: u32,
        new_priority: u32,
    },
    GameExited {
        pid: u32,
        name: String,
    },
    TimerResolutionLocked {
        period_ms: f64,
    },
    TimerResolutionRestored,
    PriorityRestored {
        pid: u32,
        name: String,
        restored_priority: u32,
    },
    PriorityRestoreFailed {
        pid: u32,
        name: String,
        reason: String,
    },
    WorkingSetsTrimmed {
        trimmed_count: usize,
    },
    CycleCompleted {
        active_games_count: usize,
    },
}

#[derive(Default)]
pub struct DaemonState {
    pub active_boosted: HashMap<u32, BoostedProcessInfo>,
    pub timer_lock: Option<crate::anticheat::TimerResolutionLock>,
    last_trim_at: Option<std::time::Instant>,
    boosted_creation_times: HashMap<u32, u64>,
    cached_known_games_src: Vec<String>,
    cached_known_games_lower: HashSet<String>,
}

struct AutoHandle(HANDLE);

impl AutoHandle {
    fn new(h: HANDLE) -> Option<Self> {
        if h.is_invalid() || h.0.is_null() {
            None
        } else {
            Some(Self(h))
        }
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for AutoHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn get_process_creation_time(handle: HANDLE) -> Option<u64> {
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe { GetProcessTimes(handle, &mut create, &mut exit, &mut kernel, &mut user) };
    if ok.is_ok() {
        Some(((create.dwHighDateTime as u64) << 32) | (create.dwLowDateTime as u64))
    } else {
        None
    }
}

/// Helper to query process executable file name (slices basename directly in UTF-16)
pub fn get_process_name(handle: HANDLE) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;

    let res = unsafe {
        windows::Win32::System::Threading::QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    };

    if res.is_ok() && len > 0 {
        let slice = &buffer[..len as usize];
        let start = slice
            .iter()
            .rposition(|&c| c == b'\\' as u16)
            .map(|i| i + 1)
            .unwrap_or(0);
        let mut name = String::from_utf16_lossy(&slice[start..]);
        name.make_ascii_lowercase();
        Some(name)
    } else {
        None
    }
}

fn enumerate_process_ids() -> Option<Vec<u32>> {
    let mut capacity = 2048usize;
    loop {
        let mut process_ids = vec![0u32; capacity];
        let mut bytes_returned = 0u32;
        let buf_bytes = (process_ids.len() * std::mem::size_of::<u32>()) as u32;

        let enum_res =
            unsafe { EnumProcesses(process_ids.as_mut_ptr(), buf_bytes, &mut bytes_returned) };
        if enum_res.is_err() {
            return None;
        }

        let count = (bytes_returned as usize) / std::mem::size_of::<u32>();
        if count < capacity || capacity >= 32768 {
            process_ids.truncate(count);
            return Some(process_ids);
        }
        capacity *= 2;
    }
}

/// Restores all tracked processes to their original priority and releases any timer resolution lock
pub fn restore_daemon_boosted_processes(state: &mut DaemonState) -> Vec<DaemonEvent> {
    let mut events = Vec::new();
    let entries: Vec<(u32, BoostedProcessInfo)> = state.active_boosted.drain().collect();

    for (pid, info) in entries {
        let expected_ctime = state.boosted_creation_times.remove(&pid);
        if info.original_priority != 0 {
            let handle = unsafe {
                OpenProcess(
                    PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
            };
            match handle {
                Ok(h) => {
                    if let Some(guard) = AutoHandle::new(h) {
                        let name_matches = match get_process_name(guard.raw()) {
                            Some(current_name) => current_name == info.name,
                            None => false,
                        };
                        let ctime_matches = match expected_ctime {
                            Some(ct) => get_process_creation_time(guard.raw()) == Some(ct),
                            None => true,
                        };

                        if name_matches && ctime_matches {
                            let res = unsafe {
                                SetPriorityClass(
                                    guard.raw(),
                                    PROCESS_CREATION_FLAGS(info.original_priority),
                                )
                            };
                            if res.is_ok() {
                                events.push(DaemonEvent::PriorityRestored {
                                    pid,
                                    name: info.name,
                                    restored_priority: info.original_priority,
                                });
                            } else {
                                events.push(DaemonEvent::PriorityRestoreFailed {
                                    pid,
                                    name: info.name,
                                    reason: "SetPriorityClass failed".to_string(),
                                });
                            }
                        } else {
                            events.push(DaemonEvent::PriorityRestoreFailed {
                                pid,
                                name: info.name,
                                reason: "Process PID was reused or image name no longer matches"
                                    .to_string(),
                            });
                        }
                    }
                }
                Err(e) => {
                    events.push(DaemonEvent::PriorityRestoreFailed {
                        pid,
                        name: info.name,
                        reason: format!("Cannot open process: {}", e),
                    });
                }
            }
        }
    }

    state.boosted_creation_times.clear();
    if state.timer_lock.take().is_some() {
        events.push(DaemonEvent::TimerResolutionRestored);
    }
    state.last_trim_at = None;

    events
}

/// Executes a single monitoring cycle of the daemon
pub fn run_daemon_single_cycle(state: &mut DaemonState, config: &DaemonConfig) -> Vec<DaemonEvent> {
    const TRIM_COOLDOWN: Duration = Duration::from_secs(30);
    let mut events = Vec::new();

    // 1. Check existing boosted processes for exit
    let current_boosted_pids: Vec<u32> = state.active_boosted.keys().cloned().collect();
    for pid in current_boosted_pids {
        let expected_name = state
            .active_boosted
            .get(&pid)
            .map(|info| info.name.as_str());
        let expected_ctime = state.boosted_creation_times.get(&pid).copied();

        let is_running = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        {
            Ok(h) => {
                if let Some(guard) = AutoHandle::new(h) {
                    let mut exit_code = 0u32;
                    let exit_res = unsafe { GetExitCodeProcess(guard.raw(), &mut exit_code) };
                    let still_active = exit_res.is_ok() && exit_code == 259; // STILL_ACTIVE = 259
                    still_active
                        && get_process_name(guard.raw()).as_deref() == expected_name
                        && expected_ctime
                            .is_none_or(|ct| get_process_creation_time(guard.raw()) == Some(ct))
                } else {
                    false
                }
            }
            Err(_) => false,
        };

        if !is_running {
            state.boosted_creation_times.remove(&pid);
            if let Some(info) = state.active_boosted.remove(&pid) {
                events.push(DaemonEvent::GameExited {
                    pid,
                    name: info.name,
                });
            }
        }
    }

    // 2. Enumerate processes to discover running games
    if let Some(process_ids) = enumerate_process_ids() {
        let current_pid = unsafe { GetCurrentProcessId() };
        let mut new_game_boosted = false;

        if state.cached_known_games_src != config.known_games {
            state.cached_known_games_src = config.known_games.clone();
            state.cached_known_games_lower = config
                .known_games
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect();
        }

        let collect_trim_candidates = config.trim_working_sets;
        let mut trim_candidates: Vec<(u32, String)> = Vec::new();

        for &pid in &process_ids {
            if pid <= 4 || pid == current_pid || state.active_boosted.contains_key(&pid) {
                continue;
            }

            // Open with minimal query rights first so anti-cheat protected processes remain observable
            let query_handle =
                unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };

            if let Ok(qh) = query_handle {
                if let Some(q_guard) = AutoHandle::new(qh) {
                    if let Some(proc_name) = get_process_name(q_guard.raw()) {
                        let is_game = state.cached_known_games_lower.contains(&proc_name);
                        if is_game {
                            let original_priority = unsafe { GetPriorityClass(q_guard.raw()) };
                            let orig_ctime = get_process_creation_time(q_guard.raw());
                            let mut new_priority = original_priority;
                            let mut restore_priority = 0u32;

                            if config.boost_priority
                                && orig_ctime.is_some()
                                && original_priority != 0
                                && original_priority != HIGH_PRIORITY_CLASS.0
                                && original_priority != REALTIME_PRIORITY_CLASS.0
                            {
                                if let Ok(sh) = unsafe {
                                    OpenProcess(
                                        PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
                                        false,
                                        pid,
                                    )
                                } {
                                    if let Some(s_guard) = AutoHandle::new(sh) {
                                        // Re-verify process identity & creation time on the privileged handle to prevent PID-reuse race
                                        let name_ok = get_process_name(s_guard.raw()).as_deref()
                                            == Some(proc_name.as_str());
                                        let ctime_ok = match orig_ctime {
                                            Some(ct) => {
                                                get_process_creation_time(s_guard.raw()) == Some(ct)
                                            }
                                            None => false,
                                        };
                                        if name_ok && ctime_ok {
                                            let set_res = unsafe {
                                                SetPriorityClass(
                                                    s_guard.raw(),
                                                    PROCESS_CREATION_FLAGS(HIGH_PRIORITY_CLASS.0),
                                                )
                                            };
                                            if set_res.is_ok() {
                                                new_priority = HIGH_PRIORITY_CLASS.0;
                                                restore_priority = original_priority;
                                                if let Some(ct) = orig_ctime {
                                                    state.boosted_creation_times.insert(pid, ct);
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            state.active_boosted.insert(
                                pid,
                                BoostedProcessInfo {
                                    pid,
                                    name: proc_name.clone(),
                                    original_priority: restore_priority,
                                },
                            );

                            events.push(DaemonEvent::GameDetectedAndBoosted {
                                pid,
                                name: proc_name,
                                original_priority,
                                new_priority,
                            });
                            new_game_boosted = true;
                        } else if collect_trim_candidates
                            && !proc_name.is_empty()
                            && !CRITICAL_SYSTEM_PROCESSES.contains(&proc_name.as_str())
                        {
                            trim_candidates.push((pid, proc_name));
                        }
                    }
                }
            }
        }

        // 3. Engage or release multimedia timer lock based on active games
        if !state.active_boosted.is_empty() {
            if config.lock_timer_resolution && state.timer_lock.is_none() {
                let lock = crate::anticheat::TimerResolutionLock::new(config.timer_resolution_ms);
                let period_ms = lock.desired_ms();
                state.timer_lock = Some(lock);
                events.push(DaemonEvent::TimerResolutionLocked { period_ms });
            }
        } else {
            if state.timer_lock.take().is_some() {
                events.push(DaemonEvent::TimerResolutionRestored);
            }
            state.last_trim_at = None;
        }

        // 4. Trim non-essential background working sets on game launch or cooldown expiry
        let cooldown_elapsed = state
            .last_trim_at
            .is_none_or(|t| t.elapsed() >= TRIM_COOLDOWN);
        if config.trim_working_sets
            && !state.active_boosted.is_empty()
            && (new_game_boosted || cooldown_elapsed)
        {
            state.last_trim_at = Some(std::time::Instant::now());
            let mut trimmed = 0;
            for (pid, expected_name) in trim_candidates {
                if state.active_boosted.contains_key(&pid) {
                    continue;
                }

                let handle = unsafe {
                    OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA,
                        false,
                        pid,
                    )
                };

                if let Ok(h) = handle {
                    if let Some(guard) = AutoHandle::new(h) {
                        if get_process_name(guard.raw()).as_deref() == Some(expected_name.as_str())
                        {
                            let res = unsafe { EmptyWorkingSet(guard.raw()) };
                            if res.is_ok() {
                                trimmed += 1;
                            }
                        }
                    }
                }
            }

            if trimmed > 0 {
                events.push(DaemonEvent::WorkingSetsTrimmed {
                    trimmed_count: trimmed,
                });
            }
        }
    }

    events.push(DaemonEvent::CycleCompleted {
        active_games_count: state.active_boosted.len(),
    });

    events
}

/// Trims the current daemon process's own working set to minimize resident RAM (< 8 MB)
pub fn trim_current_process_working_set() {
    unsafe {
        let _ = EmptyWorkingSet(windows::Win32::System::Threading::GetCurrentProcess());
    }
}

/// Trims the working sets of eligible non-critical background processes.
/// Returns the number of processes successfully trimmed.
pub fn trim_all_background_working_sets() -> usize {
    let Some(process_ids) = enumerate_process_ids() else {
        trim_current_process_working_set();
        return 1;
    };

    let current_pid = unsafe { GetCurrentProcessId() };
    let mut trimmed = 0;
    for &pid in &process_ids {
        if pid <= 4 || pid == current_pid {
            continue;
        }
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA,
                false,
                pid,
            )
        };
        if let Ok(h) = handle {
            if let Some(guard) = AutoHandle::new(h) {
                if let Some(proc_name) = get_process_name(guard.raw()) {
                    let is_critical = proc_name.is_empty()
                        || CRITICAL_SYSTEM_PROCESSES.contains(&proc_name.as_str());
                    if !is_critical {
                        let res = unsafe { EmptyWorkingSet(guard.raw()) };
                        if res.is_ok() {
                            trimmed += 1;
                        }
                    }
                }
            }
        }
    }
    trim_current_process_working_set();
    trimmed
}

/// Returns (working_set_mb, private_bytes_mb) for the current process
pub fn get_current_process_memory_mb() -> (f64, f64) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    unsafe {
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        let proc_handle = GetCurrentProcess();
        if GetProcessMemoryInfo(
            proc_handle,
            &mut counters,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
        .is_ok()
        {
            let ws_mb = counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
            let priv_mb = counters.PagefileUsage as f64 / (1024.0 * 1024.0);
            (ws_mb, priv_mb)
        } else {
            (0.0, 0.0)
        }
    }
}

static CTRL_C_STOP_FLAG: std::sync::OnceLock<std::sync::Mutex<Option<Arc<AtomicBool>>>> =
    std::sync::OnceLock::new();

unsafe extern "system" fn console_ctrl_handler(
    _ctrl_type: u32,
) -> windows::Win32::Foundation::BOOL {
    if let Some(lock) = CTRL_C_STOP_FLAG.get() {
        // Use non-blocking try_lock in OS control handler thread to prevent deadlock
        if let Ok(guard) = lock.try_lock() {
            if let Some(flag) = guard.as_ref() {
                flag.store(true, Ordering::SeqCst);
                return windows::Win32::Foundation::BOOL(1);
            }
        }
    }
    windows::Win32::Foundation::BOOL(0)
}

/// Installs a Win32 console Ctrl+C / Close handler that signals `stop_flag` cleanly
pub fn install_ctrl_c_handler(stop_flag: Arc<AtomicBool>) -> bool {
    let lock = CTRL_C_STOP_FLAG.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    if guard.is_none()
        && unsafe {
            windows::Win32::System::Console::SetConsoleCtrlHandler(Some(console_ctrl_handler), true)
        }
        .is_err()
    {
        return false;
    }
    *guard = Some(stop_flag);
    true
}

/// Runs background auto-boost loop until cancel flag is set
pub fn run_auto_boost_daemon(
    config: DaemonConfig,
    stop_flag: Arc<AtomicBool>,
    mut on_event: impl FnMut(DaemonEvent),
) {
    let mut state = DaemonState::default();
    let interval = Duration::from_millis(config.poll_interval_ms.clamp(500, 10000));

    while !stop_flag.load(Ordering::Relaxed) {
        let events = run_daemon_single_cycle(&mut state, &config);
        for event in events {
            on_event(event);
        }

        // Interruptible sleep in 100ms chunks so Ctrl+C exits promptly
        let mut waited = Duration::ZERO;
        while waited < interval && !stop_flag.load(Ordering::Relaxed) {
            let step = Duration::from_millis(250).min(interval - waited);
            std::thread::sleep(step);
            waited += step;
        }
    }

    for event in restore_daemon_boosted_processes(&mut state) {
        on_event(event);
    }
}
