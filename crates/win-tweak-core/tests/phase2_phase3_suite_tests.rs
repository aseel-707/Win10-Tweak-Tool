use serde_json::json;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tempfile::tempdir;
use win_tweak_core::anticheat::{
    audit_anticheat_compliance, lock_timer_resolution, query_timer_resolution,
};
use win_tweak_core::catalog::{get_catalog, TweakDefinition};
use win_tweak_core::crypto::{compute_sha256, verify_sha256};
use win_tweak_core::daemon::{
    get_current_process_memory_mb, restore_daemon_boosted_processes, run_auto_boost_daemon,
    run_daemon_single_cycle, trim_current_process_working_set, DaemonConfig, DaemonEvent,
    DaemonState,
};
use win_tweak_core::error::TweakError;
use win_tweak_core::journal::Journal;
use win_tweak_core::network::query_tcp_global_settings;
use win_tweak_core::plan::get_tweak_plan;
use win_tweak_core::presets::{
    diff_keys, diff_profile, export_profile, get_presets, import_profile, import_profile_with_info,
    validate_keys,
};
use win_tweak_core::registry::{
    reg_get_raw, reg_remove_key_if_empty, reg_remove_value, reg_set_raw,
};

struct ChildGuard(std::process::Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn test_anticheat_compliance_audit_and_timer_resolution() {
    let report = audit_anticheat_compliance();

    assert!(report.compliance_score <= 100);
    assert_eq!(report.supported_anticheats.len(), 4);
    assert!(!report.summary_ar.is_empty());
    assert!(!report.summary_en.is_empty());

    let expected_ids = [
        "secure_boot",
        "testsigning",
        "dse_integrity",
        "kernel_dma",
        "core_isolation_hvci",
    ];
    for id in expected_ids {
        let item = report
            .checks
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("Anti-cheat check '{}' missing from report", id));
        assert!(!item.name.is_empty());
        assert!(!item.current_value.is_empty());
        assert!(!item.requirement.is_empty());
        assert!(!item.details_ar.is_empty());
        assert!(!item.details_en.is_empty());
    }

    let has_non_compliant = report
        .checks
        .iter()
        .any(|c| c.status == win_tweak_core::ComplianceStatus::NonCompliant);
    assert_eq!(report.is_safe_to_play, !has_non_compliant);

    // Timer resolution query and RAII lock verification
    let base_timer = query_timer_resolution();
    assert!(base_timer.min_resolution_ms > 0.0);
    assert!(base_timer.max_resolution_ms >= base_timer.min_resolution_ms);
    assert!(base_timer.current_resolution_ms > 0.0);

    {
        let lock = lock_timer_resolution(0.5).expect("Lock timer resolution should succeed");
        assert!((lock.desired_ms() - 0.5).abs() < 0.01);
        assert!(lock.is_active());
        let active_timer = query_timer_resolution();
        assert!(
            active_timer.current_resolution_ms <= 1.05,
            "Expected active high-res timer <= 1.05ms, got {}ms",
            active_timer.current_resolution_ms
        );
    }

    // Clamp boundary checks
    let lock_low = lock_timer_resolution(0.01).unwrap();
    assert!((lock_low.desired_ms() - 0.5).abs() < 0.001);
    let lock_high = lock_timer_resolution(100.0).unwrap();
    assert!((lock_high.desired_ms() - 15.625).abs() < 0.001);
}

#[test]
fn test_new_gaming_and_tcp_tweaks_catalog_presets_and_plan() {
    let catalog = get_catalog();
    let catalog_map: HashMap<&str, &TweakDefinition> = catalog.iter().map(|t| (t.key, t)).collect();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    let new_keys = ["gamedvr_capture", "gpu_priority", "tcp_latency"];
    for k in new_keys {
        let def = catalog_map
            .get(k)
            .unwrap_or_else(|| panic!("Key '{}' missing from catalog", k));
        assert!(def.reversible, "Key '{}' must be reversible", k);
        assert!(!def.gui_only, "Key '{}' must support CLI", k);
        assert!(!def.name_ar.is_empty());
        assert!(!def.name_en.is_empty());
    }

    let presets = get_presets();
    for preset_name in ["Gaming", "Max"] {
        let p = &presets[preset_name];
        assert!(validate_keys(&p.keys, &catalog_keys, false).is_ok());
        for k in new_keys {
            assert!(
                p.keys.contains(&k.to_string()),
                "Preset '{}' must include '{}'",
                preset_name,
                k
            );
        }
    }

    let new_key_vec = vec![
        "gamedvr_capture".to_string(),
        "gpu_priority".to_string(),
        "tcp_latency".to_string(),
    ];
    let plan = get_tweak_plan(&new_key_vec, &catalog_keys, false);
    assert!(plan.success);
    assert_eq!(plan.items.len(), 3);
    assert!(!plan.items[0].requires_restart);
    assert!(plan.items[1].requires_restart);
    assert!(plan.items[2].requires_restart);

    let diff = diff_keys(&new_key_vec, false).unwrap();
    let has_reg = |tweak: &str, name: &str, expected: serde_json::Value| {
        diff.items
            .iter()
            .any(|i| i.tweak_key == tweak && i.name == name && i.proposed_value == expected)
    };
    assert!(has_reg("gamedvr_capture", "AllowGameDVR", json!(0)));
    assert!(has_reg("gamedvr_capture", "GameDVR_Enabled", json!(0)));
    assert!(has_reg("gpu_priority", "GPU Priority", json!(8)));
    assert!(has_reg(
        "gpu_priority",
        "Scheduling Category",
        json!("High")
    ));
    assert!(has_reg(
        "tcp_latency",
        "NetworkThrottlingIndex",
        json!(0xFFFFFFFFu32)
    ));
    assert!(has_reg("tcp_latency", "SystemResponsiveness", json!(0)));
    // Legacy/obsolete TCP values must no longer be written by tcp_latency.
    for legacy in [
        "EnableDCA",
        "DisableTaskOffload",
        "MaxUserPort",
        "TcpTimedWaitDelay",
        "DefaultTTL",
    ] {
        assert!(
            !diff
                .items
                .iter()
                .any(|i| i.tweak_key == "tcp_latency" && i.name == legacy),
            "tcp_latency must not write legacy value '{}'",
            legacy
        );
    }
    assert!(diff
        .uncovered_operations
        .iter()
        .any(|op| op.starts_with("tcp_latency:")));

    let non_reg_diff = diff_keys(
        &[
            "aggressive".to_string(),
            "network".to_string(),
            "gaming_nic".to_string(),
            "autoBooster".to_string(),
            "autoRamClean".to_string(),
        ],
        true,
    )
    .unwrap();
    for expected in [
        "aggressive:",
        "network:",
        "gaming_nic:",
        "autoBooster:",
        "autoRamClean:",
    ] {
        assert!(
            non_reg_diff
                .uncovered_operations
                .iter()
                .any(|op| op.starts_with(expected)),
            "Expected uncovered operation entry for '{}'",
            expected
        );
    }
}

#[test]
fn test_tcp_global_snapshot_and_cross_snapshot_conflict() {
    let tcp_live = query_tcp_global_settings().unwrap();
    assert!(!tcp_live.autotuninglevel.is_empty());
    assert!(!tcp_live.ecncapability.is_empty());
    assert!(!tcp_live.rss.is_empty());
    assert!(!tcp_live.congestionprovider.is_empty());

    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    // Snapshot 1: tcp_latency captures TCP global state
    let snap1_path = journal
        .start_snapshot(&["tcp_latency".to_string()])
        .unwrap();
    journal.set_current_key(Some("tcp_latency".to_string()));
    journal.save_tcp_global_original_state().unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    let snap1_json = std::fs::read_to_string(&snap1_path).unwrap();
    let snap1: win_tweak_core::models::Snapshot = serde_json::from_str(&snap1_json).unwrap();
    let tcp_entry = snap1.tcp.expect("Snapshot must store Tcp global entry");
    assert_eq!(tcp_entry.owners, vec!["tcp_latency"]);

    std::thread::sleep(std::time::Duration::from_millis(20));

    // Snapshot 2: network also captures TCP global state
    journal.start_snapshot(&["network".to_string()]).unwrap();
    journal.set_current_key(Some("network".to_string()));
    journal.save_tcp_global_original_state().unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Reverting older tcp_latency before newer network must be rejected
    let err = journal.revert(&["tcp_latency".to_string()]).unwrap_err();
    assert!(
        err.to_string()
            .contains("Restore newer dependent options first")
            && err.to_string().contains("TCP Global Settings"),
        "Unexpected error: {}",
        err
    );
}

#[test]
fn test_sha256_profile_export_import_tamper_and_downgrade_protection() {
    let digest = compute_sha256(b"win-tweak-test").unwrap();
    assert_eq!(digest.len(), 64);
    assert!(verify_sha256(b"win-tweak-test", &digest));
    assert!(verify_sha256(
        b"win-tweak-test",
        &format!("sha256:{}", digest.to_uppercase())
    ));
    assert!(!verify_sha256(b"tampered", &digest));

    let tmp = tempdir().unwrap();
    let profile_path = tmp.path().join("signed_profile.json");
    let keys = vec![
        "safe".to_string(),
        "telemetry".to_string(),
        "tcp_latency".to_string(),
    ];

    export_profile(&profile_path, &keys).unwrap();
    let raw_text = std::fs::read_to_string(&profile_path).unwrap();
    let mut json_val: serde_json::Value = serde_json::from_str(&raw_text).unwrap();

    assert_eq!(json_val["version"], json!(2));
    assert!(json_val["checksum"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));

    let info = import_profile_with_info(&profile_path).unwrap();
    assert_eq!(info.keys, keys);
    assert_eq!(info.version, 2);
    assert_eq!(info.checksum_verified, Some(true));

    // Formatting/metadata change without altering keys must remain valid
    json_val["created_at"] = json!("2026-01-01T00:00:00Z");
    let reformatted_path = tmp.path().join("reformatted.json");
    std::fs::write(&reformatted_path, serde_json::to_string(&json_val).unwrap()).unwrap();
    assert_eq!(import_profile(&reformatted_path).unwrap(), keys);

    // 1. Key tampering must fail
    let mut tampered_keys = json_val.clone();
    tampered_keys["keys"] = json!(["safe", "telemetry", "aggressive"]);
    let tampered_keys_path = tmp.path().join("tampered_keys.json");
    std::fs::write(
        &tampered_keys_path,
        serde_json::to_string_pretty(&tampered_keys).unwrap(),
    )
    .unwrap();
    match import_profile(&tampered_keys_path).unwrap_err() {
        TweakError::Profile(msg) => assert!(msg.contains("checksum mismatch")),
        other => panic!("Expected Profile checksum mismatch error, got {:?}", other),
    }

    // 2. Reordering keys must also fail checksum
    let mut reordered_keys = json_val.clone();
    reordered_keys["keys"] = json!(["tcp_latency", "telemetry", "safe"]);
    let reordered_path = tmp.path().join("reordered.json");
    std::fs::write(
        &reordered_path,
        serde_json::to_string_pretty(&reordered_keys).unwrap(),
    )
    .unwrap();
    assert!(import_profile(&reordered_path).is_err());

    // 3. Corrupt checksum value must fail
    let mut bad_cs = json_val.clone();
    bad_cs["checksum"] =
        json!("sha256:0000000000000000000000000000000000000000000000000000000000000000");
    let bad_cs_path = tmp.path().join("bad_cs.json");
    std::fs::write(&bad_cs_path, serde_json::to_string_pretty(&bad_cs).unwrap()).unwrap();
    assert!(import_profile(&bad_cs_path).is_err());

    // 4. Null / non-string checksum must fail
    let mut null_cs = json_val.clone();
    null_cs["checksum"] = json!(null);
    let null_cs_path = tmp.path().join("null_cs.json");
    std::fs::write(
        &null_cs_path,
        serde_json::to_string_pretty(&null_cs).unwrap(),
    )
    .unwrap();
    assert!(import_profile(&null_cs_path).is_err());

    // 5. Downgrade attack: v2 missing checksum field must fail
    let mut stripped = json_val;
    stripped.as_object_mut().unwrap().remove("checksum");
    let stripped_path = tmp.path().join("stripped_v2.json");
    std::fs::write(
        &stripped_path,
        serde_json::to_string_pretty(&stripped).unwrap(),
    )
    .unwrap();
    match import_profile(&stripped_path).unwrap_err() {
        TweakError::Profile(msg) => assert!(msg.contains("missing mandatory SHA-256")),
        other => panic!("Expected missing checksum error, got {:?}", other),
    }
}

#[test]
fn test_profile_diff_preview_dry_run_exact_changes_and_no_side_effects() {
    let tmp = tempdir().unwrap();
    let profile_path = tmp.path().join("diff_gaming.json");

    // 1. Overlapping keys: safe and performance both set MenuShowDelay="0"; the last writer wins
    let overlap_keys = vec!["safe".to_string(), "performance".to_string()];
    export_profile(&profile_path, &overlap_keys).unwrap();

    let report = diff_profile(&profile_path).unwrap();
    assert_eq!(report.checksum_verified, Some(true));
    assert_eq!(report.total_options, 2);
    assert_eq!(
        report.changes_count + report.unchanged_count,
        report.items.len()
    );

    let menu_items: Vec<_> = report
        .items
        .iter()
        .filter(|i| i.name.eq_ignore_ascii_case("MenuShowDelay"))
        .collect();
    assert_eq!(
        menu_items.len(),
        1,
        "Overlapping MenuShowDelay must be deduplicated"
    );
    assert_eq!(menu_items[0].proposed_value, json!("0"));
    assert_eq!(menu_items[0].tweak_key, "performance");

    // 2. Signed/unsigned DWord equivalence in dry-run diff journal
    let test_reg = "HKCU:\\Software\\WinTweakTest_DiffEquivalence";
    reg_set_raw(test_reg, "Throttling", &json!(0xFFFFFFFFu32), "DWord").unwrap();
    let (_, cur_before) = reg_get_raw(test_reg, "Throttling").unwrap().unwrap();
    assert_eq!(cur_before, json!(4294967295u32));

    let dry_journal = Journal::new_dry_run();
    dry_journal.set_current_key(Some("perf_test".to_string()));
    dry_journal
        .set_reg(test_reg, "Throttling", &json!(-1), "DWord")
        .unwrap();
    let diffs = dry_journal.get_recorded_diffs();
    assert_eq!(diffs.len(), 1);
    assert!(
        !diffs[0].will_change,
        "DWord -1 and 0xFFFFFFFF (4294967295) must be treated as equivalent"
    );

    dry_journal
        .set_reg(test_reg, "Throttling", &json!(10), "DWord")
        .unwrap();
    let diffs_after = dry_journal.get_recorded_diffs();
    assert_eq!(diffs_after.len(), 1);
    assert!(diffs_after[0].will_change);

    let _ = reg_remove_value(test_reg, "Throttling");
    let _ = reg_remove_key_if_empty(test_reg);

    // 3. Dry-run diff over ALL presets (including Max with services/cleanup/debloat/tcp) must succeed without mutating or failing
    let presets = get_presets();
    for (name, preset) in &presets {
        let preset_diff = diff_keys(&preset.keys, false)
            .unwrap_or_else(|e| panic!("Diff preview failed for preset '{}': {}", name, e));
        assert_eq!(preset_diff.total_options, preset.keys.len());
        assert_eq!(
            preset_diff.changes_count + preset_diff.unchanged_count,
            preset_diff.items.len()
        );
    }
}

#[test]
fn test_auto_boost_daemon_detection_boost_and_restore_on_exit() {
    let tmp = tempdir().unwrap();
    let unique_name = format!("wtt_mock_game_{}.exe", std::process::id());
    let fake_exe = tmp.path().join(&unique_name);

    // Copy standard harmless PING.EXE to unique temp exe name
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let ping_src = std::path::PathBuf::from(sys_root)
        .join("System32")
        .join("PING.EXE");
    std::fs::copy(&ping_src, &fake_exe).expect("Copy PING.EXE to temp fake game exe");

    let child = Command::new(&fake_exe)
        .args(["-n", "20", "127.0.0.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("Spawn fake game process");

    let child_pid = child.id();
    let mut guard = ChildGuard(child);

    // Wait briefly so OS registers image path
    std::thread::sleep(std::time::Duration::from_millis(120));

    let config = DaemonConfig {
        poll_interval_ms: 500,
        known_games: vec![unique_name.clone()],
        boost_priority: true,
        trim_working_sets: false, // Keep host processes untouched in unit test
        lock_timer_resolution: true,
        timer_resolution_ms: 0.5,
    };

    let mut state = DaemonState::default();
    let events1 = run_daemon_single_cycle(&mut state, &config);

    assert!(
        events1.iter().any(|e| matches!(
            e,
            DaemonEvent::GameDetectedAndBoosted { pid, name, .. }
            if *pid == child_pid && name.eq_ignore_ascii_case(&unique_name)
        )),
        "Daemon must detect spawned fake game PID {}, events: {:?}",
        child_pid,
        events1
    );
    assert!(
        events1
            .iter()
            .any(|e| matches!(e, DaemonEvent::TimerResolutionLocked { .. })),
        "Daemon must lock multimedia timer resolution when game is running"
    );
    assert!(state.active_boosted.contains_key(&child_pid));
    assert!(state.timer_lock.is_some());

    // Kill simulated game and verify GameExited + TimerResolutionRestored on next cycle
    let _ = guard.0.kill();
    let _ = guard.0.wait();

    let events2 = run_daemon_single_cycle(&mut state, &config);
    assert!(
        events2
            .iter()
            .any(|e| matches!(e, DaemonEvent::GameExited { pid, .. } if *pid == child_pid)),
        "Daemon must emit GameExited after game terminates, events: {:?}",
        events2
    );
    assert!(
        events2
            .iter()
            .any(|e| matches!(e, DaemonEvent::TimerResolutionRestored)),
        "Daemon must restore timer resolution on game exit, events: {:?}",
        events2
    );
    assert!(state.active_boosted.is_empty());
    assert!(state.timer_lock.is_none());

    // Verify shutdown restoration helper & stop flag loop
    trim_current_process_working_set();
    let (ws_mb, priv_mb) = get_current_process_memory_mb();
    assert!(ws_mb > 0.0 && priv_mb > 0.0);

    let stop_flag = Arc::new(AtomicBool::new(false));
    let stopper = stop_flag.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        stopper.store(true, Ordering::Relaxed);
    });

    let mut collected = Vec::new();
    run_auto_boost_daemon(config, stop_flag, |ev| collected.push(ev));
    assert!(collected
        .iter()
        .any(|e| matches!(e, DaemonEvent::CycleCompleted { .. })));

    // Explicitly invoke restore_daemon_boosted_processes on empty state
    let empty_restore = restore_daemon_boosted_processes(&mut state);
    assert!(empty_restore.is_empty());
}

#[test]
fn test_kernel_ci_dma_parsers_and_timer_lock_edge_cases() {
    use win_tweak_core::anticheat::{
        parse_system_start_options, query_kernel_code_integrity_options,
        query_kernel_dma_guard_enabled,
    };

    // 1. Live kernel Code Integrity & DMA Guard queries must succeed without admin
    let ci_opts = query_kernel_code_integrity_options()
        .expect("NtQuerySystemInformation(103) must succeed on Windows");
    assert_ne!(
        ci_opts & 0x1,
        0,
        "CODEINTEGRITY_OPTION_ENABLED expected on live host"
    );
    assert!(query_kernel_dma_guard_enabled().is_some());

    // 2. SystemStartOptions parser edge cases (slash/dash prefixes, DSE, testsigning)
    assert_eq!(
        parse_system_start_options("NOEXECUTE=OPTIN USEPLATFORMTICK"),
        (false, false)
    );
    assert_eq!(parse_system_start_options("TESTSIGNING"), (true, false));
    assert_eq!(parse_system_start_options("/TESTSIGNING"), (true, false));
    assert_eq!(parse_system_start_options("-testsigning=on"), (true, false));
    assert_eq!(
        parse_system_start_options("/NOINTEGRITYCHECKS"),
        (false, true)
    );
    assert_eq!(
        parse_system_start_options("DISABLE_INTEGRITY_CHECKS=1 /TESTSIGNING"),
        (true, true)
    );

    // 3. TimerResolutionLock NaN & overlapping lock safety
    let nan_lock = lock_timer_resolution(f64::NAN).unwrap();
    assert!((nan_lock.desired_ms() - 0.5).abs() < 0.001);
    assert!(nan_lock.is_active());
    drop(nan_lock);

    let outer = lock_timer_resolution(0.5).unwrap();
    {
        let inner = lock_timer_resolution(1.0).unwrap();
        assert!(inner.is_active());
        assert!(query_timer_resolution().current_resolution_ms <= 1.05);
    }
    // Outer 0.5ms lock must remain active after inner lock drops
    assert!(
        query_timer_resolution().current_resolution_ms <= 1.05,
        "Outer TimerResolutionLock must not be clobbered when inner lock drops"
    );
    drop(outer);
}

#[test]
fn test_netsh_parsers_localization_and_checked_restore() {
    use win_tweak_core::network::{
        parse_netsh_tcp_global_output, parse_netsh_tcp_supplemental_output,
        restore_tcp_global_settings,
    };

    let sample_en = "\
Receive-Side Scaling State          : enabled \r\n\
Receive Window Auto-Tuning Level    : normal \r\n\
ECN Capability                      : disabled \r\n";
    let (at, ecn, rss) = parse_netsh_tcp_global_output(sample_en);
    assert_eq!(at.as_deref(), Some("normal"));
    assert_eq!(ecn.as_deref(), Some("disabled"));
    assert_eq!(rss.as_deref(), Some("enabled"));

    let supp_en = "Congestion Control Provider         : cubic \r\n";
    assert_eq!(
        parse_netsh_tcp_supplemental_output(supp_en).as_deref(),
        Some("cubic")
    );

    // Localized / unrecognized output must yield None rather than storing invalid tokens
    let localized = "حالة التحجيم الجانبي : ممكن\nReceive Window Auto-Tuning Level : غير معروف";
    assert_eq!(parse_netsh_tcp_global_output(localized), (None, None, None));

    // Empty snapshot entry restores as clean no-op
    let empty_entry = win_tweak_core::models::TcpGlobalSnapshotEntry {
        autotuninglevel: String::new(),
        ecncapability: String::new(),
        rss: String::new(),
        congestionprovider: String::new(),
        owners: vec![],
    };
    assert!(restore_tcp_global_settings(&empty_entry).is_ok());

    // Non-elevated restore of real netsh parameter and RSS enablement must propagate failure, not silently return Ok
    if !win_tweak_core::is_elevated() {
        let non_empty = win_tweak_core::models::TcpGlobalSnapshotEntry {
            autotuninglevel: "normal".to_string(),
            ecncapability: "disabled".to_string(),
            rss: "enabled".to_string(),
            congestionprovider: "cubic".to_string(),
            owners: vec!["tcp_latency".to_string()],
        };
        assert!(restore_tcp_global_settings(&non_empty).is_err());
        assert!(win_tweak_core::network::enable_rss_checked().is_err());
    }

    // Dry-run gaming_nic tuning must record per-adapter TcpAckFrequency & TCPNoDelay without
    // running netsh, and must never target the global Tcpip\Parameters key (ignored by Windows).
    let dry = Journal::new_dry_run();
    dry.set_current_key(Some("gaming_nic".to_string()));
    win_tweak_core::network::apply_gaming_nic_tuning(&dry).unwrap();
    let diffs = dry.get_recorded_diffs();
    let interfaces_prefix =
        r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{";
    for d in &diffs {
        if d.name == "TcpAckFrequency" || d.name == "TCPNoDelay" {
            assert!(
                d.path.starts_with(interfaces_prefix) && d.path.ends_with('}'),
                "gaming_nic must write {} per adapter, got path {}",
                d.name,
                d.path
            );
            assert_eq!(d.proposed_value, json!(1));
            assert!(win_tweak_core::allowlist::is_allowed_registry_target(
                &d.path, &d.name
            ));
        }
    }
    if !win_tweak_core::network::get_active_network_interfaces().is_empty() {
        assert!(diffs.iter().any(|d| d.name == "TcpAckFrequency"));
        assert!(diffs.iter().any(|d| d.name == "TCPNoDelay"));
    }
    assert!(!win_tweak_core::allowlist::is_allowed_registry_target(
        r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{not-a-guid}",
        "TcpAckFrequency"
    ));
    assert!(!win_tweak_core::allowlist::is_allowed_registry_target(
        r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{11111111-2222-3333-4444-555555555555}",
        "NameServer"
    ));
}

#[test]
fn test_profile_bom_version_bypass_and_dry_run_kind_diff() {
    let tmp = tempdir().unwrap();

    // 1. Export empty profile must fail cleanly
    let empty_p = tmp.path().join("empty.json");
    assert!(export_profile(&empty_p, &[]).is_err());

    // 2. UTF-8 BOM profile with uppercase SHA256: prefix must verify and load cleanly
    let keys = vec!["safe".to_string(), "tcp_latency".to_string()];
    let p_path = tmp.path().join("bom_signed.json");
    export_profile(&p_path, &keys).unwrap();
    let raw = std::fs::read_to_string(&p_path).unwrap();
    let mut json_val: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let upper_cs = json_val["checksum"].as_str().unwrap().to_uppercase();
    json_val["checksum"] = json!(upper_cs);
    let bom_payload = format!(
        "\u{FEFF}{}",
        serde_json::to_string_pretty(&json_val).unwrap()
    );
    std::fs::write(&p_path, bom_payload.as_bytes()).unwrap();
    let info = import_profile_with_info(&p_path).unwrap();
    assert_eq!(info.keys, keys);
    assert_eq!(info.checksum_verified, Some(true));

    // 3. Version downgrade bypass via string "2", u32 overflow 4294967297, and 0 must all be rejected
    for bad_ver in [json!("2"), json!(4294967297u64), json!(0)] {
        let bad_obj = json!({
            "version": bad_ver,
            "keys": ["safe"]
        });
        let bad_path = tmp.path().join("bad_ver.json");
        std::fs::write(&bad_path, serde_json::to_string(&bad_obj).unwrap()).unwrap();
        assert!(
            import_profile(&bad_path).is_err(),
            "Malformed/downgrade version {:?} must be rejected",
            bad_obj["version"]
        );
    }

    // 4. Dry-run kind mismatch & canonical path deduplication
    let test_reg = "HKCU:\\Software\\WinTweakTest_KindDiff";
    let test_reg_slash = "hkcu:/software/WinTweakTest_KindDiff";
    reg_set_raw(test_reg, "Mode", &json!("1"), "String").unwrap();

    let dry = Journal::new_dry_run();
    dry.set_current_key(Some("k1".to_string()));
    // Same numeric value "1" vs 1, but String -> DWord type change MUST report will_change = true
    dry.set_reg(test_reg, "Mode", &json!(1), "DWord").unwrap();
    let diffs1 = dry.get_recorded_diffs();
    assert_eq!(diffs1.len(), 1);
    assert!(
        diffs1[0].will_change,
        "Kind mismatch String->DWord must report will_change = true"
    );

    // Overlapping remove then set with slash variation must deduplicate & update kind
    dry.set_current_key(Some("k2".to_string()));
    dry.remove_reg_value(test_reg_slash, "Mode").unwrap();
    dry.set_reg(test_reg_slash, "Mode", &json!("1"), "String")
        .unwrap();
    let diffs2 = dry.get_recorded_diffs();
    assert_eq!(diffs2.len(), 1);
    assert_eq!(diffs2[0].kind, "String");
    assert!(!diffs2[0].will_change);

    let _ = reg_remove_value(test_reg, "Mode");
    let _ = reg_remove_key_if_empty(test_reg);
}

#[test]
fn test_daemon_live_os_priority_boost_and_restore_on_running_child() {
    use std::os::windows::process::CommandExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> isize;
        fn GetPriorityClass(process_handle: isize) -> u32;
        fn CloseHandle(object: isize) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const NORMAL_PRIORITY_CLASS: u32 = 0x0020;
    const HIGH_PRIORITY_CLASS: u32 = 0x0080;
    const REALTIME_PRIORITY_CLASS: u32 = 0x0100;

    let read_os_priority = |pid: u32| -> u32 {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            assert!(h != 0 && h != -1, "OpenProcess failed for PID {}", pid);
            let prio = GetPriorityClass(h);
            CloseHandle(h);
            prio
        }
    };

    let tmp = tempdir().unwrap();
    let unique_name = format!("wtt_live_prio_{}.exe", std::process::id());
    let fake_exe = tmp.path().join(&unique_name);
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    std::fs::copy(
        std::path::PathBuf::from(sys_root)
            .join("System32")
            .join("PING.EXE"),
        &fake_exe,
    )
    .unwrap();

    let child = Command::new(&fake_exe)
        .args(["-n", "25", "127.0.0.1"])
        .creation_flags(NORMAL_PRIORITY_CLASS)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let child_pid = child.id();
    let _guard = ChildGuard(child);
    std::thread::sleep(std::time::Duration::from_millis(120));

    let initial_priority = read_os_priority(child_pid);
    assert!(
        initial_priority != 0
            && initial_priority != HIGH_PRIORITY_CLASS
            && initial_priority != REALTIME_PRIORITY_CLASS,
        "Expected child to start at a boostable priority class, got {initial_priority}"
    );

    let config = DaemonConfig {
        poll_interval_ms: 500,
        known_games: vec![unique_name],
        boost_priority: true,
        trim_working_sets: false,
        lock_timer_resolution: true,
        timer_resolution_ms: 0.5,
    };

    let mut state = DaemonState::default();
    let _ = run_daemon_single_cycle(&mut state, &config);
    assert_eq!(
        read_os_priority(child_pid),
        HIGH_PRIORITY_CLASS,
        "Daemon must actually raise OS process priority to HIGH_PRIORITY_CLASS"
    );

    // Restore while child is STILL running and confirm OS priority returns to its initial class
    let restored = restore_daemon_boosted_processes(&mut state);
    assert!(restored.iter().any(|e| matches!(
        e,
        DaemonEvent::PriorityRestored { pid, restored_priority, .. }
        if *pid == child_pid && *restored_priority == initial_priority
    )));
    assert!(restored
        .iter()
        .any(|e| matches!(e, DaemonEvent::TimerResolutionRestored)));
    assert_eq!(
        read_os_priority(child_pid),
        initial_priority,
        "Daemon shutdown must restore live OS process priority back to initial priority class ({initial_priority})"
    );

    // Critical process list must protect audio & anti-cheat services explicitly
    assert!(win_tweak_core::daemon::CRITICAL_SYSTEM_PROCESSES.contains(&"audiodg.exe"));
    assert!(win_tweak_core::daemon::CRITICAL_SYSTEM_PROCESSES.contains(&"vgc.exe"));
}

#[test]
fn test_harden_dma_dry_run_diff_is_compliant_in_anticheat_audit() {
    use win_tweak_core::anticheat::evaluate_kernel_dma_compliance;
    use win_tweak_core::ComplianceStatus;

    let diff = diff_keys(&["harden_dma".to_string()], false)
        .expect("Dry-run diff for harden_dma should succeed");
    let dma_item = diff
        .items
        .iter()
        .find(|i| {
            i.tweak_key == "harden_dma"
                && i.path.eq_ignore_ascii_case(
                    r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\Kernel DMA Protection",
                )
                && i.name == "DeviceEnumerationPolicy"
        })
        .expect("harden_dma must target DeviceEnumerationPolicy");

    let policy_value = dma_item.proposed_value.as_u64();
    assert_eq!(policy_value, Some(1));

    let (check, penalty) = evaluate_kernel_dma_compliance(false, policy_value);
    assert_eq!(check.id, "kernel_dma");
    assert_eq!(check.status, ComplianceStatus::Compliant);
    assert_eq!(penalty, 0);
    assert!(check.current_value.contains("DeviceEnumerationPolicy=1"));
    assert!(check.current_value_ar.contains("DeviceEnumerationPolicy=1"));
}
