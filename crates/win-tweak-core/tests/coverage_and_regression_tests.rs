use indexmap::IndexMap;
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use tempfile::tempdir;
use win_tweak_core::catalog::{catalog_slice, find_tweak, get_catalog};
use win_tweak_core::cleaner::{safe_delete_dir_via_handle, safe_delete_file_via_handle};
use win_tweak_core::error::TweakError;
use win_tweak_core::hardware::{
    get_hardware_diagnostics, recommend_preset, CpuArchitectureInfo, CpuVendor, HardwareProfile,
    SystemCapabilities,
};
use win_tweak_core::journal::Journal;
use win_tweak_core::maintenance::{
    export_html_benchmark_report, export_system_report, install_selected_winget_apps,
    repair_spooler_with_controller, SpoolerServiceController,
};
use win_tweak_core::models::{
    AppxSnapshotEntry, BcdSnapshotEntry, DnsSnapshotEntry, DohSnapshotEntry, FileMoveSnapshotEntry,
    PowerSettingEntry, PowerSnapshot, RegistrySnapshotEntry, ServiceSnapshotEntry, Snapshot,
};
use win_tweak_core::network::apply_dns_provider;
use win_tweak_core::operations::{
    invoke_tweak_batch, invoke_tweak_batch_with_applier, BatchItemStatus,
};
use win_tweak_core::plan::{get_catalog_readiness, get_tweak_plan};
use win_tweak_core::power::restore_power_setting;
use win_tweak_core::registry::{reg_remove_key_if_empty, reg_remove_value, reg_set_raw};

static ENV_MUTEX: Mutex<()> = Mutex::new(());

struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &Path) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        if let Some(ref prev) = self.previous {
            std::env::set_var(self.key, prev);
        } else {
            std::env::remove_var(self.key);
        }
    }
}

struct TestRegKeyGuard {
    path: String,
    values: Vec<String>,
}

impl TestRegKeyGuard {
    fn new(suffix: &str) -> Self {
        let pid = std::process::id();
        Self {
            path: format!("HKCU:\\Software\\WinTweakTest_Cov_{}_{}", pid, suffix),
            values: Vec::new(),
        }
    }

    fn track(&mut self, name: &str) {
        self.values.push(name.to_string());
    }
}

impl Drop for TestRegKeyGuard {
    fn drop(&mut self) {
        for v in &self.values {
            let _ = reg_remove_value(&self.path, v);
        }
        let _ = reg_remove_key_if_empty(&self.path);
    }
}

// =========================================================================
// 1. Catalog Integrity & Plan Parity Tests
// =========================================================================

#[test]
fn test_catalog_integrity_and_plan_parity() {
    let slice = catalog_slice();
    let vec_cat = get_catalog();
    assert_eq!(slice.len(), 71, "Catalog must contain 71 tweaks");
    assert_eq!(vec_cat.len(), slice.len());

    let mut seen = HashSet::new();
    let mut catalog_keys = Vec::with_capacity(slice.len());
    for def in slice {
        assert!(!def.key.is_empty(), "Tweak key must not be empty");
        assert!(
            seen.insert(def.key),
            "Duplicate tweak key in catalog: {}",
            def.key
        );
        assert!(
            !def.name_ar.trim().is_empty(),
            "Tweak '{}' missing Arabic name",
            def.key
        );
        assert!(
            !def.name_en.trim().is_empty(),
            "Tweak '{}' missing English name",
            def.key
        );

        let found = find_tweak(def.key).expect("find_tweak must locate every catalog key");
        assert_eq!(found.key, def.key);
        assert_eq!(found.reversible, def.reversible);
        assert_eq!(found.gui_only, def.gui_only);

        catalog_keys.push(def.key);
    }
    assert!(find_tweak("nonexistent_tweak_xyz_999").is_none());

    // Verify exact parity between catalog metadata and plan.rs readiness metadata
    let readiness = get_catalog_readiness(&catalog_keys);
    assert!(readiness.success);
    assert_eq!(readiness.items.len(), slice.len());

    for (def, item) in slice.iter().zip(readiness.items.iter()) {
        assert_eq!(item.key, def.key);
        assert_eq!(
            item.reversible, def.reversible,
            "Reversibility mismatch between catalog.rs and plan.rs for '{}'",
            def.key
        );

        // Verify gui_only parity against CLI-mode plan evaluation
        let cli_plan = get_tweak_plan(&[def.key.to_string()], &catalog_keys, false);
        if def.gui_only {
            assert!(
                !cli_plan.success,
                "GUI-only tweak '{}' must be rejected by CLI-mode get_tweak_plan",
                def.key
            );
            assert!(
                cli_plan.items[0]
                    .reasons
                    .iter()
                    .any(|r| r.contains("GUI session")),
                "GUI-only tweak '{}' should explain GUI requirement",
                def.key
            );
        } else if def.key != "msimode" && def.key != "large_system_cache" {
            assert!(
                cli_plan.success,
                "CLI-compatible tweak '{}' must succeed in get_tweak_plan: {:?}",
                def.key, cli_plan.errors
            );
        }
    }
}

#[test]
fn test_catalog_all_non_gui_tweaks_dry_run_cleanly() {
    let dry_journal = Journal::new_dry_run();
    for def in catalog_slice() {
        if def.gui_only {
            continue;
        }
        dry_journal.clear_recorded_diffs();
        dry_journal.set_current_key(Some(def.key.to_string()));
        let res = (def.apply)(&dry_journal);
        assert!(
            res.is_ok(),
            "Tweak '{}' failed under Journal::new_dry_run(): {:?}",
            def.key,
            res
        );
    }
    dry_journal.set_current_key(None);
}

// =========================================================================
// 2. Operations (invoke_tweak_batch) Tests
// =========================================================================

#[test]
fn test_invoke_tweak_batch_empty_unknown_unsupported_and_dry_run() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let live_journal = Journal::new(Some(snap_dir.clone())).unwrap();

    // 1. Empty keys rejected before snapshot creation
    let empty_err = invoke_tweak_batch(&[], false, &live_journal).unwrap_err();
    assert!(matches!(empty_err, TweakError::Catalog(_)));
    assert!(!live_journal.is_active());

    // 2. Unknown key rejected before snapshot creation
    let unknown_err =
        invoke_tweak_batch(&["no_such_tweak_12345".to_string()], false, &live_journal).unwrap_err();
    assert!(matches!(unknown_err, TweakError::Catalog(_)));
    assert!(!live_journal.is_active());

    // 3. Unsupported tweak (msimode) rejected before snapshot creation
    let msi_err = invoke_tweak_batch(&["msimode".to_string()], false, &live_journal).unwrap_err();
    assert!(matches!(msi_err, TweakError::Catalog(_)));
    assert!(!live_journal.is_active());

    // Verify no snapshot JSON files were created on disk for rejected batches
    let snap_files: Vec<_> = fs::read_dir(&snap_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("snapshot_"))
        .collect();
    assert!(
        snap_files.is_empty(),
        "Rejected batches must not create snapshot files on disk"
    );

    // 4. Dry-run batch succeeds with accurate per-item results
    let dry_journal = Journal::new_dry_run();
    let batch = invoke_tweak_batch(
        &["safe".to_string(), "telemetry".to_string()],
        false,
        &dry_journal,
    )
    .expect("Dry-run batch for safe + telemetry must succeed");
    assert!(batch.success);
    assert_eq!(batch.icon, "Information");
    assert_eq!(batch.results.len(), 2);
    assert_eq!(batch.results[0].key, "safe");
    assert_eq!(batch.results[0].status, BatchItemStatus::Applied);
    assert!(batch.results[0].success);
    assert!(batch.results[0].reversible);
    assert_eq!(batch.results[1].key, "telemetry");
    assert_eq!(batch.results[1].status, BatchItemStatus::Applied);
    assert!(batch.results[1].success);
    assert!(batch.results[1].reversible);
    assert!(!dry_journal.get_recorded_diffs().is_empty());
}

#[test]
fn test_rollback_omits_an_applied_option_without_a_baseline() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let saved = tmp.path().join("fixture.lnk");
    let moved = tmp.path().join("fixture.lnk.disabled");
    let batch = invoke_tweak_batch_with_applier(
        &["gamemode".to_string(), "telemetry".to_string()],
        true,
        &journal,
        |def, journal| {
            assert!(def.reversible);
            if def.key == "gamemode" {
                journal.record_file_move(saved.to_str().unwrap(), moved.to_str().unwrap())?;
            }
            Ok(())
        },
    )
    .unwrap();

    assert_eq!(batch.applied_count(), 2);
    assert_eq!(batch.rollback_applied_keys(), vec!["gamemode".to_string()]);
    let snapshot = Journal::read_json_snapshot(batch.snapshot_path.as_ref().unwrap()).unwrap();
    assert_eq!(snapshot.options, vec!["gamemode".to_string()]);
}

#[test]
fn test_invoke_tweak_batch_mid_batch_failure_records_skipped_and_scoped_rollback() {
    let tmp = tempdir().unwrap();
    let startup_dir = tmp.path().join("startup");
    fs::create_dir_all(&startup_dir).unwrap();
    let src = startup_dir.join("safe_demo.lnk");
    let dst = startup_dir.join("safe_demo.lnk.disabled");
    fs::write(&src, b"demo").unwrap();

    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    let keys = vec![
        "safe".to_string(),
        "cleanup".to_string(), // reversible == false
        "telemetry".to_string(),
        "copilot".to_string(),
    ];

    let batch = invoke_tweak_batch_with_applier(&keys, true, &journal, |def, j| {
        if def.key == "safe" {
            j.record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())?;
            fs::rename(&src, &dst).unwrap();
            Ok(())
        } else if def.key == "telemetry" {
            Err(TweakError::Registry(
                "Access denied writing HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection"
                    .to_string(),
            ))
        } else {
            Ok(())
        }
    })
    .expect("Mid-batch failure should return BatchResult instead of Err");

    assert!(!batch.success);
    assert_eq!(batch.icon, "Error");
    assert_eq!(batch.results.len(), 4);
    assert_eq!(batch.applied_count(), 2);
    assert_eq!(batch.failed_count(), 1);
    assert_eq!(batch.skipped_count(), 1);

    // Item 0: safe (Applied, reversible)
    assert_eq!(batch.results[0].key, "safe");
    assert_eq!(batch.results[0].status, BatchItemStatus::Applied);
    assert!(batch.results[0].success);
    assert!(batch.results[0].reversible);

    // Item 1: cleanup (Applied, non-reversible)
    assert_eq!(batch.results[1].key, "cleanup");
    assert_eq!(batch.results[1].status, BatchItemStatus::Applied);
    assert!(batch.results[1].success);
    assert!(!batch.results[1].reversible);

    // Item 2: telemetry (Failed with exact error cause)
    assert_eq!(batch.results[2].key, "telemetry");
    assert_eq!(batch.results[2].status, BatchItemStatus::Failed);
    assert!(!batch.results[2].success);
    assert!(batch.results[2]
        .message
        .contains("Access denied writing HKLM\\SOFTWARE\\Policies"));

    // Item 3: copilot (Skipped)
    assert_eq!(batch.results[3].key, "copilot");
    assert_eq!(batch.results[3].status, BatchItemStatus::Skipped);
    assert!(!batch.results[3].success);
    assert_eq!(batch.results[3].message, "Skipped after earlier failure");

    // Batch message summarizes counts before listing failure reason
    assert!(
        batch
            .message
            .starts_with("Applied 2, Failed 1, Skipped 1.\n"),
        "Unexpected batch failure message: {}",
        batch.message
    );
    assert!(batch.message.contains("telemetry:"));

    // Scoped retry targets failed + skipped keys in order
    assert_eq!(
        batch.remaining_keys(),
        vec!["telemetry".to_string(), "copilot".to_string()]
    );

    // Scoped rollback targets only applied keys with reversible == true
    let rollback_keys = batch.rollback_applied_keys();
    assert_eq!(rollback_keys, vec!["safe".to_string()]);

    // Snapshot file exists with CompletedWithErrors status and filtered Options
    let snap_path = batch
        .snapshot_path
        .as_ref()
        .expect("Batch must record snapshot path");
    assert!(snap_path.exists());
    let snap_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(snap_path).unwrap()).unwrap();
    assert_eq!(snap_json["Status"], "CompletedWithErrors");
    assert_eq!(snap_json["Options"], json!(["safe"]));
    assert!(snap_json["Notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n.as_str().is_some_and(|s| s.contains("cleanup"))));

    // Scoped Journal::revert(&rollback_keys) restores the 1 applied reversible key ("safe")
    let reverted = journal
        .revert_with_startup_dir(&rollback_keys, &startup_dir)
        .expect("Scoped rollback of applied reversible keys must succeed");
    assert_eq!(reverted, 1);
    assert!(src.exists());

    let snap_after: win_tweak_core::models::Snapshot =
        serde_json::from_str(&fs::read_to_string(snap_path).unwrap()).unwrap();
    assert_eq!(snap_after.restored_keys, vec!["safe".to_string()]);
    assert_eq!(snap_after.status, "Restored");
}

// =========================================================================
// 3. Journal Edge Cases (values_equivalent, inactive guard, collision, missing service)
// =========================================================================

#[test]
fn test_journal_dry_run_values_equivalent_edge_matrix() {
    let mut guard = TestRegKeyGuard::new("equiv");
    for name in ["DwVal", "QwVal", "StrVal", "ExpVal", "BinVal", "MultiVal"] {
        guard.track(name);
    }

    reg_set_raw(&guard.path, "DwVal", &json!(26u32), "DWord").unwrap();
    reg_set_raw(&guard.path, "QwVal", &json!(u64::MAX), "QWord").unwrap();
    reg_set_raw(&guard.path, "StrVal", &json!("42"), "String").unwrap();
    reg_set_raw(&guard.path, "ExpVal", &json!("true"), "ExpandString").unwrap();
    reg_set_raw(&guard.path, "BinVal", &json!([1u8, 2, 3]), "Binary").unwrap();
    reg_set_raw(&guard.path, "MultiVal", &json!(["a", "b"]), "MultiString").unwrap();

    let dry = Journal::new_dry_run();
    dry.set_current_key(Some("equiv_test".to_string()));

    // DWord hex string "0x1A" == 26
    dry.set_reg(&guard.path, "DwVal", &json!("0x1A"), "DWord")
        .unwrap();
    // QWord signed -1i64 == u64::MAX
    dry.set_reg(&guard.path, "QwVal", &json!(-1i64), "QWord")
        .unwrap();
    // String numeric coercion 42 == "42"
    dry.set_reg(&guard.path, "StrVal", &json!(42), "String")
        .unwrap();
    // ExpandString bool coercion true == "true"
    dry.set_reg(&guard.path, "ExpVal", &json!(true), "ExpandString")
        .unwrap();
    // Binary exact match
    dry.set_reg(&guard.path, "BinVal", &json!([1, 2, 3]), "Binary")
        .unwrap();
    // MultiString mismatch
    dry.set_reg(&guard.path, "MultiVal", &json!(["a", "c"]), "MultiString")
        .unwrap();

    let diffs = dry.get_recorded_diffs();
    let will_change = |name: &str| -> bool {
        diffs
            .iter()
            .find(|d| d.name == name)
            .unwrap_or_else(|| panic!("Missing diff for {}", name))
            .will_change
    };

    assert!(!will_change("DwVal"), "DWord 0x1A should equal 26");
    assert!(!will_change("QwVal"), "QWord -1 should equal u64::MAX");
    assert!(!will_change("StrVal"), "String 42 should equal \"42\"");
    assert!(
        !will_change("ExpVal"),
        "ExpandString true should equal \"true\""
    );
    assert!(!will_change("BinVal"), "Identical Binary should not change");
    assert!(
        will_change("MultiVal"),
        "Different MultiString must report will_change = true"
    );

    // Kind mismatch ExpandString -> String with identical text must report will_change = true
    dry.set_reg(&guard.path, "ExpVal", &json!("true"), "String")
        .unwrap();
    let diffs2 = dry.get_recorded_diffs();
    let exp_diff = diffs2.iter().find(|d| d.name == "ExpVal").unwrap();
    assert!(
        exp_diff.will_change,
        "Kind change ExpandString -> String must report will_change = true"
    );
}

#[test]
fn test_journal_mutations_without_active_snapshot_rejected() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    assert!(!journal.is_active());

    let reg_err = journal
        .save_registry_original_state("HKCU:\\Software\\WinTweakTest_NoTx", "Val")
        .unwrap_err();
    assert!(matches!(reg_err, TweakError::Journal(_)));

    let move_err = journal
        .record_file_move("C:\\Startup\\a.lnk", "C:\\Startup\\a.lnk.disabled")
        .unwrap_err();
    assert!(matches!(move_err, TweakError::Journal(_)));

    let svc_err = journal
        .save_service_original_state("DiagTrack")
        .unwrap_err();
    assert!(matches!(svc_err, TweakError::Journal(_)));

    let tcp_err = journal.save_tcp_global_original_state().unwrap_err();
    assert!(matches!(tcp_err, TweakError::Journal(_)));
}

#[test]
fn test_journal_file_move_rollback_collision_keeps_partially_restored() {
    let _env_lock = ENV_MUTEX.lock().unwrap();
    let tmp = tempdir().unwrap();
    let fake_appdata = tmp.path().join("AppData");
    let startup_dir = fake_appdata.join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
    fs::create_dir_all(&startup_dir).unwrap();
    let _guard = EnvGuard::set("APPDATA", &fake_appdata);

    let src_file = startup_dir.join("collide.lnk");
    let dst_file = startup_dir.join("collide.lnk.disabled");
    // Both source and destination exist -> rollback of dst -> src must fail with collision error
    fs::write(&src_file, b"new_active_file").unwrap();
    fs::write(&dst_file, b"archived_disabled_file").unwrap();

    let journal_dir = tmp.path().join("journal");
    let journal = Journal::new(Some(journal_dir.clone())).unwrap();

    let mut file_moves = IndexMap::new();
    file_moves.insert(
        src_file.to_string_lossy().to_string(),
        FileMoveSnapshotEntry {
            source: src_file.to_string_lossy().to_string(),
            destination: dst_file.to_string_lossy().to_string(),
            owners: vec!["startup_item:collide.lnk".to_string()],
        },
    );

    let snap = Snapshot {
        version: 3,
        created_at: "2026-11-20T00:00:00Z".to_string(),
        status: "Completed".to_string(),
        options: vec![
            "startup_item:collide.lnk".to_string(),
            "clean_opt".to_string(),
        ],
        file_moves,
        ..Snapshot::default()
    };

    let snap_path = journal_dir.join("snapshot_20261120_120000_000_collision.json");
    fs::write(&snap_path, serde_json::to_string_pretty(&snap).unwrap()).unwrap();

    let err = journal
        .restore_snapshot_with_startup_dir(&snap_path, &[], &startup_dir)
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("already occupied") || msg.contains("Cannot restore startup file"),
        "Expected collision error, got: {}",
        msg
    );

    // Neither file should be clobbered
    assert_eq!(fs::read(&src_file).unwrap(), b"new_active_file");
    assert_eq!(fs::read(&dst_file).unwrap(), b"archived_disabled_file");

    // Snapshot status must be PartiallyRestored: clean_opt restored, failed startup_item retained
    let updated = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(updated.status, "PartiallyRestored");
    assert!(updated.restored_keys.contains(&"clean_opt".to_string()));
    assert!(!updated
        .restored_keys
        .contains(&"startup_item:collide.lnk".to_string()));
}

#[test]
fn test_journal_save_service_original_state_nonexistent_service() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let fake_svc = "WinTweakNonExistentService_Cov_99999";

    let snap_path = journal.start_snapshot(&["svc_test".to_string()]).unwrap();
    journal.set_current_key(Some("svc_test".to_string()));
    let err = journal.save_service_original_state(fake_svc).unwrap_err();
    assert!(
        matches!(err, TweakError::Safety(_)),
        "Non-allowlisted service must be rejected with TweakError::Safety, got: {err:?}"
    );
    journal.complete_snapshot("Completed", &[]).unwrap();

    let snap = Journal::read_json_snapshot(&snap_path).unwrap();
    assert!(
        snap.find_service_entry(fake_svc).is_none(),
        "Rejected non-allowlisted service must not be recorded in snapshot"
    );
}

// =========================================================================
// 4. Maintenance Reports, WinGet Guard & Spooler Edge Cases
// =========================================================================

#[test]
fn test_maintenance_report_exports_create_dir_and_format_content() {
    let tmp = tempdir().unwrap();
    let nested_reports = tmp.path().join("deep").join("reports_out");
    assert!(!nested_reports.exists());

    for english in [false, true] {
        let txt_path =
            export_system_report(&nested_reports, english).expect("TXT report export must succeed");
        assert!(txt_path.is_file());
        assert_eq!(txt_path.extension().and_then(|e| e.to_str()), Some("txt"));
        let txt_body = fs::read_to_string(&txt_path).unwrap();
        assert!(txt_body.contains("WINDOWS 10 & 11 TWEAK TOOL"));
        assert!(txt_body.contains("CPU"));
        assert_eq!(txt_body.contains("System Diagnostics Report"), english);
        assert_eq!(txt_body.contains("تقرير تشخيص"), !english);

        let html_path = export_html_benchmark_report(&nested_reports, english)
            .expect("HTML report export must succeed");
        assert!(html_path.is_file());
        assert_eq!(html_path.extension().and_then(|e| e.to_str()), Some("html"));
        let html_body = fs::read_to_string(&html_path).unwrap();
        assert!(html_body.starts_with("<!DOCTYPE html>"));
        assert!(html_body.contains("</html>"));
        assert!(html_body.contains("Windows Tweak Tool"));
        let expected_tag = if english {
            r#"<html lang="en" dir="ltr">"#
        } else {
            r#"<html lang="ar" dir="rtl">"#
        };
        assert!(html_body.contains(expected_tag));
    }
}

#[test]
fn test_maintenance_install_selected_winget_apps_empty_rejected() {
    let res = install_selected_winget_apps(&[]);
    assert!(
        matches!(res, Err(TweakError::Safety(_))),
        "Empty app_ids slice must be rejected with Safety error, got {:?}",
        res
    );
}

#[test]
fn test_maintenance_repair_spooler_edge_cases() {
    struct ConfigurableSpooler {
        is_running: bool,
        fail_stop: bool,
        fail_start: bool,
        stop_calls: usize,
        start_calls: usize,
    }

    impl SpoolerServiceController for ConfigurableSpooler {
        fn is_running(&mut self) -> win_tweak_core::Result<bool> {
            Ok(self.is_running)
        }
        fn stop(&mut self) -> win_tweak_core::Result<()> {
            self.stop_calls += 1;
            if self.fail_stop {
                return Err(TweakError::Service("simulated stop failure".to_string()));
            }
            self.is_running = false;
            Ok(())
        }
        fn start(&mut self) -> win_tweak_core::Result<()> {
            self.start_calls += 1;
            if self.fail_start {
                return Err(TweakError::Service("simulated start failure".to_string()));
            }
            self.is_running = true;
            Ok(())
        }
    }

    let tmp = tempdir().unwrap();
    let mock_windir = tmp.path().join("Windows");
    let missing_spool = mock_windir.join("System32").join("spool").join("PRINTERS");

    // 1. Missing spool directory -> returns Err AND still restarts Spooler if it was running
    let mut ctrl_missing = ConfigurableSpooler {
        is_running: true,
        fail_stop: false,
        fail_start: false,
        stop_calls: 0,
        start_calls: 0,
    };
    let err_missing =
        repair_spooler_with_controller(&mut ctrl_missing, Some(&missing_spool), Some(&mock_windir))
            .unwrap_err();
    assert!(err_missing.to_string().contains("does not exist"));
    assert_eq!(ctrl_missing.stop_calls, 1);
    assert_eq!(ctrl_missing.start_calls, 1);
    assert!(ctrl_missing.is_running);

    // 2. stop() failure aborts before touching files or calling start()
    fs::create_dir_all(&missing_spool).unwrap();
    let job = missing_spool.join("pending.spl");
    fs::write(&job, b"job").unwrap();

    let mut ctrl_stop_fail = ConfigurableSpooler {
        is_running: true,
        fail_stop: true,
        fail_start: false,
        stop_calls: 0,
        start_calls: 0,
    };
    let err_stop = repair_spooler_with_controller(
        &mut ctrl_stop_fail,
        Some(&missing_spool),
        Some(&mock_windir),
    )
    .unwrap_err();
    assert!(err_stop.to_string().contains("Failed to stop"));
    assert_eq!(ctrl_stop_fail.stop_calls, 1);
    assert_eq!(ctrl_stop_fail.start_calls, 0);
    assert!(
        job.exists(),
        "Queue file must not be touched when stop() fails"
    );

    // 3. start() failure after cleanup surfaces explicit error
    let mut ctrl_start_fail = ConfigurableSpooler {
        is_running: true,
        fail_stop: false,
        fail_start: true,
        stop_calls: 0,
        start_calls: 0,
    };
    let err_start = repair_spooler_with_controller(
        &mut ctrl_start_fail,
        Some(&missing_spool),
        Some(&mock_windir),
    )
    .unwrap_err();
    assert!(err_start.to_string().contains("Failed to restart Spooler"));
    assert_eq!(ctrl_start_fail.stop_calls, 1);
    assert_eq!(ctrl_start_fail.start_calls, 1);
    assert!(!job.exists());
}

// =========================================================================
// 5. Models, Power, Cleaner, Network & Hardware Edge Cases
// =========================================================================

#[test]
fn test_models_deserialize_power_opt_and_case_insensitive_finders() {
    // 1. Legacy string Power field deserializes into PowerSnapshot
    let legacy_json = json!({
        "Version": 3,
        "CreatedAt": "2026-11-20T00:00:00Z",
        "Status": "Completed",
        "Options": ["cpu_unpark"],
        "Power": "381b4222-f694-41f0-9685-ff5bb260df2e"
    });
    let snap_legacy: Snapshot = serde_json::from_value(legacy_json).unwrap();
    let p_leg = snap_legacy
        .power
        .as_ref()
        .expect("Legacy Power string must deserialize");
    assert_eq!(p_leg.scheme, "381b4222-f694-41f0-9685-ff5bb260df2e");
    assert!(p_leg.settings.is_empty());

    // 2. Null Power field deserializes to None
    let null_json = json!({
        "Version": 3,
        "CreatedAt": "2026-11-20T00:00:00Z",
        "Status": "Completed",
        "Options": ["safe"],
        "Power": null
    });
    let snap_null: Snapshot = serde_json::from_value(null_json).unwrap();
    assert!(snap_null.power.is_none());

    // 3. Full PowerSnapshot object + case-insensitive find_*_entry helpers
    let mut snap = Snapshot::default();
    snap.registry.insert(
        "hkcu:\\software\\testkey|myval".to_string(),
        RegistrySnapshotEntry {
            path: "HKCU:\\Software\\TestKey".to_string(),
            name: "MyVal".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(json!(1)),
            owners: vec!["safe".to_string()],
        },
    );
    snap.services.insert(
        "SysMain".to_string(),
        ServiceSnapshotEntry {
            name: "SysMain".to_string(),
            start_mode: "2".to_string(),
            status: "Running".to_string(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["services".to_string()],
        },
    );
    snap.bcd.insert(
        "disabledynamictick".to_string(),
        BcdSnapshotEntry {
            name: "disabledynamictick".to_string(),
            exists: true,
            value: Some("No".to_string()),
            owners: vec!["timerres".to_string()],
        },
    );
    snap.dns.insert(
        "Ethernet".to_string(),
        DnsSnapshotEntry {
            interface_alias: "Ethernet".to_string(),
            interface_guid: String::new(),
            address_family: "IPv4".to_string(),
            automatic: true,
            server_addresses: vec![],
            owners: vec!["dns_cf".to_string()],
        },
    );
    snap.appx.insert(
        "Microsoft.BingNews".to_string(),
        AppxSnapshotEntry {
            package_name: "Microsoft.BingNews".to_string(),
            package_family_name: "Microsoft.BingNews_8wekyb3d8bbwe".to_string(),
            is_provisioned: false,
            manifest_path: None,
            owners: vec!["debloat".to_string()],
        },
    );
    snap.doh.insert(
        "1.1.1.1".to_string(),
        DohSnapshotEntry {
            server_address: "1.1.1.1".to_string(),
            doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
            auto_upgrade: true,
            allow_fallback_to_udp: false,
            exists: true,
            owners: vec!["doh_encrypted".to_string()],
        },
    );

    let mut power_settings = IndexMap::new();
    power_settings.insert(
        "54533251-82be-4824-96c1-47b60b740d00/0cc5b647-c1df-4637-891a-dec35c318583".to_string(),
        PowerSettingEntry {
            scheme_guid: "381b4222-f694-41f0-9685-ff5bb260df2e".to_string(),
            subgroup_guid: "54533251-82be-4824-96c1-47b60b740d00".to_string(),
            setting_guid: "0cc5b647-c1df-4637-891a-dec35c318583".to_string(),
            ac_value_index: Some(100),
            dc_value_index: Some(50),
            exists: true,
            owners: vec!["cpu_unpark".to_string()],
        },
    );
    snap.power = Some(PowerSnapshot {
        scheme: "381b4222-f694-41f0-9685-ff5bb260df2e".to_string(),
        created_schemes: vec![],
        settings: power_settings,
        owners: vec!["cpu_unpark".to_string()],
    });

    assert!(snap
        .find_registry_entry("HKCU:/SOFTWARE/TESTKEY", "MYVAL")
        .is_some());
    assert!(snap.find_service_entry("sysmain").is_some());
    assert!(snap.find_bcd_entry("DISABLEDYNAMICTICK").is_some());
    assert!(snap.find_dns_entry("ethernet").is_some());
    assert!(snap
        .find_appx_entry("microsoft.bingnews_8wekyb3d8bbwe")
        .is_some());
    assert!(snap.find_doh_entry("1.1.1.1").is_some());
    assert!(snap
        .find_power_setting_entry("0CC5B647-C1DF-4637-891A-DEC35C318583")
        .is_some());

    // Roundtrip serde of full Snapshot with PowerSnapshot
    let serialized = serde_json::to_string(&snap).unwrap();
    let roundtripped: Snapshot = serde_json::from_str(&serialized).unwrap();
    assert_eq!(roundtripped.power, snap.power);
}

#[test]
fn test_power_restore_setting_noop_when_not_exists() {
    let entry = PowerSettingEntry {
        scheme_guid: "381b4222-f694-41f0-9685-ff5bb260df2e".to_string(),
        subgroup_guid: "54533251-82be-4824-96c1-47b60b740d00".to_string(),
        setting_guid: "0cc5b647-c1df-4637-891a-dec35c318583".to_string(),
        ac_value_index: None,
        dc_value_index: None,
        exists: false,
        owners: vec!["cpu_unpark".to_string()],
    };
    assert!(
        restore_power_setting(&entry).is_ok(),
        "restore_power_setting must be a clean no-op when exists == false"
    );
}

#[test]
fn test_cleaner_handle_type_mismatches_do_not_delete() {
    let tmp = tempdir().unwrap();
    let dir_path = tmp.path().join("target_dir");
    let file_path = tmp.path().join("target_file.txt");
    fs::create_dir_all(&dir_path).unwrap();
    fs::write(&file_path, b"keep_me").unwrap();

    // safe_delete_file_via_handle on a directory must NOT delete the directory
    let file_on_dir = safe_delete_file_via_handle(&dir_path);
    assert!(
        matches!(file_on_dir, Ok(false) | Err(TweakError::Safety(_))),
        "safe_delete_file_via_handle on directory must skip or return Safety error, got {:?}",
        file_on_dir
    );
    assert!(dir_path.is_dir(), "Directory must remain intact");

    // safe_delete_dir_via_handle on a regular file must return Ok(false) and preserve the file
    let dir_on_file = safe_delete_dir_via_handle(&file_path);
    assert!(
        matches!(dir_on_file, Ok(false)),
        "safe_delete_dir_via_handle on regular file must return Ok(false), got {:?}",
        dir_on_file
    );
    assert!(file_path.is_file(), "Regular file must remain intact");
}

#[test]
fn test_network_apply_dns_provider_dry_run_and_unknown_provider() {
    let dry = Journal::new_dry_run();
    assert!(apply_dns_provider("dns_cf", &dry).is_ok());

    let tmp = tempdir().unwrap();
    let live = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let err = apply_dns_provider("nonexistent_dns_provider_xyz", &live).unwrap_err();
    assert!(
        matches!(err, TweakError::Network(_)),
        "Unknown DNS provider must return TweakError::Network, got {:?}",
        err
    );
}

#[test]
fn test_hardware_diagnostics_and_recommendation_edge_cases() {
    let diag = get_hardware_diagnostics();
    assert!(!diag.summary_text_en.is_empty());
    assert!(!diag.summary_text_ar.is_empty());
    assert!(!diag.details.is_empty());

    // Gaming laptop on battery -> Balanced (battery conservation) vs unknown vendor fallback -> Safe
    let unknown_vendor_profile = HardwareProfile {
        cpu: CpuArchitectureInfo {
            vendor: CpuVendor::Other("ARM64".to_string()),
            brand_name: "Generic ARM Processor".to_string(),
            logical_cores: 8,
            physical_cores: 8,
            is_intel_hybrid: false,
            p_cores: 8,
            e_cores: 0,
            is_amd_x3d: false,
            l3_cache_kb: 8192,
        },
        system: SystemCapabilities {
            total_ram_mb: 16384,
            total_ram_gb: 16.0,
            is_laptop: false,
            is_on_battery: false,
            windows_build: 22631,
            is_windows_11: true,
        },
    };
    let rec = recommend_preset(&unknown_vendor_profile);
    assert!(!rec.preset_id.is_empty());
    assert!(rec.confidence > 0.0 && rec.confidence <= 1.0);
}

#[test]
fn test_best_effort_cleanup_skips_locked_file_and_completes_batch_with_warning_note() {
    use std::os::windows::fs::OpenOptionsExt;
    use win_tweak_core::cleaner::clear_safe_directory_best_effort;
    use win_tweak_core::operations::record_current_tweak_warning;

    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let work_dir = tmp.path().join("temp_cache");
    let nested_dir = work_dir.join("in_use_sub");
    fs::create_dir_all(&nested_dir).unwrap();

    let unlocked_root = work_dir.join("stale.tmp");
    let unlocked_nested = nested_dir.join("old.tmp");
    let locked_nested = nested_dir.join("active.lock");
    fs::write(&unlocked_root, b"1234567890").unwrap();
    fs::write(&unlocked_nested, b"abcdef").unwrap();
    fs::write(&locked_nested, b"locked_data").unwrap();

    let _lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&locked_nested)
        .unwrap();

    let journal = Journal::new(Some(snap_dir)).unwrap();
    let keys = vec!["cleanup".to_string(), "telemetry".to_string()];
    let mut recycle_bin_ran = false;
    let mut subsequent_tweak_ran = false;

    let batch = invoke_tweak_batch_with_applier(&keys, false, &journal, |def, _j| match def.key {
        "cleanup" => {
            let stats = clear_safe_directory_best_effort(&work_dir)?;
            assert_eq!(stats.files_removed, 2);
            assert_eq!(stats.bytes_freed, 16);
            assert_eq!(stats.files_skipped_locked, 1);
            assert_eq!(stats.dirs_skipped_locked, 0);
            assert_eq!(stats.dirs_skipped_non_empty, 1);
            if let Some(note) = stats.partial_skip_warning("cleanup") {
                record_current_tweak_warning(note);
            }
            recycle_bin_ran = true;
            Ok(())
        }
        "telemetry" => {
            subsequent_tweak_ran = true;
            Ok(())
        }
        other => panic!("Unexpected tweak key: {other}"),
    })
    .unwrap();

    assert!(
        batch.success,
        "Batch must succeed when only locked files are skipped"
    );
    assert_eq!(batch.applied_count(), 2);
    assert_eq!(batch.failed_count(), 0);
    assert_eq!(batch.skipped_count(), 0);
    assert!(
        recycle_bin_ran,
        "Later cleanup step (empty_recycle_bin) must still run"
    );
    assert!(
        subsequent_tweak_ran,
        "Subsequent tweaks in batch must still apply"
    );

    assert!(!unlocked_root.exists());
    assert!(!unlocked_nested.exists());
    assert!(locked_nested.exists());
    assert!(nested_dir.exists());

    let cleanup_item = &batch.results[0];
    assert_eq!(cleanup_item.key, "cleanup");
    assert_eq!(cleanup_item.status, BatchItemStatus::Applied);
    assert!(
        cleanup_item.message.contains("Applied with warning:")
            && cleanup_item.message.contains("1 locked file(s)"),
        "Expected partial-skip warning in cleanup item message, got: {}",
        cleanup_item.message
    );
    assert!(
        batch.message.contains("Warnings:") && batch.message.contains("cleanup: skipped"),
        "Expected partial-skip warning in BatchResult.message, got: {}",
        batch.message
    );

    let snap_path = batch
        .snapshot_path
        .as_ref()
        .expect("Batch must persist a transaction snapshot");
    let raw_snap = fs::read_to_string(snap_path).unwrap();
    let snapshot: Snapshot = serde_json::from_str(&raw_snap).unwrap();
    assert!(
        snapshot
            .notes
            .iter()
            .any(|n| n.contains("cleanup: skipped") && n.contains("1 locked file(s)")),
        "Expected partial-skip warning note in snapshot notes, got: {:?}",
        snapshot.notes
    );
}

#[test]
fn test_best_effort_cleanup_tolerates_concurrent_dir_changes_and_explorer_cache_removals() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use win_tweak_core::cleaner::{
        clear_explorer_caches_best_effort, clear_safe_directory_best_effort,
    };

    let tmp = tempdir().unwrap();
    let work_dir = tmp.path().join("live_temp");
    fs::create_dir_all(&work_dir).unwrap();

    let stop_dir = Arc::new(AtomicBool::new(false));
    let stop_dir_bg = Arc::clone(&stop_dir);
    let work_dir_bg = work_dir.clone();

    let dir_worker = std::thread::spawn(move || {
        let mut tick: u32 = 0;
        while !stop_dir_bg.load(Ordering::Relaxed) {
            let sub = work_dir_bg.join(format!("volatile_{}", tick % 6));
            let _ = fs::create_dir_all(&sub);
            let nested_file = sub.join(format!("entry_{}.tmp", tick % 4));
            let _ = fs::write(&nested_file, b"volatile_data");
            let root_file = work_dir_bg.join(format!("top_{}.tmp", tick % 6));
            let _ = fs::write(&root_file, b"top_data");
            if tick.is_multiple_of(2) {
                let _ = fs::remove_file(&nested_file);
                let _ = fs::remove_file(&root_file);
                let _ = fs::remove_dir(&sub);
            }
            tick = tick.wrapping_add(1);
        }
    });

    for _ in 0..20 {
        let res = clear_safe_directory_best_effort(&work_dir);
        assert!(
            res.is_ok(),
            "Concurrent directory changes must not abort best-effort cleanup: {:?}",
            res
        );
    }

    stop_dir.store(true, Ordering::Relaxed);
    dir_worker.join().unwrap();

    let local_root = tmp.path().join("local_appdata");
    let explorer_dir = local_root.join(r"Microsoft\Windows\Explorer");
    fs::create_dir_all(&explorer_dir).unwrap();

    let stop_exp = Arc::new(AtomicBool::new(false));
    let stop_exp_bg = Arc::clone(&stop_exp);
    let explorer_bg = explorer_dir.clone();

    let exp_worker = std::thread::spawn(move || {
        let mut tick: u32 = 0;
        while !stop_exp_bg.load(Ordering::Relaxed) {
            let icon_cache = explorer_bg.join(format!("iconcache_{}.db", tick % 6));
            let thumb_cache = explorer_bg.join(format!("thumbcache_{}.db", tick % 6));
            let _ = fs::write(&icon_cache, b"icon");
            let _ = fs::write(&thumb_cache, b"thumb");
            let _ = fs::remove_file(&icon_cache);
            let _ = fs::remove_file(&thumb_cache);
            tick = tick.wrapping_add(1);
        }
    });

    for _ in 0..20 {
        let res = clear_explorer_caches_best_effort(&local_root);
        assert!(
            res.is_ok(),
            "Concurrent Explorer cache removals must not abort best-effort cleanup: {:?}",
            res
        );
    }

    stop_exp.store(true, Ordering::Relaxed);
    exp_worker.join().unwrap();
}

#[test]
fn test_best_effort_cleanup_rejects_reparse_point_and_protected_path() {
    use win_tweak_core::cleaner::{
        clear_explorer_caches_best_effort, clear_safe_directory_best_effort,
    };

    let protected_err = clear_safe_directory_best_effort(Path::new(r"C:\Windows\System32"));
    assert!(
        matches!(protected_err, Err(TweakError::Safety(_))),
        "Protected path must fail fast with Safety error, got: {:?}",
        protected_err
    );

    let fixture = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let junction = fixture.path().join("junction_escape");
    let status = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            junction.to_str().unwrap(),
            outside.path().to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");

    let dir_err = clear_safe_directory_best_effort(fixture.path());
    assert!(
        matches!(dir_err, Err(TweakError::Safety(_))),
        "Directory containing junction must fail fast with Safety error, got: {:?}",
        dir_err
    );

    let local_fixture = tempdir().unwrap();
    let win_dir = local_fixture.path().join(r"Microsoft\Windows");
    fs::create_dir_all(&win_dir).unwrap();
    let exp_junction = win_dir.join("Explorer");
    let status2 = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            exp_junction.to_str().unwrap(),
            outside.path().to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status2.success(), "mklink /J for Explorer failed");

    let exp_err = clear_explorer_caches_best_effort(local_fixture.path());
    assert!(
        matches!(exp_err, Err(TweakError::Safety(_))),
        "Explorer junction must fail fast with Safety error, got: {:?}",
        exp_err
    );
}

#[test]
fn test_batch_preserves_earlier_cleanup_warnings_when_later_step_fails() {
    use std::os::windows::fs::OpenOptionsExt;
    use win_tweak_core::cleaner::{clear_safe_directory_best_effort, BestEffortCleanupStats};
    use win_tweak_core::models::Snapshot;
    use win_tweak_core::operations::{
        invoke_tweak_batch_with_applier, record_current_tweak_warning, BatchItemStatus,
    };

    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let cache_dir = tmp.path().join("cache_dir");
    fs::create_dir_all(&cache_dir).unwrap();

    let locked_file = cache_dir.join("active.lock");
    fs::write(&locked_file, b"locked").unwrap();
    let _lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&locked_file)
        .unwrap();

    let journal = Journal::new(Some(snap_dir)).unwrap();
    let keys = vec!["cleanup".to_string(), "telemetry".to_string()];

    let batch = invoke_tweak_batch_with_applier(&keys, false, &journal, |def, _j| match def.key {
        "cleanup" => {
            let mut stats = BestEffortCleanupStats::default();
            let step_result = (|| -> win_tweak_core::Result<()> {
                stats.merge(clear_safe_directory_best_effort(&cache_dir)?);
                Err(TweakError::System(
                    "Simulated empty_recycle_bin failure".to_string(),
                ))
            })();
            if let Some(note) = stats.partial_skip_warning("cleanup") {
                record_current_tweak_warning(note);
            }
            step_result
        }
        other => panic!("Unexpected tweak key executed after failure: {other}"),
    })
    .unwrap();

    assert!(!batch.success, "Batch must fail when later step fails");
    assert_eq!(batch.applied_count(), 0);
    assert_eq!(batch.failed_count(), 1);
    assert_eq!(batch.skipped_count(), 1);
    assert_eq!(batch.results[0].status, BatchItemStatus::Failed);
    assert!(
        batch.results[0]
            .message
            .contains("Simulated empty_recycle_bin failure"),
        "Failed item must keep fatal error message, got: {}",
        batch.results[0].message
    );
    assert!(
        batch
            .message
            .contains("Simulated empty_recycle_bin failure")
            && batch.message.contains("Warnings:")
            && batch.message.contains("cleanup: skipped 1 locked file(s)"),
        "BatchResult.message must retain both fatal error and earlier skip warning, got: {}",
        batch.message
    );

    let snap_path = batch
        .snapshot_path
        .as_ref()
        .expect("Batch must persist a transaction snapshot");
    let raw_snap = fs::read_to_string(snap_path).unwrap();
    let snapshot: Snapshot = serde_json::from_str(&raw_snap).unwrap();
    assert!(
        snapshot
            .notes
            .iter()
            .any(|n| n.contains("cleanup: skipped 1 locked file(s)")),
        "Snapshot notes must preserve earlier skip warning on failure, got: {:?}",
        snapshot.notes
    );
    assert!(
        snapshot
            .notes
            .iter()
            .any(|n| n.contains("Simulated empty_recycle_bin failure")),
        "Snapshot notes must also retain fatal failure message, got: {:?}",
        snapshot.notes
    );
}
