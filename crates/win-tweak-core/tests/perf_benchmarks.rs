use serde_json::json;
use std::fs;
use std::time::Instant;
use tempfile::tempdir;
use win_tweak_core::catalog::{catalog_slice, find_tweak, get_catalog};
use win_tweak_core::cleaner::clear_safe_directory_with_stats;
use win_tweak_core::crypto::compute_sha256;
use win_tweak_core::daemon::{run_daemon_single_cycle, DaemonConfig, DaemonState};
use win_tweak_core::hardware::get_hardware_profile;
use win_tweak_core::journal::Journal;
use win_tweak_core::models::{canonical_registry_id, RegistrySnapshotEntry, Snapshot};
use win_tweak_core::plan::get_tweak_plan;
use win_tweak_core::presets::{
    diff_keys, export_profile, get_presets, import_profile_with_info, presets_map,
};
use win_tweak_core::registry::{
    parse_registry_path, reg_get_raw, reg_remove_key_if_empty, reg_remove_value, reg_set_raw,
};

#[repr(C)]
#[allow(non_snake_case)]
struct PROCESS_MEMORY_COUNTERS {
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
}

extern "system" {
    fn GetCurrentProcess() -> isize;
    fn K32GetProcessMemoryInfo(
        hProcess: isize,
        ppsmps: *mut PROCESS_MEMORY_COUNTERS,
        cb: u32,
    ) -> i32;
}

fn get_process_memory() -> (f64, f64, f64, f64) {
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let proc = GetCurrentProcess();
        let ok = K32GetProcessMemoryInfo(
            proc,
            &mut counters,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        );
        if ok != 0 {
            let ws_mb = counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
            let peak_ws_mb = counters.PeakWorkingSetSize as f64 / (1024.0 * 1024.0);
            let priv_mb = counters.PagefileUsage as f64 / (1024.0 * 1024.0);
            let peak_priv_mb = counters.PeakPagefileUsage as f64 / (1024.0 * 1024.0);
            (ws_mb, peak_ws_mb, priv_mb, peak_priv_mb)
        } else {
            (0.0, 0.0, 0.0, 0.0)
        }
    }
}

#[test]
fn test_performance_and_latency_benchmarks() {
    println!("\n==================================================================");
    println!("     WIN10-TWEAK-TOOL RUST ENGINE PERFORMANCE BENCHMARKS         ");
    println!("==================================================================");

    // 1. Catalog Retrieval Latency
    let mut catalog_durations = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        let cat = get_catalog();
        catalog_durations.push(start.elapsed());
        assert_eq!(cat.len(), 71);
    }
    let avg_catalog_us = catalog_durations
        .iter()
        .map(|d| d.as_micros())
        .sum::<u128>() as f64
        / 100.0;
    println!(
        "[LATENCY] Catalog Retrieval (71 Tweaks): {:.2} µs ({:.4} ms)",
        avg_catalog_us,
        avg_catalog_us / 1000.0
    );

    // 2. Plan Generation Latency (Full Catalog 71 Tweaks)
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    let mut plan_durations = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        let plan = win_tweak_core::plan::get_catalog_readiness(&catalog_keys);
        plan_durations.push(start.elapsed());
        assert!(plan.success);
        assert_eq!(plan.items.len(), catalog_keys.len());
    }
    let avg_plan_us = plan_durations.iter().map(|d| d.as_micros()).sum::<u128>() as f64 / 100.0;
    println!(
        "[LATENCY] Plan Generation (Full 71 Options): {:.2} µs ({:.4} ms)",
        avg_plan_us,
        avg_plan_us / 1000.0
    );

    // 3. Plan Generation for Gaming Preset
    let presets = get_presets();
    let gaming_keys = &presets["Gaming"].keys;
    let mut gaming_plan_durations = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        let plan = get_tweak_plan(gaming_keys, &catalog_keys, false);
        gaming_plan_durations.push(start.elapsed());
        assert!(plan.success);
    }
    let avg_gaming_us = gaming_plan_durations
        .iter()
        .map(|d| d.as_micros())
        .sum::<u128>() as f64
        / 100.0;
    println!(
        "[LATENCY] Plan Generation (Gaming Preset {} Tweaks): {:.2} µs ({:.4} ms)",
        gaming_keys.len(),
        avg_gaming_us,
        avg_gaming_us / 1000.0
    );

    // 4. Registry Read/Write Roundtrip Latency (Win32 API)
    let test_key = "HKCU:\\Software\\WinTweakTest_BenchPerf";
    let mut reg_write_durations = Vec::new();
    let mut reg_read_durations = Vec::new();

    for i in 0..100 {
        let val_name = format!("BenchVal_{}", i);
        let write_start = Instant::now();
        reg_set_raw(test_key, &val_name, &json!(i), "DWord").unwrap();
        reg_write_durations.push(write_start.elapsed());

        let read_start = Instant::now();
        let _ = reg_get_raw(test_key, &val_name).unwrap();
        reg_read_durations.push(read_start.elapsed());

        let _ = reg_remove_value(test_key, &val_name);
    }
    let avg_write_us = reg_write_durations
        .iter()
        .map(|d| d.as_micros())
        .sum::<u128>() as f64
        / 100.0;
    let avg_read_us = reg_read_durations
        .iter()
        .map(|d| d.as_micros())
        .sum::<u128>() as f64
        / 100.0;
    println!(
        "[LATENCY] Win32 Registry SetValue (DWord): {:.2} µs ({:.4} ms)",
        avg_write_us,
        avg_write_us / 1000.0
    );
    println!(
        "[LATENCY] Win32 Registry GetValue: {:.2} µs ({:.4} ms)",
        avg_read_us,
        avg_read_us / 1000.0
    );

    // 5. Journal Transaction & Snapshot Disk Serialization
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let journal_test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let journal_val_name = "WinTweakBench_TxVal";

    let mut snap_durations = Vec::new();
    let mut revert_durations = Vec::new();

    for i in 0..20 {
        let opt_name = format!("bench_opt_{}", i);
        let snap_start = Instant::now();
        journal
            .start_snapshot(std::slice::from_ref(&opt_name))
            .unwrap();
        journal.set_current_key(Some(opt_name.clone()));
        journal
            .set_reg(journal_test_key, journal_val_name, &json!(999), "DWord")
            .unwrap();
        journal.complete_snapshot("BenchSnapshot", &[]).unwrap();
        snap_durations.push(snap_start.elapsed());

        let revert_start = Instant::now();
        let count = journal.revert(&[]).unwrap();
        revert_durations.push(revert_start.elapsed());
        assert_eq!(count, 1);
    }
    let _ = reg_remove_value(journal_test_key, journal_val_name);

    let avg_snap_ms =
        snap_durations.iter().map(|d| d.as_micros()).sum::<u128>() as f64 / 20.0 / 1000.0;
    let avg_revert_ms =
        revert_durations.iter().map(|d| d.as_micros()).sum::<u128>() as f64 / 20.0 / 1000.0;

    println!(
        "[LATENCY] Journal Snapshot Creation & Atomic Disk Write: {:.3} ms",
        avg_snap_ms
    );
    println!(
        "[LATENCY] Journal Revert & Rollback Transaction: {:.3} ms",
        avg_revert_ms
    );

    // 6. Memory Footprint (Win32 K32GetProcessMemoryInfo)
    let (ws, peak_ws, priv_mem, peak_priv) = get_process_memory();
    println!("------------------------------------------------------------------");
    println!("[RESOURCE FOOTPRINT] Win32 Process Memory Stats:");
    println!("  -> Current Working Set (Physical RAM): {:.2} MB", ws);
    println!("  -> Peak Working Set:                   {:.2} MB", peak_ws);
    println!(
        "  -> Current Private Committed Bytes:    {:.2} MB",
        priv_mem
    );
    println!(
        "  -> Peak Private Bytes:                 {:.2} MB",
        peak_priv
    );
    println!("==================================================================\n");

    assert!(
        ws < 50.0,
        "CLI engine memory footprint must be tiny (< 50 MB)"
    );

    // Clean up empty test registry subkey left by benchmark
    let _ = reg_remove_key_if_empty(test_key);
}

#[test]
fn test_benchmark_multi_entry_journal_transaction_and_revert() {
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    const ENTRY_COUNT: usize = 60;
    let opt = "bench_batch_tx".to_string();

    let start_tx = Instant::now();
    journal.start_snapshot(std::slice::from_ref(&opt)).unwrap();
    journal.set_current_key(Some(opt.clone()));
    for i in 0..ENTRY_COUNT {
        let name = format!("WinTweakBenchBatch_{:03}", i);
        journal
            .set_reg(test_key, &name, &json!(i), "DWord")
            .unwrap();
    }
    // Re-writing same keys under same owner should skip redundant disk rewrites
    for i in 0..10 {
        let name = format!("WinTweakBenchBatch_{:03}", i);
        journal
            .set_reg(test_key, &name, &json!(i + 1000), "DWord")
            .unwrap();
    }
    journal.set_current_key(None);
    journal.complete_snapshot("Completed", &[]).unwrap();
    let tx_ms = start_tx.elapsed().as_secs_f64() * 1000.0;

    assert_eq!(
        journal.snapshot_rewrite_count(),
        2,
        "60-entry transaction must perform only 2 full snapshot rewrites (start_snapshot + complete_snapshot)"
    );
    for entry in fs::read_dir(&snap_dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().to_string();
        assert!(
            !name.ends_with(".wal") && !name.ends_with(".tmp"),
            "Unexpected leftover sidecar/temp file after completion: {}",
            name
        );
    }

    let start_revert = Instant::now();
    let restored = journal.revert(&[]).unwrap();
    let revert_ms = start_revert.elapsed().as_secs_f64() * 1000.0;

    for i in 0..ENTRY_COUNT {
        let name = format!("WinTweakBenchBatch_{:03}", i);
        let _ = reg_remove_value(test_key, &name);
    }

    assert_eq!(restored, 1);
    println!(
        "[PERF] Multi-entry Journal ({} entries + 10 rewrites): tx={:.2} ms, revert={:.2} ms",
        ENTRY_COUNT, tx_ms, revert_ms
    );
}

#[test]
fn test_benchmark_multi_snapshot_history_revert_scaling() {
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    const SNAPSHOT_COUNT: usize = 25;
    const ENTRIES_PER_SNAPSHOT: usize = 10;

    for s in 0..SNAPSHOT_COUNT {
        let opt = format!("history_opt_{s:02}");
        journal.start_snapshot(std::slice::from_ref(&opt)).unwrap();
        journal.set_current_key(Some(opt));
        for e in 0..ENTRIES_PER_SNAPSHOT {
            let name = format!("WinTweakBenchHist_{s:02}_{e:02}");
            journal
                .set_reg(test_key, &name, &json!((s * 100 + e) as u32), "DWord")
                .unwrap();
        }
        journal.set_current_key(None);
        journal.complete_snapshot("Completed", &[]).unwrap();
    }

    let start_revert = Instant::now();
    let restored = journal.revert(&[]).unwrap();
    let revert_ms = start_revert.elapsed().as_secs_f64() * 1000.0;

    for s in 0..SNAPSHOT_COUNT {
        for e in 0..ENTRIES_PER_SNAPSHOT {
            let name = format!("WinTweakBenchHist_{s:02}_{e:02}");
            let _ = reg_remove_value(test_key, &name);
        }
    }

    assert_eq!(restored, SNAPSHOT_COUNT);
    println!(
        "[PERF] Multi-snapshot History Revert ({} snapshots x {} entries): {:.2} ms ({:.2} ms/snapshot)",
        SNAPSHOT_COUNT,
        ENTRIES_PER_SNAPSHOT,
        revert_ms,
        revert_ms / SNAPSHOT_COUNT as f64
    );
}

#[test]
fn test_benchmark_diff_keys_gaming_and_max_presets() {
    let presets = presets_map();
    let gaming_keys = &presets["Gaming"].keys;
    let max_keys = &presets["Max"].keys;

    let start_gaming = Instant::now();
    let gaming_report = diff_keys(gaming_keys, false).unwrap();
    let gaming_ms = start_gaming.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(gaming_report.total_options, gaming_keys.len());
    assert!(!gaming_report.items.is_empty());

    let start_max = Instant::now();
    let max_report = diff_keys(max_keys, false).unwrap();
    let max_ms = start_max.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(max_report.total_options, max_keys.len());
    assert!(!max_report.items.is_empty());

    println!(
        "[PERF] Dry-run diff_keys: Gaming ({} opts)={:.2} ms ({} items) | Max ({} opts)={:.2} ms ({} items)",
        gaming_keys.len(),
        gaming_ms,
        gaming_report.items.len(),
        max_keys.len(),
        max_ms,
        max_report.items.len()
    );
}

#[test]
fn test_benchmark_cleaner_500_file_nested_tree() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("TempCleanBench");
    fs::create_dir_all(&root).unwrap();

    const SUBDIRS: usize = 20;
    const FILES_PER_DIR: usize = 25;
    const TOTAL_FILES: u64 = (SUBDIRS * FILES_PER_DIR) as u64;

    for d in 0..SUBDIRS {
        let dir = root
            .join(format!("lvl1_{:02}", d / 5))
            .join(format!("lvl2_{:02}", d));
        fs::create_dir_all(&dir).unwrap();
        for f in 0..FILES_PER_DIR {
            fs::write(
                dir.join(format!("file_{:02}.tmp", f)),
                b"benchmark_payload_data",
            )
            .unwrap();
        }
    }

    let start = Instant::now();
    let stats = clear_safe_directory_with_stats(&root).unwrap();
    let elapsed = start.elapsed();
    let elapsed_s = elapsed.as_secs_f64().max(1e-6);
    let files_per_sec = stats.files_removed as f64 / elapsed_s;

    assert_eq!(stats.files_removed, TOTAL_FILES);
    assert_eq!(stats.files_failed, 0);
    assert_eq!(stats.dirs_failed, 0);
    println!(
        "[PERF] Cleaner 500-file nested tree: {:.2} ms ({:.0} files/sec, {} dirs removed)",
        elapsed_s * 1000.0,
        files_per_sec,
        stats.dirs_removed
    );
}

#[test]
fn test_benchmark_snapshot_lookup_250_entries() {
    const N: usize = 250;
    let mut snap = Snapshot::default();
    let mut pairs = Vec::with_capacity(N);

    for i in 0..N {
        let path = format!("HKCU:\\Software\\WinTweakBench\\SubKey_{}", i / 10);
        let name = format!("Value_{:03}", i);
        let id = canonical_registry_id(&path, &name);
        snap.registry.insert(
            id,
            RegistrySnapshotEntry {
                path: path.clone(),
                name: name.clone(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(json!(i)),
                owners: vec!["safe".to_string()],
            },
        );
        pairs.push((path, name));
    }

    let start_hits = Instant::now();
    for _ in 0..20 {
        for (path, name) in &pairs {
            assert!(snap.find_registry_entry(path, name).is_some());
        }
    }
    let hit_elapsed_us = start_hits.elapsed().as_micros();
    let total_lookups = (N * 20) as f64;
    println!(
        "[PERF] Snapshot::find_registry_entry hits (250 entries, {} lookups): {} µs ({:.2} µs/lookup)",
        total_lookups as usize,
        hit_elapsed_us,
        hit_elapsed_us as f64 / total_lookups
    );
    // O(1) lookup hits must complete 5,000 lookups well under 250 ms even in debug builds
    assert!(
        hit_elapsed_us < 250_000,
        "Snapshot::find_registry_entry hit path regressed to O(N^2): took {} µs",
        hit_elapsed_us
    );

    let miss_pairs: Vec<(String, String)> = (0..N)
        .map(|i| {
            (
                format!("HKCU:\\Software\\WinTweakBench\\MissingKey_{}", i / 10),
                format!("MissingValue_{:03}", i),
            )
        })
        .collect();

    let start_misses = Instant::now();
    for _ in 0..20 {
        for (path, name) in &miss_pairs {
            assert!(snap.find_registry_entry(path, name).is_none());
        }
    }
    let miss_elapsed_us = start_misses.elapsed().as_micros();
    println!(
        "[PERF] Snapshot::find_registry_entry misses (250 entries, {} lookups): {} µs ({:.2} µs/lookup)",
        total_lookups as usize,
        miss_elapsed_us,
        miss_elapsed_us as f64 / total_lookups
    );
    // O(1) lookup misses must also complete 5,000 lookups well under 250 ms even in debug builds
    assert!(
        miss_elapsed_us < 250_000,
        "Snapshot::find_registry_entry miss path regressed to O(N^2): took {} µs",
        miss_elapsed_us
    );

    let start_mut_misses = Instant::now();
    for _ in 0..20 {
        for (path, name) in &miss_pairs {
            assert!(snap.find_registry_entry_mut(path, name).is_none());
        }
    }
    let mut_miss_elapsed_us = start_mut_misses.elapsed().as_micros();
    println!(
        "[PERF] Snapshot::find_registry_entry_mut misses (250 entries, {} lookups): {} µs ({:.2} µs/lookup)",
        total_lookups as usize,
        mut_miss_elapsed_us,
        mut_miss_elapsed_us as f64 / total_lookups
    );
    assert!(
        mut_miss_elapsed_us < 250_000,
        "Snapshot::find_registry_entry_mut miss path regressed to O(N^2): took {} µs",
        mut_miss_elapsed_us
    );
}

#[test]
fn test_benchmark_registry_path_parsing_and_canonical_id() {
    let samples = [
        ("HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection", "AllowTelemetry"),
        ("HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced", "TaskbarAl"),
        ("Microsoft.PowerShell.Core\\Registry::HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control", "WaitToKillServiceTimeout"),
        ("HKCU/Control Panel/Desktop", "MenuShowDelay"),
    ];

    const ITERS: usize = 2500;
    let start_parse = Instant::now();
    for _ in 0..ITERS {
        for (p, _) in &samples {
            let (_root, sub) = parse_registry_path(p).unwrap();
            assert!(!sub.is_empty());
        }
    }
    let parse_us = start_parse.elapsed().as_micros();

    let start_canon = Instant::now();
    for _ in 0..ITERS {
        for (p, n) in &samples {
            let id = canonical_registry_id(p, n);
            assert!(id.contains('|'));
        }
    }
    let canon_us = start_canon.elapsed().as_micros();

    let total = (ITERS * samples.len()) as f64;
    println!(
        "[PERF] parse_registry_path (10k): {} µs ({:.3} µs/op) | canonical_registry_id (10k): {} µs ({:.3} µs/op)",
        parse_us,
        parse_us as f64 / total,
        canon_us,
        canon_us as f64 / total
    );
}

#[test]
fn test_benchmark_crypto_sha256_and_profile_roundtrip() {
    let payload = vec![0x5Au8; 64 * 1024];
    const HASH_ITERS: usize = 50;
    let start_hash = Instant::now();
    for _ in 0..HASH_ITERS {
        let digest = compute_sha256(&payload).unwrap();
        assert_eq!(digest.len(), 64);
    }
    let hash_ms = start_hash.elapsed().as_secs_f64() * 1000.0;

    let tmp = tempdir().unwrap();
    let profile_path = tmp.path().join("bench_profile.json");
    let keys = presets_map()["Gaming"].keys.clone();

    const ROUNDTRIPS: usize = 25;
    let start_rt = Instant::now();
    for _ in 0..ROUNDTRIPS {
        export_profile(&profile_path, &keys).unwrap();
        let info = import_profile_with_info(&profile_path).unwrap();
        assert_eq!(info.checksum_verified, Some(true));
        assert_eq!(info.keys.len(), keys.len());
    }
    let rt_ms = start_rt.elapsed().as_secs_f64() * 1000.0;

    println!(
        "[PERF] compute_sha256 (50x64KB): {:.2} ms | profile export+import ({}x): {:.2} ms ({:.2} ms/rt)",
        hash_ms,
        ROUNDTRIPS,
        rt_ms,
        rt_ms / ROUNDTRIPS as f64
    );
}

#[test]
fn test_benchmark_cached_hardware_profile_catalog_and_daemon_cycle() {
    // Warm up OnceLock caches
    let _ = get_hardware_profile();
    assert_eq!(catalog_slice().len(), 71);
    assert!(find_tweak("gaming_nic").is_some());

    const HW_ITERS: usize = 1000;
    let start_hw = Instant::now();
    for _ in 0..HW_ITERS {
        let profile = get_hardware_profile();
        assert!(profile.cpu.logical_cores >= 1);
    }
    let hw_us = start_hw.elapsed().as_micros();

    let mut state = DaemonState::default();
    let config = DaemonConfig {
        poll_interval_ms: 5000,
        known_games: vec!["nonexistent_bench_game_xyz_999.exe".to_string()],
        boost_priority: false,
        trim_working_sets: false,
        lock_timer_resolution: false,
        timer_resolution_ms: 0.5,
    };

    let start_daemon = Instant::now();
    let events = run_daemon_single_cycle(&mut state, &config);
    let daemon_ms = start_daemon.elapsed().as_secs_f64() * 1000.0;
    assert!(!events.is_empty());

    println!(
        "[PERF] get_hardware_profile cached (1000x): {} µs ({:.3} µs/call) | daemon single cycle: {:.2} ms",
        hw_us,
        hw_us as f64 / HW_ITERS as f64,
        daemon_ms
    );
}
