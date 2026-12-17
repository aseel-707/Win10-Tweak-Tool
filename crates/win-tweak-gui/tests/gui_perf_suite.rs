use eframe::egui;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use win_tweak_core::journal::Journal;
use win_tweak_gui::{ActiveTab, AppLang, TweakToolApp};

const ALL_TABS: [ActiveTab; 12] = [
    ActiveTab::Security,
    ActiveTab::Gaming,
    ActiveTab::CpuTune,
    ActiveTab::Cleanup,
    ActiveTab::Network,
    ActiveTab::Win11Ui,
    ActiveTab::Debloat,
    ActiveTab::Apps,
    ActiveTab::Startup,
    ActiveTab::Repair,
    ActiveTab::Hardening,
    ActiveTab::Restore,
];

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
#[allow(non_snake_case)]
struct FileTime {
    dwLowDateTime: u32,
    dwHighDateTime: u32,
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
    fn GetProcessTimes(
        hProcess: isize,
        lpCreationTime: *mut FileTime,
        lpExitTime: *mut FileTime,
        lpKernelTime: *mut FileTime,
        lpUserTime: *mut FileTime,
    ) -> i32;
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

fn filetime_to_100ns(ft: &FileTime) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn sample_process_cpu_time_100ns() -> Option<u64> {
    // SAFETY: All four `FILETIME` pointers refer to valid stack-allocated structs and
    // `GetCurrentProcess()` returns the current process pseudo-handle.
    unsafe {
        let mut creation = std::mem::zeroed();
        let mut exit = std::mem::zeroed();
        let mut kernel = std::mem::zeroed();
        let mut user = std::mem::zeroed();
        let ok = GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        );
        if ok != 0 {
            Some(filetime_to_100ns(&kernel).saturating_add(filetime_to_100ns(&user)))
        } else {
            None
        }
    }
}

fn sample_process_memory_mb() -> Option<(f64, f64, f64)> {
    // SAFETY: `counters` is zero-initialized with `cb` set to its exact struct size.
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb);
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
    // SAFETY: `count` is a valid mutable pointer and `GetCurrentProcess()` is always valid.
    let ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
    if ok != 0 {
        Some(count)
    } else {
        None
    }
}

fn sample_process_thread_count() -> Option<u32> {
    // SAFETY: Toolhelp snapshot handle is validated and closed before return.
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

fn bench_raw_input() -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1080.0, 760.0),
        )),
        ..Default::default()
    }
}

fn duration_ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

struct TempBenchDir {
    path: PathBuf,
}

impl TempBenchDir {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("win_tweak_{prefix}_{pid}_{seq}_{nanos}"));
        fs::create_dir_all(&path).expect("create isolated temporary benchmark directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempBenchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn new_isolated_gui_app(snapshot_dir: PathBuf) -> TweakToolApp {
    let journal = Journal::new(Some(snapshot_dir))
        .expect("create isolated temporary restore journal for headless GUI harness");
    TweakToolApp::with_journal(Arc::new(journal))
}

fn render_restore_tab_until_loaded(app: &mut TweakToolApp, ctx: &egui::Context) {
    app.set_active_tab(ActiveTab::Restore);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let out = ctx.run(bench_raw_input(), |ctx| {
            app.render_ui(ctx);
        });
        assert!(!out.shapes.is_empty());
        if app.loaded_snapshots().is_some() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for Restore tab snapshots to finish loading");
}

#[test]
fn test_gui_perf_stats_calculation() {
    let stats = compute_stats(&[12.0, 4.0, 8.0, 16.0, 20.0]);
    assert_eq!(stats.sample_count, 5);
    assert_eq!(stats.median, 12.0);
    assert_eq!(stats.p95, 20.0);
    assert_eq!(stats.min, 4.0);
    assert_eq!(stats.max, 20.0);
    assert_eq!(stats.mean, 12.0);
}

#[test]
fn test_headless_gui_harness_isolates_restore_journal() {
    let default_dir = Journal::default_dir();
    let default_dir_existed_before = default_dir.exists();
    let temp_root = TempBenchDir::new("gui_restore_isolation_test");

    // Populate a separate store outside the harness's isolated directory to simulate normal backups.
    let other_store_dir = temp_root.path().join("simulated_normal_store");
    let other_journal =
        Journal::new(Some(other_store_dir.clone())).expect("create simulated normal store journal");
    other_journal
        .start_snapshot(&["safe".to_string()])
        .expect("start simulated normal store snapshot");
    other_journal
        .complete_snapshot("SimulatedNormalStoreSnapshot", &[])
        .expect("complete simulated normal store snapshot");

    // 1. Empty isolated directory: must not read normal backups or create the default backup folder.
    let empty_isolated_dir = temp_root.path().join("empty_isolated_snapshots");
    let mut app = new_isolated_gui_app(empty_isolated_dir.clone());
    assert_eq!(app.journal_dir(), empty_isolated_dir.as_path());
    assert_ne!(app.journal_dir(), default_dir.as_path());

    let ctx = egui::Context::default();
    render_restore_tab_until_loaded(&mut app, &ctx);
    assert_eq!(
        app.loaded_snapshots().map(<[_]>::len),
        Some(0),
        "headless GUI harness with empty temp journal must not read normal restore backups"
    );
    if !default_dir_existed_before {
        assert!(
            !default_dir.exists(),
            "headless GUI harness must not create the default backup directory ({})",
            default_dir.display()
        );
    }

    // 2. Populated isolated directory: Restore tab must read only snapshots from the isolated dir.
    let populated_isolated_dir = temp_root.path().join("populated_isolated_snapshots");
    let fixture_journal = Journal::new(Some(populated_isolated_dir.clone()))
        .expect("create populated isolated fixture journal");
    fixture_journal
        .start_snapshot(&["telemetry".to_string()])
        .expect("start isolated fixture snapshot");
    fixture_journal
        .complete_snapshot("IsolatedGuiHarnessSnapshot", &[])
        .expect("complete isolated fixture snapshot");

    let mut app_with_fixture = new_isolated_gui_app(populated_isolated_dir.clone());
    assert_eq!(
        app_with_fixture.journal_dir(),
        populated_isolated_dir.as_path()
    );
    render_restore_tab_until_loaded(&mut app_with_fixture, &ctx);

    let loaded = app_with_fixture
        .loaded_snapshots()
        .expect("isolated fixture snapshots must be loaded");
    assert_eq!(
        loaded.len(),
        1,
        "Restore tab must load only the isolated temp fixture snapshot"
    );
    assert_eq!(
        loaded[0].path.parent(),
        Some(populated_isolated_dir.as_path())
    );
    assert_eq!(loaded[0].options, vec!["telemetry".to_string()]);
    if !default_dir_existed_before {
        assert!(
            !default_dir.exists(),
            "headless GUI harness must not create the default backup directory ({})",
            default_dir.display()
        );
    }
}

#[test]
#[ignore = "run via release perf-benchmarks CI job"]
fn run_gui_perf_suite() {
    let mut metrics: Vec<MetricRecord> = Vec::new();
    let default_dir = Journal::default_dir();
    let default_dir_existed_before = default_dir.exists();
    let bench_dir = TempBenchDir::new("gui_perf_suite");
    let logical_cores = std::thread::available_parallelism()
        .map(|p| p.get() as f64)
        .unwrap_or(1.0);

    // 1. Cold headless isolated TweakToolApp initialization + cold first rendered frame
    let cold_snapshot_dir = bench_dir.path().join("cold_snapshots");
    let cold_init_start = Instant::now();
    let mut app = new_isolated_gui_app(cold_snapshot_dir);
    let cold_init_ms = duration_ms(cold_init_start.elapsed());

    let ctx = egui::Context::default();
    let cold_frame_start = Instant::now();
    let first_out = ctx.run(bench_raw_input(), |ctx| {
        app.render_ui(ctx);
    });
    let cold_first_frame_ms = duration_ms(cold_frame_start.elapsed());
    assert!(
        !first_out.shapes.is_empty(),
        "First rendered frame must emit egui shapes"
    );

    metrics.push(measured_metric(
        "gui_harness_cold_init_ms",
        "startup",
        "GUI headless cold init (isolated temp journal)",
        "ms",
        "synthetic_harness",
        "cold",
        &[cold_init_ms],
    ).with_notes("First isolated TweakToolApp::with_journal() call in process using a temporary snapshot dir; excludes OS window and wgpu initialization."));
    metrics.push(measured_metric(
        "gui_harness_cold_first_frame_ms",
        "rendering",
        "Time to first rendered frame (headless egui, cold)",
        "ms",
        "synthetic_harness",
        "cold",
        &[cold_first_frame_ms],
    ).with_notes("First headless egui::Context::run + render_ui CPU layout/tessellation; excludes GPU submission."));

    // 2. Idle settle: CPU usage (GetProcessTimes), idle RAM, handle count, thread count
    thread::sleep(Duration::from_millis(200));

    let mut idle_cpu_samples = Vec::with_capacity(5);
    let mut cpu_sampling_ok = true;
    for _ in 0..5 {
        let Some(t0) = sample_process_cpu_time_100ns() else {
            cpu_sampling_ok = false;
            break;
        };
        let wall_start = Instant::now();
        thread::sleep(Duration::from_millis(250));
        let wall_100ns = wall_start.elapsed().as_nanos() as f64 / 100.0;
        let Some(t1) = sample_process_cpu_time_100ns() else {
            cpu_sampling_ok = false;
            break;
        };
        let delta_cpu = t1.saturating_sub(t0) as f64;
        let pct = if wall_100ns > 0.0 {
            (delta_cpu / (wall_100ns * logical_cores)) * 100.0
        } else {
            0.0
        };
        idle_cpu_samples.push(pct);
    }

    if cpu_sampling_ok && !idle_cpu_samples.is_empty() {
        metrics.push(measured_metric(
            "gui_harness_idle_cpu_percent",
            "cpu",
            "Idle CPU usage (headless GUI process, % total CPU)",
            "percent",
            "synthetic_harness",
            "steady",
            &idle_cpu_samples,
        ).with_notes("Win32 GetProcessTimes over 5 x 250 ms idle windows after init; excludes active eframe event loop."));
    } else {
        metrics.push(unavailable_metric(
            "gui_harness_idle_cpu_percent",
            "cpu",
            "Idle CPU usage (headless GUI process, % total CPU)",
            "percent",
            "synthetic_harness",
            "steady",
            "Win32 GetProcessTimes failed during idle sampling",
        ));
    }

    let idle_memory = sample_process_memory_mb();
    let idle_handles = sample_process_handle_count();
    let idle_threads = sample_process_thread_count();

    match idle_memory {
        Some((idle_ws_mb, _, idle_priv_mb)) => {
            metrics.push(measured_metric(
                "gui_harness_idle_ram_working_set_mb",
                "memory",
                "GUI harness idle RAM (WorkingSetSize)",
                "mb",
                "synthetic_harness",
                "steady",
                &[idle_ws_mb],
            ).with_notes("K32GetProcessMemoryInfo WorkingSetSize after TweakToolApp init, first frame, and idle settle."));
            metrics.push(measured_metric(
                "gui_harness_idle_ram_private_usage_mb",
                "memory",
                "GUI harness idle RAM (PrivateUsage)",
                "mb",
                "synthetic_harness",
                "steady",
                &[idle_priv_mb],
            ).with_notes("K32GetProcessMemoryInfo PrivateUsage after TweakToolApp init, first frame, and idle settle."));
        }
        None => {
            let reason = "Win32 K32GetProcessMemoryInfo returned 0 during idle sampling";
            metrics.push(unavailable_metric(
                "gui_harness_idle_ram_working_set_mb",
                "memory",
                "GUI harness idle RAM (WorkingSetSize)",
                "mb",
                "synthetic_harness",
                "steady",
                reason,
            ));
            metrics.push(unavailable_metric(
                "gui_harness_idle_ram_private_usage_mb",
                "memory",
                "GUI harness idle RAM (PrivateUsage)",
                "mb",
                "synthetic_harness",
                "steady",
                reason,
            ));
        }
    }
    match idle_handles {
        Some(h) => metrics.push(
            measured_metric(
                "gui_process_handle_count_idle",
                "resources",
                "GUI harness process handle count (idle)",
                "count",
                "synthetic_harness",
                "steady",
                &[h as f64],
            )
            .with_notes("Win32 GetProcessHandleCount after init and idle settle."),
        ),
        None => metrics.push(unavailable_metric(
            "gui_process_handle_count_idle",
            "resources",
            "GUI harness process handle count (idle)",
            "count",
            "synthetic_harness",
            "steady",
            "Win32 GetProcessHandleCount returned 0",
        )),
    }
    match idle_threads {
        Some(t) => metrics.push(measured_metric(
            "gui_process_thread_count_idle",
            "resources",
            "GUI harness process thread count (idle)",
            "count",
            "synthetic_harness",
            "steady",
            &[t as f64],
        ).with_notes("Win32 CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD) thread count after init and idle settle.")),
        None => metrics.push(unavailable_metric(
            "gui_process_thread_count_idle",
            "resources",
            "GUI harness process thread count (idle)",
            "count",
            "synthetic_harness",
            "steady",
            "Win32 CreateToolhelp32Snapshot failed to enumerate threads",
        )),
    }

    // 3. Warm headless init & warm first rendered frame (2 warmup + 10 measured)
    const INIT_WARMUP: usize = 2;
    const INIT_ITERS: usize = 10;
    let mut warm_init_samples = Vec::with_capacity(INIT_ITERS);
    let mut warm_first_frame_samples = Vec::with_capacity(INIT_ITERS);

    for i in 0..(INIT_WARMUP + INIT_ITERS) {
        let iter_snapshot_dir = bench_dir.path().join(format!("warm_snapshots_{i}"));
        let t_init = Instant::now();
        let mut fresh_app = new_isolated_gui_app(iter_snapshot_dir);
        let init_ms = duration_ms(t_init.elapsed());

        let fresh_ctx = egui::Context::default();
        let t_frame = Instant::now();
        let out = fresh_ctx.run(bench_raw_input(), |ctx| {
            fresh_app.render_ui(ctx);
        });
        let frame_ms = duration_ms(t_frame.elapsed());
        assert!(!out.shapes.is_empty());

        if i >= INIT_WARMUP {
            warm_init_samples.push(init_ms);
            warm_first_frame_samples.push(frame_ms);
        }
    }

    metrics.push(
        measured_metric(
            "gui_harness_warm_init_ms",
            "startup",
            "GUI headless warm init (isolated temp journal)",
            "ms",
            "synthetic_harness",
            "warm",
            &warm_init_samples,
        )
        .with_notes(
            "Fresh isolated TweakToolApp::with_journal() using a temporary snapshot dir after warmup (2 warmup + 10 measured).",
        ),
    );
    metrics.push(measured_metric(
        "gui_harness_warm_first_frame_ms",
        "rendering",
        "Time to first rendered frame (headless egui, warm)",
        "ms",
        "synthetic_harness",
        "warm",
        &warm_first_frame_samples,
    ).with_notes("First render_ui on fresh headless egui::Context after warmup (2 warmup + 10 measured)."));

    // 4. UI frame time across all 12 tabs + consecutive steady-state frames (English & Arabic)
    for (lang, id, label) in [
        (
            AppLang::English,
            "gui_ui_frame_time_en_ms",
            "UI frame time across all 12 tabs (headless egui, English)",
        ),
        (
            AppLang::Arabic,
            "gui_ui_frame_time_ar_ms",
            "UI frame time across all 12 tabs (headless egui, Arabic RTL)",
        ),
    ] {
        app.set_lang(lang);
        // Warmup pass across all 12 tabs
        for tab in ALL_TABS {
            app.set_active_tab(tab);
            let _ = ctx.run(bench_raw_input(), |ctx| {
                app.render_ui(ctx);
            });
        }

        const FRAMES_PER_TAB: usize = 5;
        let mut frame_samples = Vec::with_capacity(ALL_TABS.len() * FRAMES_PER_TAB);
        for tab in ALL_TABS {
            app.set_active_tab(tab);
            for _ in 0..FRAMES_PER_TAB {
                let start = Instant::now();
                let out = ctx.run(bench_raw_input(), |ctx| {
                    app.render_ui(ctx);
                });
                frame_samples.push(duration_ms(start.elapsed()));
                assert!(!out.shapes.is_empty());
            }
        }

        metrics.push(measured_metric(
            id,
            "rendering",
            label,
            "ms",
            "synthetic_harness",
            "warm",
            &frame_samples,
        ).with_notes("5 consecutive steady-state headless egui frames per tab across all 12 tabs (60 frames total)."));
    }

    // 5. Tab switching latency across all 12 tabs (1 warmup cycle + 5 measured cycles = 60 switches)
    app.set_lang(AppLang::English);
    for tab in ALL_TABS {
        app.set_active_tab(tab);
        let _ = ctx.run(bench_raw_input(), |ctx| {
            app.render_ui(ctx);
        });
    }

    const SWITCH_CYCLES: usize = 5;
    let mut tab_switch_samples = Vec::with_capacity(ALL_TABS.len() * SWITCH_CYCLES);
    for _ in 0..SWITCH_CYCLES {
        for tab in ALL_TABS {
            let start = Instant::now();
            app.set_active_tab(tab);
            let out = ctx.run(bench_raw_input(), |ctx| {
                app.render_ui(ctx);
            });
            tab_switch_samples.push(duration_ms(start.elapsed()));
            assert!(!out.shapes.is_empty());
        }
    }

    metrics.push(measured_metric(
        "gui_tab_switch_latency_ms",
        "rendering",
        "Tab switching latency across all 12 tabs (headless egui)",
        "ms",
        "synthetic_harness",
        "warm",
        &tab_switch_samples,
    ).with_notes("set_active_tab + full headless egui render frame across all 12 tabs x 5 cycles (60 switches)."));

    // 6. Post-workload peak memory, handles, and threads
    let post_memory = sample_process_memory_mb();
    let post_handles = sample_process_handle_count();
    let post_threads = sample_process_thread_count();

    match post_memory {
        Some((_, peak_ws_mb, _)) => metrics.push(measured_metric(
            "gui_peak_working_set_mb",
            "memory",
            "GUI harness peak memory (PeakWorkingSetSize)",
            "mb",
            "synthetic_harness",
            "steady",
            &[peak_ws_mb],
        ).with_notes("K32GetProcessMemoryInfo PeakWorkingSetSize after all 12-tab rendering and tab-switching workloads.")),
        None => metrics.push(unavailable_metric(
            "gui_peak_working_set_mb",
            "memory",
            "GUI harness peak memory (PeakWorkingSetSize)",
            "mb",
            "synthetic_harness",
            "steady",
            "Win32 K32GetProcessMemoryInfo returned 0 after GUI workloads",
        )),
    }
    match post_handles {
        Some(h) => metrics.push(
            measured_metric(
                "gui_process_handle_count_post_workload",
                "resources",
                "GUI harness process handle count (post-workload)",
                "count",
                "synthetic_harness",
                "steady",
                &[h as f64],
            )
            .with_notes("Win32 GetProcessHandleCount after GUI benchmark workloads."),
        ),
        None => metrics.push(unavailable_metric(
            "gui_process_handle_count_post_workload",
            "resources",
            "GUI harness process handle count (post-workload)",
            "count",
            "synthetic_harness",
            "steady",
            "Win32 GetProcessHandleCount returned 0",
        )),
    }
    match post_threads {
        Some(t) => metrics.push(measured_metric(
            "gui_process_thread_count_post_workload",
            "resources",
            "GUI harness process thread count (post-workload)",
            "count",
            "synthetic_harness",
            "steady",
            &[t as f64],
        ).with_notes("Win32 CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD) thread count after GUI workloads.")),
        None => metrics.push(unavailable_metric(
            "gui_process_thread_count_post_workload",
            "resources",
            "GUI harness process thread count (post-workload)",
            "count",
            "synthetic_harness",
            "steady",
            "Win32 CreateToolhelp32Snapshot failed to enumerate threads",
        )),
    }

    if !default_dir_existed_before {
        assert!(
            !default_dir.exists(),
            "headless GUI perf suite must not create the default backup directory ({})",
            default_dir.display()
        );
    }

    // 7. Honest unavailable markers for real windowed GPU metrics on headless windows-latest
    let headless_reason = "GitHub-hosted windows-latest runners operate headless without an interactive desktop/hardware GPU swapchain; windowed eframe/wgpu metrics cannot be reliably measured here.";
    metrics.push(unavailable_metric(
        "gui_windowed_cold_startup_ms",
        "startup",
        "Windowed GUI cold startup (eframe/wgpu)",
        "ms",
        "actual_app",
        "cold",
        headless_reason,
    ));
    metrics.push(unavailable_metric(
        "gui_windowed_first_frame_ms",
        "rendering",
        "Windowed GUI time to first GPU-presented frame",
        "ms",
        "actual_app",
        "cold",
        headless_reason,
    ));
    metrics.push(unavailable_metric(
        "gui_windowed_idle_cpu_percent",
        "cpu",
        "Windowed GUI idle CPU usage (live eframe event loop)",
        "percent",
        "actual_app",
        "steady",
        headless_reason,
    ));

    println!("\n=== GUI HEADLESS RELEASE PERF SUITE SUMMARY ===");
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

    if let Ok(out_path) = env::var("WIN_TWEAK_GUI_PERF_OUT") {
        let path = PathBuf::from(out_path);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).expect("create output directory");
            }
        }
        let payload = serde_json::to_string_pretty(&metrics).expect("serialize gui metrics");
        fs::write(&path, payload).expect("write gui perf JSON");
        println!("Wrote GUI performance metrics to {}", path.display());
    }
}
