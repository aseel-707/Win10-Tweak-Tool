use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::tempdir;
use win_tweak_core::daemon::{run_daemon_single_cycle, DaemonConfig, DaemonState};
use win_tweak_core::hardware::{
    detect_cpu_architecture, detect_system_capabilities, get_hardware_profile,
};
use win_tweak_core::journal::Journal;

#[repr(C)]
#[allow(non_snake_case, non_camel_case_types)]
struct PROCESS_MEMORY_COUNTERS_EX {
    cb: u32,
    PageFaultCount: u32,
    PeakWorkingSetSize: usize,
    WorkingSetSize: usize,
    QuotaPeakPagedPoolUsage: usize,
    QuotaPagedPoolUsage: usize,
    QuotaPeakNonPagedPoolUsage: usize,
    QuotaNonPagedPoolUsage: usize,
    PagefileUsage: usize,
    PeakPagefileUsage: usize,
    PrivateUsage: usize,
}

#[repr(C)]
#[allow(non_snake_case, non_camel_case_types)]
struct THREADENTRY32 {
    dwSize: u32,
    cntUsage: u32,
    th32ThreadID: u32,
    th32OwnerProcessID: u32,
    tpBasePri: i32,
    tpDeltaPri: i32,
    dwFlags: u32,
}

const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
const INVALID_HANDLE_VALUE: isize = -1;

extern "system" {
    fn GetCurrentProcess() -> isize;
    fn GetCurrentProcessId() -> u32;
    fn GetProcessHandleCount(hProcess: isize, pdwHandleCount: *mut u32) -> i32;
    fn K32GetProcessMemoryInfo(
        hProcess: isize,
        ppsmemCounters: *mut PROCESS_MEMORY_COUNTERS_EX,
        cb: u32,
    ) -> i32;
    fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> isize;
    fn Thread32First(hSnapshot: isize, lpte: *mut THREADENTRY32) -> i32;
    fn Thread32Next(hSnapshot: isize, lpte: *mut THREADENTRY32) -> i32;
    fn CloseHandle(hObject: isize) -> i32;
}

#[derive(Debug, Clone, Copy)]
struct ProcessTelemetry {
    memory_mb: Option<(f64, f64, f64)>,
    handle_count: Option<u32>,
    thread_count: Option<u32>,
}

fn sample_process_telemetry() -> ProcessTelemetry {
    let memory_mb = sample_process_memory_mb();
    let handle_count = sample_process_handle_count();
    let thread_count = sample_process_thread_count();
    ProcessTelemetry {
        memory_mb,
        handle_count,
        thread_count,
    }
}

fn sample_process_memory_mb() -> Option<(f64, f64, f64)> {
    // SAFETY: `counters` is zero-initialized with `cb` set to its exact struct size and passed
    // with the pseudo-handle returned by `GetCurrentProcess()`.
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let proc = GetCurrentProcess();
        let ok = K32GetProcessMemoryInfo(proc, &mut counters, counters.cb);
        if ok != 0 {
            let to_mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
            Some((
                to_mb(counters.WorkingSetSize),
                to_mb(counters.PeakWorkingSetSize),
                to_mb(counters.PrivateUsage),
            ))
        } else {
            None
        }
    }
}

fn sample_process_handle_count() -> Option<u32> {
    let mut count: u32 = 0;
    // SAFETY: `count` is a valid aligned mutable `u32` pointer and `GetCurrentProcess()` is
    // always valid for the lifetime of the process.
    let ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
    if ok != 0 {
        Some(count)
    } else {
        None
    }
}

fn sample_process_thread_count() -> Option<u32> {
    // SAFETY: Toolhelp snapshot handle is checked against `INVALID_HANDLE_VALUE` and always
    // closed via `CloseHandle` before returning.
    unsafe {
        let pid = GetCurrentProcessId();
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot == 0 {
            return None;
        }

        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut count = 0u32;

        if Thread32First(snapshot, &mut entry) != 0 {
            loop {
                if entry.th32OwnerProcessID == pid {
                    count = count.saturating_add(1);
                }
                entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
                if Thread32Next(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }

        let _ = CloseHandle(snapshot);
        if count > 0 {
            Some(count)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct MetricStats {
    sample_count: usize,
    median: f64,
    p95: f64,
    min: f64,
    max: f64,
    mean: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MetricRecord {
    id: String,
    category: String,
    name: String,
    unit: String,
    measurement_kind: String,
    cold_warm: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stats: Option<MetricStats>,
}

fn round4(val: f64) -> f64 {
    (val * 10_000.0).round() / 10_000.0
}

fn compute_stats(samples: &[f64]) -> MetricStats {
    assert!(!samples.is_empty(), "samples must not be empty");
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len();

    let min = sorted[0];
    let max = sorted[n - 1];
    let mean = sorted.iter().sum::<f64>() / n as f64;
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    };
    let p95_idx = ((0.95 * n as f64).ceil() as usize)
        .saturating_sub(1)
        .min(n - 1);
    let p95 = sorted[p95_idx];

    MetricStats {
        sample_count: n,
        median: round4(median),
        p95: round4(p95),
        min: round4(min),
        max: round4(max),
        mean: round4(mean),
    }
}

impl MetricRecord {
    fn with_notes(mut self, notes: &str) -> Self {
        self.notes = Some(notes.to_string());
        self
    }
}

fn measured_metric(
    id: &str,
    category: &str,
    name: &str,
    unit: &str,
    measurement_kind: &str,
    cold_warm: &str,
    samples: &[f64],
) -> MetricRecord {
    MetricRecord {
        id: id.to_string(),
        category: category.to_string(),
        name: name.to_string(),
        unit: unit.to_string(),
        measurement_kind: measurement_kind.to_string(),
        cold_warm: cold_warm.to_string(),
        status: "measured".to_string(),
        reason: None,
        notes: None,
        stats: Some(compute_stats(samples)),
    }
}

fn unavailable_metric(
    id: &str,
    category: &str,
    name: &str,
    unit: &str,
    measurement_kind: &str,
    cold_warm: &str,
    reason: &str,
) -> MetricRecord {
    MetricRecord {
        id: id.to_string(),
        category: category.to_string(),
        name: name.to_string(),
        unit: unit.to_string(),
        measurement_kind: measurement_kind.to_string(),
        cold_warm: cold_warm.to_string(),
        status: "unavailable".to_string(),
        reason: Some(reason.to_string()),
        notes: None,
        stats: None,
    }
}

fn duration_ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn run_isolated_snapshot_cycle(
    journal: &Journal,
    startup_dir: &Path,
    src_file: &Path,
    iter_idx: usize,
) -> (f64, f64) {
    let src_str = src_file
        .to_str()
        .expect("fixture source path must be valid UTF-8");
    let dst_file = PathBuf::from(format!("{src_str}.disabled"));
    let dst_str = dst_file
        .to_str()
        .expect("fixture destination path must be valid UTF-8");

    let opt_name = format!("ci_bench_opt_{iter_idx}");
    let create_start = Instant::now();
    journal
        .start_snapshot(std::slice::from_ref(&opt_name))
        .expect("start_snapshot");
    journal.set_current_key(Some(opt_name));
    journal
        .record_file_move(src_str, dst_str)
        .expect("record_file_move");
    fs::rename(src_file, &dst_file).expect("rename fixture file to .disabled");
    journal.set_current_key(None);
    journal
        .complete_snapshot("CIBenchSnapshot", &[])
        .expect("complete_snapshot");
    let create_ms = duration_ms(create_start.elapsed());

    let revert_start = Instant::now();
    let restored = journal
        .revert_with_startup_dir(&[], startup_dir)
        .expect("revert_with_startup_dir");
    let revert_ms = duration_ms(revert_start.elapsed());
    assert_eq!(restored, 1);

    (create_ms, revert_ms)
}

#[test]
fn test_stats_percentiles_and_edge_cases() {
    let single = compute_stats(&[4.25]);
    assert_eq!(single.sample_count, 1);
    assert_eq!(single.median, 4.25);
    assert_eq!(single.p95, 4.25);
    assert_eq!(single.min, 4.25);
    assert_eq!(single.max, 4.25);
    assert_eq!(single.mean, 4.25);

    let even = compute_stats(&[40.0, 10.0, 30.0, 20.0]);
    assert_eq!(even.sample_count, 4);
    assert_eq!(even.median, 25.0);
    assert_eq!(even.min, 10.0);
    assert_eq!(even.max, 40.0);
    assert_eq!(even.p95, 40.0);

    let twenty: Vec<f64> = (1..=20).map(|v| v as f64).collect();
    let stats20 = compute_stats(&twenty);
    assert_eq!(stats20.sample_count, 20);
    assert_eq!(stats20.median, 10.5);
    assert_eq!(stats20.p95, 19.0);
    assert_eq!(stats20.min, 1.0);
    assert_eq!(stats20.max, 20.0);
}

fn validate_memory_samples(
    samples: impl IntoIterator<Item = (f64, f64, f64)>,
) -> (bool, Vec<(f64, f64, f64)>) {
    let mut observed = Vec::new();
    let mut high_water = 0.0_f64;
    for (current, peak, private) in samples {
        assert!(current > 0.0, "working set must be positive");
        assert!(private > 0.0, "private usage must be positive");
        observed.push((current, peak, private));
        high_water = high_water.max(current);
        if peak >= high_water {
            return (true, observed);
        }
    }
    (false, observed)
}

#[test]
fn test_telemetry_recheck_preserves_observed_high_water() {
    assert!(validate_memory_samples([(8.0, 7.0, 5.0), (7.0, 9.0, 5.0)]).0);
    assert!(!validate_memory_samples([(8.0, 7.0, 5.0), (6.0, 7.0, 5.0)]).0);
}

#[test]
fn test_win32_process_telemetry_snapshot_is_valid() {
    let snap = sample_process_telemetry();
    let initial = snap
        .memory_mb
        .expect("K32GetProcessMemoryInfo must succeed on Windows");
    // Samples can be taken while other test threads allocate. Allow a fresh
    // read, but require a reported peak that actually covers every observed
    // working set; never rewrite the measured counters.
    let retries = (0..3).map(|_| {
        std::thread::sleep(Duration::from_millis(1));
        sample_process_telemetry()
            .memory_mb
            .expect("K32GetProcessMemoryInfo retry must succeed on Windows")
    });
    let (coherent, observed) = validate_memory_samples(std::iter::once(initial).chain(retries));
    assert!(
        coherent,
        "reported peak must cover the observed high-water mark: {observed:?}"
    );
    assert!(
        snap.handle_count.unwrap_or(0) > 0,
        "process handle count must be positive"
    );
    assert!(
        snap.thread_count.unwrap_or(0) >= 1,
        "process thread count must be >= 1"
    );
}

#[test]
fn test_isolated_snapshot_fixture_preserves_preexisting_state() {
    let tmp = tempdir().expect("create isolated temp dir for preservation test");
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).expect("create journal");
    let startup_dir = tmp.path().join("startup_fixture");
    fs::create_dir_all(&startup_dir).expect("create startup fixture dir");

    let preexisting_target = startup_dir.join("bench_startup_item.lnk");
    let preexisting_target_bytes = b"preexisting-target-content";
    fs::write(&preexisting_target, preexisting_target_bytes).expect("write preexisting target");

    let preexisting_sibling = startup_dir.join("preexisting_other.lnk");
    let preexisting_sibling_bytes = b"preexisting-sibling-content";
    fs::write(&preexisting_sibling, preexisting_sibling_bytes).expect("write preexisting sibling");

    for iter in 0..2 {
        let (create_ms, revert_ms) =
            run_isolated_snapshot_cycle(&journal, &startup_dir, &preexisting_target, iter);
        assert!(create_ms.is_finite() && create_ms >= 0.0);
        assert!(revert_ms.is_finite() && revert_ms >= 0.0);
    }

    assert!(
        preexisting_target.exists(),
        "pre-existing target file must be preserved after revert, never unconditionally deleted"
    );
    assert_eq!(
        fs::read(&preexisting_target).expect("read restored target"),
        preexisting_target_bytes
    );
    assert!(
        !startup_dir.join("bench_startup_item.lnk.disabled").exists(),
        "temporary .disabled file must be restored back to original path"
    );
    assert_eq!(
        fs::read(&preexisting_sibling).expect("read preexisting sibling"),
        preexisting_sibling_bytes,
        "pre-existing sibling file must remain untouched"
    );
}

#[test]
#[ignore = "run via release perf-benchmarks CI job"]
fn run_core_perf_suite() {
    let mut metrics: Vec<MetricRecord> = Vec::new();

    // 1. Hardware detection: cold first call (populates OnceLock) vs uncached vs warm cached
    let cold_hw_start = Instant::now();
    let cold_profile = get_hardware_profile();
    let cold_hw_ms = duration_ms(cold_hw_start.elapsed());
    assert!(cold_profile.cpu.logical_cores >= 1);
    metrics.push(
        measured_metric(
            "hardware_detection_cold_ms",
            "engine",
            "Hardware detection (cold OnceLock init)",
            "ms",
            "synthetic_harness",
            "cold",
            &[cold_hw_ms],
        )
        .with_notes("First get_hardware_profile() call in process populating OnceLock cache."),
    );

    let mut uncached_hw_samples = Vec::with_capacity(10);
    for _ in 0..10 {
        let start = Instant::now();
        let cpu = detect_cpu_architecture();
        let sys = detect_system_capabilities();
        uncached_hw_samples.push(duration_ms(start.elapsed()));
        assert!(cpu.logical_cores >= 1);
        assert!(sys.total_ram_mb > 0);
    }
    metrics.push(
        measured_metric(
            "hardware_detection_uncached_ms",
            "engine",
            "Hardware detection (uncached Win32 syscalls)",
            "ms",
            "synthetic_harness",
            "cold",
            &uncached_hw_samples,
        )
        .with_notes(
            "Direct detect_cpu_architecture() + detect_system_capabilities() bypassing OnceLock.",
        ),
    );

    let mut warm_hw_samples = Vec::with_capacity(1000);
    for _ in 0..1000 {
        let start = Instant::now();
        let profile = get_hardware_profile();
        warm_hw_samples.push(duration_ms(start.elapsed()));
        assert!(profile.cpu.logical_cores >= 1);
    }
    metrics.push(
        measured_metric(
            "hardware_detection_warm_cached_ms",
            "engine",
            "Hardware detection (warm OnceLock cache hit)",
            "ms",
            "synthetic_harness",
            "warm",
            &warm_hw_samples,
        )
        .with_notes("1000 cached get_hardware_profile() calls after OnceLock initialization."),
    );

    // 2. Idle resource snapshot before heavy workloads
    let idle_telemetry = sample_process_telemetry();
    match idle_telemetry.memory_mb {
        Some((working_set_mb, _, private_usage_mb)) => {
            metrics.push(measured_metric(
                "core_idle_ram_working_set_mb",
                "memory",
                "Core harness idle RAM (WorkingSetSize)",
                "mb",
                "synthetic_harness",
                "steady",
                &[working_set_mb],
            ).with_notes("K32GetProcessMemoryInfo WorkingSetSize after hardware init, before journal/daemon workloads."));
            metrics.push(measured_metric(
                "core_idle_ram_private_usage_mb",
                "memory",
                "Core harness idle RAM (PrivateUsage)",
                "mb",
                "synthetic_harness",
                "steady",
                &[private_usage_mb],
            ).with_notes("K32GetProcessMemoryInfo PrivateUsage after hardware init, before journal/daemon workloads."));
        }
        None => {
            let reason = "Win32 K32GetProcessMemoryInfo returned 0 before workloads";
            metrics.push(unavailable_metric(
                "core_idle_ram_working_set_mb",
                "memory",
                "Core harness idle RAM (WorkingSetSize)",
                "mb",
                "synthetic_harness",
                "steady",
                reason,
            ));
            metrics.push(unavailable_metric(
                "core_idle_ram_private_usage_mb",
                "memory",
                "Core harness idle RAM (PrivateUsage)",
                "mb",
                "synthetic_harness",
                "steady",
                reason,
            ));
        }
    }
    match idle_telemetry.handle_count {
        Some(h) => metrics.push(
            measured_metric(
                "core_process_handle_count_idle",
                "resources",
                "Core harness process handle count (idle)",
                "count",
                "synthetic_harness",
                "steady",
                &[h as f64],
            )
            .with_notes("Win32 GetProcessHandleCount before benchmark workloads."),
        ),
        None => metrics.push(unavailable_metric(
            "core_process_handle_count_idle",
            "resources",
            "Core harness process handle count (idle)",
            "count",
            "synthetic_harness",
            "steady",
            "Win32 GetProcessHandleCount returned 0",
        )),
    }
    match idle_telemetry.thread_count {
        Some(t) => metrics.push(
            measured_metric(
                "core_process_thread_count_idle",
                "resources",
                "Core harness process thread count (idle)",
                "count",
                "synthetic_harness",
                "steady",
                &[t as f64],
            )
            .with_notes(
                "Win32 CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD) thread count before workloads.",
            ),
        ),
        None => metrics.push(unavailable_metric(
            "core_process_thread_count_idle",
            "resources",
            "Core harness process thread count (idle)",
            "count",
            "synthetic_harness",
            "steady",
            "Win32 CreateToolhelp32Snapshot failed to enumerate threads",
        )),
    }

    // 3. Snapshot creation and restoration duration (isolated disposable temp dir fixture;
    //    never writes to live HKCU/HKLM registry keys or deletes pre-existing user state)
    let tmp = tempdir().expect("create isolated temp dir for journal benchmark");
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).expect("create journal");
    let startup_dir = tmp.path().join("startup_fixture");
    fs::create_dir_all(&startup_dir).expect("create isolated startup fixture dir");
    let fixture_file = startup_dir.join("ci_bench_startup_item.lnk");
    let fixture_payload = b"win-tweak-ci-perf-fixture";
    fs::write(&fixture_file, fixture_payload).expect("write disposable fixture file");

    const SNAP_WARMUP: usize = 2;
    const SNAP_ITERS: usize = 20;
    let mut snap_create_samples = Vec::with_capacity(SNAP_ITERS);
    let mut snap_revert_samples = Vec::with_capacity(SNAP_ITERS);

    for i in 0..(SNAP_WARMUP + SNAP_ITERS) {
        let (create_ms, revert_ms) =
            run_isolated_snapshot_cycle(&journal, &startup_dir, &fixture_file, i);

        if i >= SNAP_WARMUP {
            snap_create_samples.push(create_ms);
            snap_revert_samples.push(revert_ms);
        }
    }
    assert_eq!(
        fs::read(&fixture_file).expect("verify fixture preserved after benchmark cycles"),
        fixture_payload
    );

    metrics.push(measured_metric(
        "snapshot_creation_ms",
        "engine",
        "Snapshot creation & atomic disk write",
        "ms",
        "synthetic_harness",
        "warm",
        &snap_create_samples,
    ).with_notes("Isolated tempdir journal start_snapshot + disposable startup file-move fixture + complete_snapshot (2 warmup + 20 measured; zero live registry writes)."));
    metrics.push(measured_metric(
        "snapshot_restoration_ms",
        "engine",
        "Snapshot restoration / journal rollback",
        "ms",
        "synthetic_harness",
        "warm",
        &snap_revert_samples,
    ).with_notes("Isolated tempdir journal.revert_with_startup_dir restoring disposable fixture file (2 warmup + 20 measured; preserves pre-existing state)."));

    // 4. Background daemon single cycle duration (strictly read-only / no-op config)
    let mut daemon_state = DaemonState::default();
    let daemon_config = DaemonConfig {
        poll_interval_ms: 5000,
        known_games: vec!["nonexistent_ci_bench_game_xyz_999.exe".to_string()],
        boost_priority: false,
        trim_working_sets: false,
        lock_timer_resolution: false,
        timer_resolution_ms: 0.5,
    };

    const DAEMON_WARMUP: usize = 2;
    const DAEMON_ITERS: usize = 25;
    let mut daemon_samples = Vec::with_capacity(DAEMON_ITERS);
    for i in 0..(DAEMON_WARMUP + DAEMON_ITERS) {
        let start = Instant::now();
        let events = run_daemon_single_cycle(&mut daemon_state, &daemon_config);
        let elapsed_ms = duration_ms(start.elapsed());
        assert!(!events.is_empty());
        if i >= DAEMON_WARMUP {
            daemon_samples.push(elapsed_ms);
        }
    }
    metrics.push(measured_metric(
        "daemon_cycle_ms",
        "engine",
        "Background daemon single cycle (read-only)",
        "ms",
        "synthetic_harness",
        "warm",
        &daemon_samples,
    ).with_notes("run_daemon_single_cycle with boost_priority/trim_working_sets/lock_timer_resolution all false (2 warmup + 25 measured)."));

    // 5. Post-workload peak memory, handles, and threads
    let post_telemetry = sample_process_telemetry();
    match post_telemetry.memory_mb {
        Some((_, peak_working_set_mb, _)) => metrics.push(measured_metric(
            "core_peak_working_set_mb",
            "memory",
            "Core harness peak memory (PeakWorkingSetSize)",
            "mb",
            "synthetic_harness",
            "steady",
            &[peak_working_set_mb],
        ).with_notes("K32GetProcessMemoryInfo PeakWorkingSetSize after hardware, journal, and daemon workloads.")),
        None => metrics.push(unavailable_metric(
            "core_peak_working_set_mb",
            "memory",
            "Core harness peak memory (PeakWorkingSetSize)",
            "mb",
            "synthetic_harness",
            "steady",
            "Win32 K32GetProcessMemoryInfo returned 0 after workloads",
        )),
    }
    match post_telemetry.handle_count {
        Some(h) => metrics.push(
            measured_metric(
                "core_process_handle_count_post_workload",
                "resources",
                "Core harness process handle count (post-workload)",
                "count",
                "synthetic_harness",
                "steady",
                &[h as f64],
            )
            .with_notes("Win32 GetProcessHandleCount after benchmark cycles."),
        ),
        None => metrics.push(unavailable_metric(
            "core_process_handle_count_post_workload",
            "resources",
            "Core harness process handle count (post-workload)",
            "count",
            "synthetic_harness",
            "steady",
            "Win32 GetProcessHandleCount returned 0",
        )),
    }
    match post_telemetry.thread_count {
        Some(t) => metrics.push(measured_metric(
            "core_process_thread_count_post_workload",
            "resources",
            "Core harness process thread count (post-workload)",
            "count",
            "synthetic_harness",
            "steady",
            &[t as f64],
        ).with_notes("Win32 CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD) thread count after benchmark cycles.")),
        None => metrics.push(unavailable_metric(
            "core_process_thread_count_post_workload",
            "resources",
            "Core harness process thread count (post-workload)",
            "count",
            "synthetic_harness",
            "steady",
            "Win32 CreateToolhelp32Snapshot failed to enumerate threads",
        )),
    }

    println!("\n=== CORE RELEASE PERF SUITE SUMMARY ===");
    for m in &metrics {
        if let Some(s) = &m.stats {
            println!(
                "  [{}][{}] {}: median={:.4} {} | p95={:.4} {} | n={}",
                m.measurement_kind,
                m.cold_warm,
                m.id,
                s.median,
                m.unit,
                s.p95,
                m.unit,
                s.sample_count
            );
        } else {
            println!(
                "  [{}][{}] {}: UNAVAILABLE ({})",
                m.measurement_kind,
                m.cold_warm,
                m.id,
                m.reason.as_deref().unwrap_or("unknown")
            );
        }
    }

    if let Ok(out_path) = env::var("WIN_TWEAK_CORE_PERF_OUT") {
        let path = PathBuf::from(out_path);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).expect("create output directory");
            }
        }
        let payload = serde_json::to_string_pretty(&metrics).expect("serialize core metrics");
        fs::write(&path, payload).expect("write core perf JSON");
        println!("Wrote core performance metrics to {}", path.display());
    }
}
