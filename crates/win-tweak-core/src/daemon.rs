use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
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
        get_process_creation_time, get_process_name, run_auto_boost_daemon_with_signal,
        run_daemon_single_cycle, AutoHandle, BoostedProcessInfo, CachedNonGameProcess,
        DaemonConfig, DaemonEvent, DaemonState, DaemonStopSignal,
    };
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    #[test]
    fn defaults_avoid_background_trimming_and_timer_lock() {
        let config = DaemonConfig::default();
        assert_eq!(config.poll_interval_ms, 5000);
        assert!(!config.trim_working_sets);
        assert!(!config.lock_timer_resolution);
    }

    #[test]
    fn stop_signal_wakes_immediately_on_request_stop() {
        let signal = Arc::new(DaemonStopSignal::new());
        let trigger = Arc::clone(&signal);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            trigger.request_stop();
        });

        let start = Instant::now();
        let stopped = signal.wait_timeout(Duration::from_secs(5));
        let elapsed = start.elapsed();
        handle.join().unwrap();

        assert!(stopped);
        assert!(
            elapsed < Duration::from_secs(1),
            "expected prompt wakeup, got {:?}",
            elapsed
        );
    }

    #[test]
    fn stop_signal_wakes_immediately_on_nonblocking_request() {
        let signal = Arc::new(DaemonStopSignal::new());
        let trigger = Arc::clone(&signal);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            trigger.request_stop_nonblocking();
        });

        let start = Instant::now();
        let stopped = signal.wait_timeout(Duration::from_secs(5));
        let elapsed = start.elapsed();
        handle.join().unwrap();

        assert!(stopped);
        assert!(
            elapsed < Duration::from_secs(1),
            "expected prompt non-blocking wakeup, got {:?}",
            elapsed
        );
    }

    #[test]
    fn stop_signal_retains_wake_before_worker_waits() {
        let signal = DaemonStopSignal::new();
        let receiver = signal.wake_rx.lock().unwrap();
        // The worker owns the wait state but has not yet entered its wait.
        assert!(!signal.is_stopped());
        signal.request_stop_nonblocking();
        assert_eq!(receiver.try_recv(), Ok(()));
        assert!(signal.is_stopped());
        drop(receiver);

        signal.request_stop_nonblocking();
        signal.reset();
        assert_eq!(
            signal.wake_rx.lock().unwrap().try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        );
        assert!(!signal.wait_timeout(Duration::from_millis(1)));
    }

    #[test]
    fn daemon_reuses_pid_buffer_and_prunes_non_game_cache() {
        let mut state = DaemonState::default();
        state.non_game_cache.insert(
            u32::MAX - 1,
            CachedNonGameProcess {
                creation_time: 42,
                name: "exited_fake_proc.exe".to_string(),
                is_critical: false,
            },
        );

        let config = DaemonConfig {
            known_games: vec!["nonexistent_test_game_xyz.exe".to_string()],
            boost_priority: false,
            trim_working_sets: true,
            lock_timer_resolution: false,
            ..DaemonConfig::default()
        };

        let events1 = run_daemon_single_cycle(&mut state, &config);
        assert!(events1
            .iter()
            .any(|e| matches!(e, DaemonEvent::CycleCompleted { .. })));
        assert!(!state.non_game_cache.contains_key(&(u32::MAX - 1)));
        assert!(state.pid_buffer.capacity() >= 2048);

        let cap_after_first = state.pid_buffer.capacity();
        let ptr_after_first = state.pid_buffer.as_ptr();

        let events2 = run_daemon_single_cycle(&mut state, &config);
        assert!(events2
            .iter()
            .any(|e| matches!(e, DaemonEvent::CycleCompleted { .. })));
        assert_eq!(state.pid_buffer.capacity(), cap_after_first);
        assert_eq!(state.pid_buffer.as_ptr(), ptr_after_first);

        // Changing known_games invalidates the cached non-game process map
        let mut updated_config = config.clone();
        updated_config
            .known_games
            .push("another_nonexistent_game.exe".to_string());
        state.non_game_cache.insert(
            u32::MAX - 2,
            CachedNonGameProcess {
                creation_time: 99,
                name: "stale_cached.exe".to_string(),
                is_critical: false,
            },
        );
        let _ = run_daemon_single_cycle(&mut state, &updated_config);
        assert!(!state.non_game_cache.contains_key(&(u32::MAX - 2)));
    }

    #[test]
    fn run_auto_boost_daemon_with_signal_exits_promptly() {
        let config = DaemonConfig {
            poll_interval_ms: 10_000,
            known_games: vec!["nonexistent_test_game_xyz.exe".to_string()],
            boost_priority: false,
            trim_working_sets: false,
            lock_timer_resolution: false,
            timer_resolution_ms: 0.5,
        };
        let signal = Arc::new(DaemonStopSignal::new());
        let trigger = Arc::clone(&signal);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            trigger.request_stop();
        });

        let start = Instant::now();
        let mut cycles = 0usize;
        run_auto_boost_daemon_with_signal(config, signal, |ev| {
            if matches!(ev, DaemonEvent::CycleCompleted { .. }) {
                cycles += 1;
            }
        });
        let elapsed = start.elapsed();
        handle.join().unwrap();

        assert!(cycles >= 1);
        assert!(
            elapsed < Duration::from_secs(2),
            "daemon should exit promptly on stop signal, took {:?}",
            elapsed
        );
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

/// Stop flag and a one-slot wake channel for each daemon worker.
pub struct DaemonStopSignal {
    stopped: AtomicBool,
    wake_tx: SyncSender<()>,
    wake_rx: Mutex<Receiver<()>>,
}

impl Default for DaemonStopSignal {
    fn default() -> Self {
        let (wake_tx, wake_rx) = sync_channel(1);
        Self {
            stopped: AtomicBool::new(false),
            wake_tx,
            wake_rx: Mutex::new(wake_rx),
        }
    }
}

impl DaemonStopSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub fn request_stop(&self) {
        self.request_stop_nonblocking();
    }

    /// Non-blocking stop request for OS console control handler threads.
    pub fn request_stop_nonblocking(&self) {
        self.stopped.store(true, Ordering::Release);
        // A queued wake survives a stop between the worker's flag check and
        // entering its wait. If the slot is full, a wake is already pending.
        let _ = self.wake_tx.try_send(());
    }

    /// Reset before starting the worker, never while it is waiting.
    pub fn reset(&self) {
        let receiver = self.wake_rx.lock().unwrap_or_else(|p| p.into_inner());
        self.stopped.store(false, Ordering::Release);
        let _ = receiver.try_recv();
    }

    /// Blocks up to `timeout` waiting for stop. Each signal has one daemon waiter.
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        if self.is_stopped() || timeout.is_zero() {
            return self.is_stopped();
        }
        let receiver = self.wake_rx.lock().unwrap_or_else(|p| p.into_inner());
        let start = Instant::now();
        while !self.is_stopped() {
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() || receiver.recv_timeout(remaining).is_err() {
                break;
            }
        }
        self.is_stopped()
    }
}

struct CachedNonGameProcess {
    creation_time: u64,
    name: String,
    is_critical: bool,
}

#[derive(Default)]
pub struct DaemonState {
    pub active_boosted: HashMap<u32, BoostedProcessInfo>,
    pub timer_lock: Option<crate::anticheat::TimerResolutionLock>,
    last_trim_at: Option<Instant>,
    boosted_creation_times: HashMap<u32, u64>,
    cached_known_games_src: Vec<String>,
    cached_known_games_lower: HashSet<String>,
    pid_buffer: Vec<u32>,
    name_utf16_buf: Vec<u16>,
    name_ascii_buf: String,
    seen_pids: HashSet<u32>,
    non_game_cache: HashMap<u32, CachedNonGameProcess>,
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

/// Helper to query process executable file name into reusable UTF-16 and ASCII scratch buffers.
fn query_process_name_into<'a>(
    handle: HANDLE,
    utf16_buf: &mut Vec<u16>,
    name_buf: &'a mut String,
) -> Option<&'a str> {
    if utf16_buf.len() < 1024 {
        utf16_buf.resize(1024, 0);
    }
    let mut len = utf16_buf.len() as u32;

    let res = unsafe {
        windows::Win32::System::Threading::QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(utf16_buf.as_mut_ptr()),
            &mut len,
        )
    };

    if res.is_ok() && len > 0 {
        let slice = &utf16_buf[..len as usize];
        let start = slice
            .iter()
            .rposition(|&c| c == b'\\' as u16)
            .map(|i| i + 1)
            .unwrap_or(0);
        name_buf.clear();
        for decoded in char::decode_utf16(slice[start..].iter().copied()) {
            let ch = decoded.unwrap_or(char::REPLACEMENT_CHARACTER);
            name_buf.push(ch.to_ascii_lowercase());
        }
        Some(name_buf.as_str())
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

fn enumerate_process_ids_into(process_ids: &mut Vec<u32>) -> bool {
    let mut capacity = process_ids.capacity().max(2048);
    loop {
        process_ids.resize(capacity, 0);
        let mut bytes_returned = 0u32;
        let buf_bytes = (process_ids.len() * std::mem::size_of::<u32>()) as u32;

        let enum_res =
            unsafe { EnumProcesses(process_ids.as_mut_ptr(), buf_bytes, &mut bytes_returned) };
        if enum_res.is_err() {
            process_ids.clear();
            return false;
        }

        let count = (bytes_returned as usize) / std::mem::size_of::<u32>();
        if count < capacity || capacity >= 32768 {
            process_ids.truncate(count);
            return true;
        }
        capacity = (capacity * 2).min(32768);
    }
}

fn enumerate_process_ids() -> Option<Vec<u32>> {
    let mut process_ids = Vec::new();
    if enumerate_process_ids_into(&mut process_ids) {
        Some(process_ids)
    } else {
        None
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
                        let name_matches = query_process_name_into(
                            guard.raw(),
                            &mut state.name_utf16_buf,
                            &mut state.name_ascii_buf,
                        ) == Some(info.name.as_str());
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
                        && query_process_name_into(
                            guard.raw(),
                            &mut state.name_utf16_buf,
                            &mut state.name_ascii_buf,
                        ) == expected_name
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
    if enumerate_process_ids_into(&mut state.pid_buffer) {
        let current_pid = unsafe { GetCurrentProcessId() };
        let mut new_game_boosted = false;

        if state.cached_known_games_src != config.known_games {
            state.cached_known_games_src = config.known_games.clone();
            state.cached_known_games_lower = config
                .known_games
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect();
            state.non_game_cache.clear();
        }

        state.seen_pids.clear();

        for idx in 0..state.pid_buffer.len() {
            let pid = state.pid_buffer[idx];
            state.seen_pids.insert(pid);

            if pid <= 4 || pid == current_pid || state.active_boosted.contains_key(&pid) {
                continue;
            }

            // Open with minimal query rights first so anti-cheat protected processes remain observable
            let query_handle =
                unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };

            if let Ok(qh) = query_handle {
                if let Some(q_guard) = AutoHandle::new(qh) {
                    let orig_ctime = get_process_creation_time(q_guard.raw());
                    if let (Some(ct), Some(cached)) = (orig_ctime, state.non_game_cache.get(&pid)) {
                        if cached.creation_time == ct {
                            continue;
                        }
                    }

                    if let Some(proc_name_ref) = query_process_name_into(
                        q_guard.raw(),
                        &mut state.name_utf16_buf,
                        &mut state.name_ascii_buf,
                    ) {
                        let is_game = state.cached_known_games_lower.contains(proc_name_ref);
                        if is_game {
                            let proc_name = proc_name_ref.to_string();
                            state.non_game_cache.remove(&pid);

                            let original_priority = unsafe { GetPriorityClass(q_guard.raw()) };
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
                                        let name_ok = query_process_name_into(
                                            s_guard.raw(),
                                            &mut state.name_utf16_buf,
                                            &mut state.name_ascii_buf,
                                        ) == Some(proc_name.as_str());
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
                        } else if let Some(ct) = orig_ctime {
                            let is_critical = proc_name_ref.is_empty()
                                || CRITICAL_SYSTEM_PROCESSES.contains(&proc_name_ref);
                            state.non_game_cache.insert(
                                pid,
                                CachedNonGameProcess {
                                    creation_time: ct,
                                    name: proc_name_ref.to_string(),
                                    is_critical,
                                },
                            );
                        }
                    }
                }
            }
        }

        // Prune exited or newly boosted PIDs from the non-game identity cache
        state.non_game_cache.retain(|pid, _| {
            state.seen_pids.contains(pid) && !state.active_boosted.contains_key(pid)
        });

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
            state.last_trim_at = Some(Instant::now());
            let mut trimmed = 0;
            for (&pid, cached) in &state.non_game_cache {
                if cached.is_critical
                    || cached.name.is_empty()
                    || state.active_boosted.contains_key(&pid)
                {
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
                        let name_ok = query_process_name_into(
                            guard.raw(),
                            &mut state.name_utf16_buf,
                            &mut state.name_ascii_buf,
                        ) == Some(cached.name.as_str());
                        let ctime_ok =
                            get_process_creation_time(guard.raw()) == Some(cached.creation_time);
                        if name_ok && ctime_ok {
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

enum CtrlCStopTarget {
    Flag(Arc<AtomicBool>),
    Signal(Arc<DaemonStopSignal>),
}

static CTRL_C_STOP_TARGET: OnceLock<Mutex<Option<CtrlCStopTarget>>> = OnceLock::new();
static CTRL_C_WAKE_SIGNAL: OnceLock<DaemonStopSignal> = OnceLock::new();

fn ctrl_c_wake_signal() -> &'static DaemonStopSignal {
    CTRL_C_WAKE_SIGNAL.get_or_init(DaemonStopSignal::new)
}

unsafe extern "system" fn console_ctrl_handler(
    _ctrl_type: u32,
) -> windows::Win32::Foundation::BOOL {
    if let Some(lock) = CTRL_C_STOP_TARGET.get() {
        // Use non-blocking try_lock in OS control handler thread to prevent deadlock
        if let Ok(guard) = lock.try_lock() {
            if let Some(target) = guard.as_ref() {
                match target {
                    CtrlCStopTarget::Flag(flag) => {
                        flag.store(true, Ordering::SeqCst);
                        if let Some(wake) = CTRL_C_WAKE_SIGNAL.get() {
                            wake.request_stop_nonblocking();
                        }
                    }
                    CtrlCStopTarget::Signal(signal) => {
                        signal.request_stop_nonblocking();
                    }
                }
                return windows::Win32::Foundation::BOOL(1);
            }
        }
    }
    windows::Win32::Foundation::BOOL(0)
}

fn install_ctrl_c_target(target: CtrlCStopTarget) -> bool {
    let lock = CTRL_C_STOP_TARGET.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    if guard.is_none()
        && unsafe {
            windows::Win32::System::Console::SetConsoleCtrlHandler(Some(console_ctrl_handler), true)
        }
        .is_err()
    {
        return false;
    }
    *guard = Some(target);
    true
}

/// Installs a Win32 console Ctrl+C / Close handler that signals `stop_flag` cleanly
pub fn install_ctrl_c_handler(stop_flag: Arc<AtomicBool>) -> bool {
    ctrl_c_wake_signal().reset();
    install_ctrl_c_target(CtrlCStopTarget::Flag(stop_flag))
}

/// Installs a Win32 console Ctrl+C / Close handler that wakes `stop_signal` immediately
pub fn install_ctrl_c_signal_handler(stop_signal: Arc<DaemonStopSignal>) -> bool {
    install_ctrl_c_target(CtrlCStopTarget::Signal(stop_signal))
}

/// Runs background auto-boost loop until `stop_signal` is triggered, waiting on its wake channel
/// for the full poll interval between cycles.
pub fn run_auto_boost_daemon_with_signal(
    config: DaemonConfig,
    stop_signal: Arc<DaemonStopSignal>,
    mut on_event: impl FnMut(DaemonEvent),
) {
    let mut state = DaemonState::default();
    let interval = Duration::from_millis(config.poll_interval_ms.clamp(500, 10000));

    while !stop_signal.is_stopped() {
        let events = run_daemon_single_cycle(&mut state, &config);
        for event in events {
            on_event(event);
        }

        if stop_signal.wait_timeout(interval) {
            break;
        }
    }

    for event in restore_daemon_boosted_processes(&mut state) {
        on_event(event);
    }
}

/// Runs background auto-boost loop until cancel flag is set
pub fn run_auto_boost_daemon(
    config: DaemonConfig,
    stop_flag: Arc<AtomicBool>,
    mut on_event: impl FnMut(DaemonEvent),
) {
    let mut state = DaemonState::default();
    let interval = Duration::from_millis(config.poll_interval_ms.clamp(500, 10000));
    let wake_signal = ctrl_c_wake_signal();
    if !stop_flag.load(Ordering::Acquire) {
        wake_signal.reset();
    }

    while !stop_flag.load(Ordering::Acquire) && !wake_signal.is_stopped() {
        let events = run_daemon_single_cycle(&mut state, &config);
        for event in events {
            on_event(event);
        }

        if stop_flag.load(Ordering::Acquire) || wake_signal.wait_timeout(interval) {
            break;
        }
    }

    for event in restore_daemon_boosted_processes(&mut state) {
        on_event(event);
    }
}
