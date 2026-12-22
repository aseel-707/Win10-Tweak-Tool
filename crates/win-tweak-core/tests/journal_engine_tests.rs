use serde_json::json;
use tempfile::tempdir;
use win_tweak_core::journal::Journal;
use win_tweak_core::registry::{
    reg_get_raw, reg_key_exists, reg_remove_key_if_empty, reg_remove_value, reg_set_raw,
};

#[test]
fn test_strict_type_preservation_roundtrip_all_5_registry_types() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val_dword = "WinTweakTest_Types_Dword";
    let val_qword = "WinTweakTest_Types_Qword";
    let val_string = "WinTweakTest_Types_String";
    let val_multi = "WinTweakTest_Types_Multi";
    let val_binary = "WinTweakTest_Types_Binary";

    // 1. Initial State Setup for all 5 Win32 Registry Types
    // DWord boundary
    let orig_dword = 4294967295u32;
    reg_set_raw(test_key, val_dword, &json!(orig_dword), "DWord").unwrap();

    // QWord 64-bit value
    let orig_qword = 18446744073709551615u64;
    reg_set_raw(test_key, val_qword, &json!(orig_qword), "QWord").unwrap();

    // String with UTF-8 & Arabic characters
    let orig_string = "إعداد_ويندوز_الأصلي_OriginalValue";
    reg_set_raw(test_key, val_string, &json!(orig_string), "String").unwrap();

    // MultiString array
    let orig_multi = vec!["قيمة_1", "قيمة_2", "ThirdValueString"];
    reg_set_raw(test_key, val_multi, &json!(orig_multi), "MultiString").unwrap();

    // Binary byte array
    let orig_bin = vec![0u8, 1, 127, 128, 254, 255];
    reg_set_raw(test_key, val_binary, &json!(orig_bin), "Binary").unwrap();

    // 2. Start Snapshot Transaction
    let opt_name = "test_opt_all_types";
    journal.start_snapshot(&[opt_name.to_string()]).unwrap();
    journal.set_current_key(Some(opt_name.to_string()));

    // 3. Mutate every type through the journal
    journal
        .set_reg(test_key, val_dword, &json!(0), "DWord")
        .unwrap();
    journal
        .set_reg(test_key, val_qword, &json!(100u64), "QWord")
        .unwrap();
    journal
        .set_reg(test_key, val_string, &json!("ModifiedValue"), "String")
        .unwrap();
    journal
        .set_reg(
            test_key,
            val_multi,
            &json!(["Changed1", "Changed2"]),
            "MultiString",
        )
        .unwrap();
    journal
        .set_reg(test_key, val_binary, &json!([9, 8, 7]), "Binary")
        .unwrap();

    journal.complete_snapshot("Completed", &[]).unwrap();

    // 4. Verify mutations took effect
    let (kd, vd) = reg_get_raw(test_key, val_dword).unwrap().unwrap();
    assert_eq!(kd, "DWord");
    assert_eq!(vd, json!(0));

    let (kq, vq) = reg_get_raw(test_key, val_qword).unwrap().unwrap();
    assert_eq!(kq, "QWord");
    assert_eq!(vq, json!(100u64));

    let (ks, vs) = reg_get_raw(test_key, val_string).unwrap().unwrap();
    assert_eq!(ks, "String");
    assert_eq!(vs, json!("ModifiedValue"));

    let (km, vm) = reg_get_raw(test_key, val_multi).unwrap().unwrap();
    assert_eq!(km, "MultiString");
    assert_eq!(vm, json!(["Changed1", "Changed2"]));

    let (kb, vb) = reg_get_raw(test_key, val_binary).unwrap().unwrap();
    assert_eq!(kb, "Binary");
    assert_eq!(vb, json!([9, 8, 7]));

    // 5. Revert the transaction
    let restored = journal.revert(&[opt_name.to_string()]).unwrap();
    assert_eq!(restored, 1);

    // 6. Strict Verification: Every value restored to exact original type and content
    let (kd_restored, vd_restored) = reg_get_raw(test_key, val_dword).unwrap().unwrap();
    assert_eq!(kd_restored, "DWord");
    assert_eq!(vd_restored, json!(orig_dword));

    let (kq_restored, vq_restored) = reg_get_raw(test_key, val_qword).unwrap().unwrap();
    assert_eq!(kq_restored, "QWord");
    assert_eq!(vq_restored, json!(orig_qword));

    let (ks_restored, vs_restored) = reg_get_raw(test_key, val_string).unwrap().unwrap();
    assert_eq!(ks_restored, "String");
    assert_eq!(vs_restored, json!(orig_string));

    let (km_restored, vm_restored) = reg_get_raw(test_key, val_multi).unwrap().unwrap();
    assert_eq!(km_restored, "MultiString");
    assert_eq!(vm_restored, json!(orig_multi));

    let (kb_restored, vb_restored) = reg_get_raw(test_key, val_binary).unwrap().unwrap();
    assert_eq!(kb_restored, "Binary");
    assert_eq!(vb_restored, json!(orig_bin));

    // Cleanup
    let _ = reg_remove_value(test_key, val_dword);
    let _ = reg_remove_value(test_key, val_qword);
    let _ = reg_remove_value(test_key, val_string);
    let _ = reg_remove_value(test_key, val_multi);
    let _ = reg_remove_value(test_key, val_binary);
}

#[test]
fn test_rollback_newly_created_value_deletes_value_and_empty_key() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let new_key = r"HKCU:\Software\Classes\Directory\shell\OpenPSAdmin";
    let val_name = "Icon";

    // Ensure it does not exist initially
    let _ = reg_remove_value(new_key, val_name);
    let _ = reg_remove_key_if_empty(new_key);

    assert!(
        reg_get_raw(new_key, val_name).unwrap().is_none(),
        "Value must not exist initially"
    );

    // Start snapshot
    journal
        .start_snapshot(&["new_val_opt".to_string()])
        .unwrap();
    journal.set_current_key(Some("new_val_opt".to_string()));

    // Write new value
    journal
        .set_reg(new_key, val_name, &json!(1), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Verify it exists now
    let (kind, val) = reg_get_raw(new_key, val_name).unwrap().unwrap();
    assert_eq!(kind, "DWord");
    assert_eq!(val, json!(1));

    // Revert
    let count = journal.revert(&["new_val_opt".to_string()]).unwrap();
    assert_eq!(count, 1);

    // Verify the value was deleted and key cleaned up
    assert!(
        reg_get_raw(new_key, val_name).unwrap().is_none(),
        "Value must be deleted after rollback"
    );
    assert!(
        !reg_key_exists(new_key),
        "Newly created key must be cleaned up if it was empty"
    );
}

#[test]
fn test_multi_option_ownership_prevents_premature_rollback() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val_name = "WinTweakTest_SharedMultiOwner";

    // Initial state = 100
    reg_set_raw(test_key, val_name, &json!(100), "DWord").unwrap();

    // Start snapshot with both Option A and Option B
    journal
        .start_snapshot(&["OptionA".to_string(), "OptionB".to_string()])
        .unwrap();

    // Option A touches it
    journal.set_current_key(Some("OptionA".to_string()));
    journal
        .set_reg(test_key, val_name, &json!(200), "DWord")
        .unwrap();

    // Option B also touches/claims it
    journal.set_current_key(Some("OptionB".to_string()));
    journal
        .set_reg(test_key, val_name, &json!(300), "DWord")
        .unwrap();

    journal.complete_snapshot("Completed", &[]).unwrap();

    // Value in registry is currently 300
    let (_, val_mid) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(val_mid, json!(300));

    // Revert only Option A
    let count = journal.revert(&["OptionA".to_string()]).unwrap();
    assert_eq!(count, 1);

    // Because Option B is still active and has not been reverted,
    // the shared setting MUST NOT be prematurely rolled back to 100!
    let (_, val_after_a) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(
        val_after_a,
        json!(300),
        "Shared setting must be preserved while OptionB is still active"
    );

    // Now revert Option B
    let count_b = journal.revert(&["OptionB".to_string()]).unwrap();
    assert_eq!(count_b, 1);

    // Now that all owners are reverted, the original value (100) must be restored!
    let (_, val_after_b) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(
        val_after_b,
        json!(100),
        "Shared setting must restore to original after all owners are reverted"
    );

    // Cleanup
    let _ = reg_remove_value(test_key, val_name);
}

#[test]
fn test_snapshot_dependency_ordering_enforcement() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val_name = "WinTweakTest_DepOrdering";

    reg_set_raw(test_key, val_name, &json!(10), "DWord").unwrap();

    // Snapshot 1 (older)
    let snap1_path = journal.start_snapshot(&["older_opt".to_string()]).unwrap();
    journal.set_current_key(Some("older_opt".to_string()));
    journal
        .set_reg(test_key, val_name, &json!(20), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Sleep briefly to ensure different timestamp
    std::thread::sleep(std::time::Duration::from_millis(50));

    // Snapshot 2 (newer)
    let snap2_path = journal.start_snapshot(&["newer_opt".to_string()]).unwrap();
    journal.set_current_key(Some("newer_opt".to_string()));
    journal
        .set_reg(test_key, val_name, &json!(30), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    assert!(snap2_path.file_name() > snap1_path.file_name());

    // Attempting selective rollback of older_opt directly MUST fail
    // because newer_opt in a newer snapshot also modified the same setting
    let res = journal.restore_snapshot(&snap1_path, &["older_opt".to_string()]);
    assert!(res.is_err());
    match res.unwrap_err() {
        win_tweak_core::error::TweakError::Journal(msg) => {
            assert!(
                msg.contains("Restore newer dependent options first"),
                "Expected dependency order error, got: {}",
                msg
            );
        }
        other => panic!("Expected Journal error, got: {:?}", other),
    }

    // Reverting newer_opt first succeeds
    let count2 = journal.revert(&["newer_opt".to_string()]).unwrap();
    assert_eq!(count2, 1);

    // Now reverting older_opt succeeds
    let count1 = journal.revert(&["older_opt".to_string()]).unwrap();
    assert_eq!(count1, 1);

    // Initial value 10 restored
    let (_, final_val) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(final_val, json!(10));

    // Cleanup
    let _ = reg_remove_value(test_key, val_name);
}

#[test]
fn test_revert_unknown_or_already_restored_option_rejected() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    // Unknown option with empty journal
    let res = journal.revert(&["completely_unknown_opt".to_string()]);
    assert!(res.is_err());
    match res.unwrap_err() {
        win_tweak_core::error::TweakError::Journal(msg) => {
            assert!(msg.contains("No unrestored journal found for"));
        }
        other => panic!("Expected Journal error, got: {:?}", other),
    }

    // Now record a snapshot and restore it
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val_name = "WinTweakTest_DoubleRestore";
    reg_set_raw(test_key, val_name, &json!(1), "DWord").unwrap();

    journal.start_snapshot(&["double_opt".to_string()]).unwrap();
    journal.set_current_key(Some("double_opt".to_string()));
    journal
        .set_reg(test_key, val_name, &json!(2), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // First revert succeeds
    let count = journal.revert(&["double_opt".to_string()]).unwrap();
    assert_eq!(count, 1);

    // Second revert must fail because it was already restored
    let res_second = journal.revert(&["double_opt".to_string()]);
    assert!(res_second.is_err());

    let _ = reg_remove_value(test_key, val_name);
}

#[test]
fn test_journal_default_fallback_initialization() {
    let default_journal = Journal::default();
    assert!(!default_journal.is_active());
    assert!(default_journal.active_snapshot_path().is_none());
}

#[test]
fn test_journal_service_and_bcd_snapshot_capture() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    let snap_path = journal
        .start_snapshot(&["svc_bcd_opt".to_string()])
        .unwrap();
    journal.set_current_key(Some("svc_bcd_opt".to_string()));

    // Capture service state using an allowlisted catalog service
    let svc_res = journal.save_service_original_state("WerSvc");
    assert!(svc_res.is_ok());

    // Capture BCD state (requires elevation to query bcdedit)
    if win_tweak_core::is_elevated() {
        let bcd_res = journal.save_bcd_original_state("disabledynamictick");
        assert!(bcd_res.is_ok());
    } else {
        let bcd_res = journal.save_bcd_original_state("disabledynamictick");
        assert!(
            bcd_res.is_err(),
            "bcdedit without elevation must return error"
        );
    }

    journal.complete_snapshot("Completed", &[]).unwrap();

    // Verify snapshot file contents
    let content = std::fs::read_to_string(&snap_path).unwrap();
    let snap: win_tweak_core::models::Snapshot = serde_json::from_str(&content).unwrap();

    assert!(snap.services.contains_key("WerSvc"));
    let svc_entry = &snap.services["WerSvc"];
    assert_eq!(svc_entry.name, "WerSvc");
    assert!(svc_entry.owners.contains(&"svc_bcd_opt".to_string()));
    assert!(
        Journal::validate_snapshot_for_restore(&snap, &[]).is_ok(),
        "Snapshot captured via save_service_original_state must pass restore validation"
    );

    if win_tweak_core::is_elevated() {
        assert!(snap.bcd.contains_key("disabledynamictick"));
        let bcd_entry = &snap.bcd["disabledynamictick"];
        assert_eq!(bcd_entry.name, "disabledynamictick");
        assert!(bcd_entry.owners.contains(&"svc_bcd_opt".to_string()));
    }
}

#[test]
fn test_journal_v2_full_revert_support() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val_name = "WinTweakTest_V2Legacy";

    // Set initial registry value
    reg_set_raw(test_key, val_name, &json!(55), "DWord").unwrap();

    // Craft a valid Version 2 snapshot JSON file
    let v2_file = snap_dir.join("snapshot_20261106_120000_000_v2legacy.json");
    let mut reg_map = indexmap::IndexMap::new();
    reg_map.insert(
        format!("{}|{}", test_key, val_name),
        win_tweak_core::models::RegistrySnapshotEntry {
            path: test_key.to_string(),
            name: val_name.to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(json!(55)),
            owners: vec!["v2_opt".to_string()],
        },
    );

    let v2_snap = win_tweak_core::models::Snapshot {
        version: 2,
        created_at: "2026-11-06T12:00:00Z".to_string(),
        status: "Completed".to_string(),
        options: vec!["v2_opt".to_string()],
        registry: reg_map,
        ..Default::default()
    };
    std::fs::write(&v2_file, serde_json::to_string_pretty(&v2_snap).unwrap()).unwrap();

    // Mutate the value to 99
    reg_set_raw(test_key, val_name, &json!(99), "DWord").unwrap();
    let (_, curr_val) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(curr_val, json!(99));

    // Full revert via revert(&[]) should restore v2 snapshot
    let count = journal
        .revert(&[])
        .expect("Reverting v2 snapshot full restore should succeed");
    assert_eq!(count, 1);

    // Verify restored back to 55
    let (_, val_after) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(val_after, json!(55));

    // Cleanup
    let _ = reg_remove_value(test_key, val_name);
}

#[test]
fn test_cross_snapshot_service_dependency_conflict() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    // Create snapshot 1 (older): modifies service "SysMain"
    let snap1_path = snap_dir.join("snapshot_20261106_100000_000_snap1.json");
    let mut svc_map1 = indexmap::IndexMap::new();
    svc_map1.insert(
        "SysMain".to_string(),
        win_tweak_core::models::ServiceSnapshotEntry {
            name: "SysMain".to_string(),
            start_mode: "Manual".to_string(),
            status: "Stopped".to_string(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["opt_service_1".to_string()],
        },
    );
    let snap1 = win_tweak_core::models::Snapshot {
        version: 3,
        created_at: "2026-11-06T10:00:00Z".to_string(),
        status: "Completed".to_string(),
        options: vec!["opt_service_1".to_string()],
        services: svc_map1,
        ..Default::default()
    };
    std::fs::write(&snap1_path, serde_json::to_string_pretty(&snap1).unwrap()).unwrap();

    // Create snapshot 2 (newer): also modifies service "SysMain"
    let snap2_path = snap_dir.join("snapshot_20261106_110000_000_snap2.json");
    let mut svc_map2 = indexmap::IndexMap::new();
    svc_map2.insert(
        "SysMain".to_string(),
        win_tweak_core::models::ServiceSnapshotEntry {
            name: "SysMain".to_string(),
            start_mode: "Disabled".to_string(),
            status: "Stopped".to_string(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["opt_service_2".to_string()],
        },
    );
    let snap2 = win_tweak_core::models::Snapshot {
        version: 3,
        created_at: "2026-11-06T11:00:00Z".to_string(),
        status: "Completed".to_string(),
        options: vec!["opt_service_2".to_string()],
        services: svc_map2,
        ..Default::default()
    };
    std::fs::write(&snap2_path, serde_json::to_string_pretty(&snap2).unwrap()).unwrap();

    // Attempting to selectively restore older snapshot ("opt_service_1") MUST fail
    // because newer snapshot also touched "SysMain"!
    let err = journal.revert(&["opt_service_1".to_string()]);
    assert!(
        err.is_err(),
        "Expected cross-snapshot service dependency error, got: {:?}",
        err
    );
    let msg = err.unwrap_err().to_string();
    assert!(
        msg.contains("newer snapshot")
            || msg.contains("SysMain")
            || msg.contains("modified by newer"),
        "Error message should mention newer snapshot or conflict, got: {}",
        msg
    );
}

#[test]
fn test_cross_snapshot_bcd_dependency_conflict() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    // Create snapshot 1 (older): modifies BCD "disabledynamictick"
    let snap1_path = snap_dir.join("snapshot_20261106_100000_000_bcd1.json");
    let mut bcd_map1 = indexmap::IndexMap::new();
    bcd_map1.insert(
        "disabledynamictick".to_string(),
        win_tweak_core::models::BcdSnapshotEntry {
            name: "disabledynamictick".to_string(),
            exists: true,
            value: Some("No".to_string()),
            owners: vec!["opt_bcd_1".to_string()],
        },
    );
    let snap1 = win_tweak_core::models::Snapshot {
        version: 3,
        created_at: "2026-11-06T10:00:00Z".to_string(),
        status: "Completed".to_string(),
        options: vec!["opt_bcd_1".to_string()],
        bcd: bcd_map1,
        ..Default::default()
    };
    std::fs::write(&snap1_path, serde_json::to_string_pretty(&snap1).unwrap()).unwrap();

    // Create snapshot 2 (newer): also modifies BCD "disabledynamictick"
    let snap2_path = snap_dir.join("snapshot_20261106_110000_000_bcd2.json");
    let mut bcd_map2 = indexmap::IndexMap::new();
    bcd_map2.insert(
        "disabledynamictick".to_string(),
        win_tweak_core::models::BcdSnapshotEntry {
            name: "disabledynamictick".to_string(),
            exists: true,
            value: Some("Yes".to_string()),
            owners: vec!["opt_bcd_2".to_string()],
        },
    );
    let snap2 = win_tweak_core::models::Snapshot {
        version: 3,
        created_at: "2026-11-06T11:00:00Z".to_string(),
        status: "Completed".to_string(),
        options: vec!["opt_bcd_2".to_string()],
        bcd: bcd_map2,
        ..Default::default()
    };
    std::fs::write(&snap2_path, serde_json::to_string_pretty(&snap2).unwrap()).unwrap();

    // Attempting to selectively restore older snapshot ("opt_bcd_1") MUST fail
    let err = journal.revert(&["opt_bcd_1".to_string()]);
    assert!(
        err.is_err(),
        "Expected cross-snapshot BCD dependency conflict error, got: {:?}",
        err
    );
}

#[test]
fn test_startup_toggle_auto_snapshot_and_rollback() {
    use win_tweak_core::startup::{set_startup_program_state, StartupProgram};

    // 1. Verify non-allowlisted Run registry path is strictly rejected without mutating registry or leaving active snapshot
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let active_key = "HKCU:\\Software\\WinTweakTest_StartupRun";
    let disabled_key = "HKCU:\\Software\\WinTweakTest_StartupRun_Disabled";
    let item_name = "MockStartupApp";
    let item_cmd = "C:\\Program Files\\MockApp\\app.exe --minimized";

    let _ = reg_remove_value(active_key, item_name);
    let _ = reg_remove_value(disabled_key, item_name);
    reg_set_raw(active_key, item_name, &json!(item_cmd), "String").unwrap();

    let unauthorized_item = StartupProgram {
        name: item_name.to_string(),
        command: item_cmd.to_string(),
        command_kind: "String".to_string(),
        location: "HKCU Run".to_string(),
        reg_path: active_key.to_string(),
        enabled: true,
    };

    assert!(!journal.is_active());
    let reject_res = set_startup_program_state(&unauthorized_item, false, &journal);
    assert!(
        matches!(
            reject_res,
            Err(win_tweak_core::error::TweakError::Safety(_))
        ),
        "Non-allowlisted Run key must be rejected with Safety error, got {:?}",
        reject_res
    );
    assert!(!journal.is_active());
    assert_eq!(
        reg_get_raw(active_key, item_name).unwrap().unwrap().1,
        json!(item_cmd)
    );
    assert!(reg_get_raw(disabled_key, item_name).unwrap().is_none());

    let _ = reg_remove_value(active_key, item_name);
    let _ = reg_remove_value(disabled_key, item_name);
    let _ = reg_remove_key_if_empty(active_key);
    let _ = reg_remove_key_if_empty(disabled_key);

    // 2. Test Startup Folder file toggle outside an active snapshot
    struct EnvRestore(Option<std::ffi::OsString>);
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            if let Some(prev) = &self.0 {
                std::env::set_var("APPDATA", prev);
            } else {
                std::env::remove_var("APPDATA");
            }
        }
    }

    let appdata_tmp = tempdir().unwrap();
    let _env_guard = EnvRestore(std::env::var_os("APPDATA"));
    std::env::set_var("APPDATA", appdata_tmp.path());

    let startup_dir = appdata_tmp
        .path()
        .join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
    std::fs::create_dir_all(&startup_dir).unwrap();
    let shortcut = startup_dir.join("MockApp.lnk");
    let shortcut_disabled = startup_dir.join("MockApp.lnk.disabled");
    std::fs::write(&shortcut, b"mock shortcut").unwrap();

    let folder_journal_dir = tempdir().unwrap();
    let folder_journal = Journal::new(Some(folder_journal_dir.path().join("snapshots"))).unwrap();

    let folder_item = StartupProgram {
        name: "MockApp.lnk".to_string(),
        command: shortcut.to_string_lossy().to_string(),
        command_kind: "File".to_string(),
        location: "Startup Folder".to_string(),
        reg_path: shortcut.to_string_lossy().to_string(),
        enabled: true,
    };

    // Dry-run must not move file
    let dry = Journal::new_dry_run();
    win_tweak_core::startup::set_startup_program_state_with_dir(
        &folder_item,
        false,
        &dry,
        &startup_dir,
    )
    .unwrap();
    assert!(shortcut.exists());
    assert!(!shortcut_disabled.exists());

    // Live disable moves shortcut -> shortcut.disabled in auto-created snapshot
    win_tweak_core::startup::set_startup_program_state_with_dir(
        &folder_item,
        false,
        &folder_journal,
        &startup_dir,
    )
    .unwrap();
    assert!(!shortcut.exists());
    assert!(shortcut_disabled.exists());

    // Live re-enable moves shortcut.disabled -> shortcut
    let folder_item_disabled = StartupProgram {
        enabled: false,
        reg_path: shortcut_disabled.to_string_lossy().to_string(),
        command: shortcut_disabled.to_string_lossy().to_string(),
        ..folder_item
    };
    win_tweak_core::startup::set_startup_program_state_with_dir(
        &folder_item_disabled,
        true,
        &folder_journal,
        &startup_dir,
    )
    .unwrap();
    assert!(shortcut.exists());
    assert!(!shortcut_disabled.exists());

    // Revert snapshots cleanly restores original state
    let folder_reverted = folder_journal
        .revert_with_startup_dir(&[], &startup_dir)
        .unwrap();
    assert_eq!(folder_reverted, 2);
    assert!(shortcut.exists());
    assert!(!shortcut_disabled.exists());
}

#[test]
fn test_multi_snapshot_full_revert_restores_all_in_order() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let shared_val = "WinTweakTest_MultiSnap_SharedVal";

    reg_set_raw(test_key, shared_val, &json!(100), "DWord").unwrap();
    let mut snap_paths = Vec::new();

    for i in 0..5u32 {
        let val_name = format!("WinTweakTest_MultiSnap_DistinctVal_{i}");
        reg_set_raw(test_key, &val_name, &json!(i), "DWord").unwrap();

        let opt = format!("multi_opt_{i}");
        let snap_path = journal.start_snapshot(std::slice::from_ref(&opt)).unwrap();
        journal.set_current_key(Some(opt));
        journal
            .set_reg(test_key, shared_val, &json!(200 + i), "DWord")
            .unwrap();
        journal
            .set_reg(test_key, &val_name, &json!(500 + i), "DWord")
            .unwrap();
        journal.complete_snapshot("Completed", &[]).unwrap();
        snap_paths.push(snap_path);

        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let restored = journal.revert(&[]).unwrap();
    assert_eq!(restored, 5);

    let (_, final_shared) = reg_get_raw(test_key, shared_val).unwrap().unwrap();
    assert_eq!(final_shared, json!(100));

    for i in 0..5u32 {
        let val_name = format!("WinTweakTest_MultiSnap_DistinctVal_{i}");
        let (_, final_val) = reg_get_raw(test_key, &val_name).unwrap().unwrap();
        assert_eq!(final_val, json!(i));
        let _ = reg_remove_value(test_key, &val_name);
    }

    for path in &snap_paths {
        let content = std::fs::read_to_string(path).unwrap();
        let snap: win_tweak_core::models::Snapshot = serde_json::from_str(&content).unwrap();
        assert_eq!(snap.status, "Restored");
    }

    let _ = reg_remove_value(test_key, shared_val);
}

#[test]
fn test_selective_revert_blocked_by_newer_overlap_and_partially_restored_snapshot() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let shared_val = "WinTweakTest_SelRevert_SharedVal";
    let other_val = "WinTweakTest_SelRevert_OtherVal";

    reg_set_raw(test_key, shared_val, &json!(10), "DWord").unwrap();
    reg_set_raw(test_key, other_val, &json!(20), "DWord").unwrap();

    // Older snapshot modifies SharedVal under older_opt
    journal.start_snapshot(&["older_opt".to_string()]).unwrap();
    journal.set_current_key(Some("older_opt".to_string()));
    journal
        .set_reg(test_key, shared_val, &json!(11), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    std::thread::sleep(std::time::Duration::from_millis(5));

    // Newer snapshot modifies SharedVal under newer_overlap_opt and OtherVal under newer_other_opt
    let newer_path = journal
        .start_snapshot(&[
            "newer_overlap_opt".to_string(),
            "newer_other_opt".to_string(),
        ])
        .unwrap();
    journal.set_current_key(Some("newer_overlap_opt".to_string()));
    journal
        .set_reg(test_key, shared_val, &json!(12), "DWord")
        .unwrap();
    journal.set_current_key(Some("newer_other_opt".to_string()));
    journal
        .set_reg(test_key, other_val, &json!(22), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Selective revert of older_opt must fail while newer snapshot is untouched
    let blocked = journal.revert(&["older_opt".to_string()]);
    assert!(blocked.is_err());
    assert!(
        blocked
            .unwrap_err()
            .to_string()
            .contains("Restore newer dependent options first"),
        "Expected dependency order error for untouched newer snapshot"
    );

    // Partially restore newer snapshot (only newer_other_opt)
    let partial_count = journal.revert(&["newer_other_opt".to_string()]).unwrap();
    assert_eq!(partial_count, 1);

    let newer_snap: win_tweak_core::models::Snapshot =
        serde_json::from_str(&std::fs::read_to_string(&newer_path).unwrap()).unwrap();
    assert_eq!(newer_snap.status, "PartiallyRestored");

    // Selective revert of older_opt must still fail while PartiallyRestored newer snapshot owns SharedVal
    let blocked_partial = journal.revert(&["older_opt".to_string()]);
    assert!(blocked_partial.is_err());
    assert!(
        blocked_partial
            .unwrap_err()
            .to_string()
            .contains("Restore newer dependent options first"),
        "Expected dependency order error for PartiallyRestored newer snapshot"
    );

    // Reverting both newer_overlap_opt and older_opt in one call succeeds in descending order
    let combined_count = journal
        .revert(&["newer_overlap_opt".to_string(), "older_opt".to_string()])
        .unwrap();
    assert_eq!(combined_count, 2);

    let (_, final_shared) = reg_get_raw(test_key, shared_val).unwrap().unwrap();
    let (_, final_other) = reg_get_raw(test_key, other_val).unwrap().unwrap();
    assert_eq!(final_shared, json!(10));
    assert_eq!(final_other, json!(20));

    let _ = reg_remove_value(test_key, shared_val);
    let _ = reg_remove_value(test_key, other_val);
}

#[test]
fn test_revert_blocked_by_corrupt_newer_snapshot() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let older_path = snap_dir.join("snapshot_20260101_000001.json");
    let newer_corrupt_path = snap_dir.join("snapshot_20260102_000001.json");

    let mut older = win_tweak_core::models::Snapshot {
        status: "Completed".to_string(),
        options: vec!["older_opt".to_string()],
        ..win_tweak_core::models::Snapshot::default()
    };
    older.registry.insert(
        r"hkcu:\software\microsoft\windows\currentversion\run_disabled|wintweaktest_corruptnewer"
            .to_string(),
        win_tweak_core::models::RegistrySnapshotEntry {
            path: r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled".to_string(),
            name: "WinTweakTest_CorruptNewer".to_string(),
            key_existed: true,
            exists: false,
            kind: None,
            value: None,
            owners: vec!["older_opt".to_string()],
        },
    );
    std::fs::write(&older_path, serde_json::to_string_pretty(&older).unwrap()).unwrap();
    std::fs::write(&newer_corrupt_path, "{ not valid json !!!").unwrap();

    let full_err = journal.revert(&[]).unwrap_err().to_string();
    assert!(
        full_err.contains("Cannot evaluate rollback safety")
            && full_err.contains("snapshot_20260102_000001.json"),
        "Expected corrupt newer snapshot error on full revert, got: {full_err}"
    );

    let selective_err = journal
        .revert(&["older_opt".to_string()])
        .unwrap_err()
        .to_string();
    assert!(
        selective_err.contains("Cannot evaluate rollback safety")
            && selective_err.contains("snapshot_20260102_000001.json"),
        "Expected corrupt newer snapshot error on selective revert, got: {selective_err}"
    );
}

#[test]
fn test_full_revert_skips_provisioned_appx_in_mixed_snapshot_and_restores_older_snapshot() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir)).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let older_val = "WinTweakTest_ProvMixed_OlderVal";
    let newer_val = "WinTweakTest_ProvMixed_NewerVal";

    reg_set_raw(test_key, older_val, &json!(10), "DWord").unwrap();
    reg_set_raw(test_key, newer_val, &json!(20), "DWord").unwrap();

    // Older reversible snapshot
    let older_path = journal.start_snapshot(&["older_opt".to_string()]).unwrap();
    journal.set_current_key(Some("older_opt".to_string()));
    journal
        .set_reg(test_key, older_val, &json!(11), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    std::thread::sleep(std::time::Duration::from_millis(5));

    // Newer mixed snapshot: reversible tweak + irreversible provisioned package removal
    let newer_path = journal
        .start_snapshot(&["newer_opt".to_string(), "provisioned_app".to_string()])
        .unwrap();
    journal.set_current_key(Some("newer_opt".to_string()));
    journal
        .set_reg(test_key, newer_val, &json!(22), "DWord")
        .unwrap();
    journal.set_current_key(Some("provisioned_app".to_string()));
    journal
        .save_appx_original_state(
            "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe",
            "Microsoft.BingNews",
            true,
            None,
        )
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Full rollback restores both reversible tweaks and reports the manual package.
    let report = journal.revert_with_report(&[]).unwrap();
    assert_eq!(report.restored_count, 2);
    assert!(report.manual_appx_pending);

    let (_, final_older) = reg_get_raw(test_key, older_val).unwrap().unwrap();
    let (_, final_newer) = reg_get_raw(test_key, newer_val).unwrap().unwrap();
    assert_eq!(final_older, json!(10));
    assert_eq!(final_newer, json!(20));

    let older_snap: win_tweak_core::models::Snapshot =
        serde_json::from_str(&std::fs::read_to_string(&older_path).unwrap()).unwrap();
    assert_eq!(older_snap.status, "Restored");

    let newer_snap: win_tweak_core::models::Snapshot =
        serde_json::from_str(&std::fs::read_to_string(&newer_path).unwrap()).unwrap();
    assert_eq!(newer_snap.status, "PartiallyRestored");
    assert!(newer_snap.restored_keys.contains(&"newer_opt".to_string()));
    assert!(
        !newer_snap
            .restored_keys
            .contains(&"provisioned_app".to_string()),
        "provisioned_app must not be marked as restored"
    );
    assert!(
        newer_snap
            .notes
            .iter()
            .any(|n| n.contains("Skipped irreversible provisioned AppX package")),
        "Expected clear skip notice in snapshot notes, got: {:?}",
        newer_snap.notes
    );

    // Repeated full rollback must not loop or fail with an AppX restore error
    let repeat_err = journal.revert(&[]).unwrap_err().to_string();
    assert!(
        repeat_err.contains("No unrestored journal found")
            && !repeat_err.contains("AppX restore error"),
        "Expected clean no-reversible-entries message on repeated full revert, got: {repeat_err}"
    );

    let _ = reg_remove_value(test_key, older_val);
    let _ = reg_remove_value(test_key, newer_val);
}

#[test]
fn test_full_revert_skips_preexisting_provisioned_only_snapshot_and_restores_older() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let older_val = "WinTweakTest_ProvOnly_OlderVal";

    reg_set_raw(test_key, older_val, &json!(100), "DWord").unwrap();

    // Older reversible snapshot
    let older_path = journal.start_snapshot(&["older_opt".to_string()]).unwrap();
    journal.set_current_key(Some("older_opt".to_string()));
    journal
        .set_reg(test_key, older_val, &json!(200), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Pre-existing on-disk newer snapshot containing ONLY is_provisioned entries
    let newer_path = snap_dir.join("snapshot_20991231_235959.json");
    let mut poisoned = win_tweak_core::models::Snapshot {
        status: "Completed".to_string(),
        options: vec!["provisioned_app".to_string()],
        ..win_tweak_core::models::Snapshot::default()
    };
    poisoned.appx.insert(
        "Microsoft.BingWeather_4.55.0_neutral_~_8wekyb3d8bbwe".to_string(),
        win_tweak_core::models::AppxSnapshotEntry {
            package_name: "Microsoft.BingWeather_4.55.0_neutral_~_8wekyb3d8bbwe".to_string(),
            package_family_name: "Microsoft.BingWeather".to_string(),
            is_provisioned: true,
            manifest_path: None,
            owners: vec!["provisioned_app".to_string()],
        },
    );
    std::fs::write(
        &newer_path,
        serde_json::to_string_pretty(&poisoned).unwrap(),
    )
    .unwrap();

    let restored = journal.revert(&[]).unwrap();
    assert_eq!(restored, 1);

    let (_, final_val) = reg_get_raw(test_key, older_val).unwrap().unwrap();
    assert_eq!(final_val, json!(100));

    let older_snap: win_tweak_core::models::Snapshot =
        serde_json::from_str(&std::fs::read_to_string(&older_path).unwrap()).unwrap();
    assert_eq!(older_snap.status, "Restored");

    let newer_snap: win_tweak_core::models::Snapshot =
        serde_json::from_str(&std::fs::read_to_string(&newer_path).unwrap()).unwrap();
    assert!(
        !newer_snap
            .restored_keys
            .contains(&"provisioned_app".to_string()),
        "provisioned_app must remain unrestored in poisoned snapshot"
    );

    let _ = reg_remove_value(test_key, older_val);
}

#[test]
fn test_named_snapshot_reports_manual_provisioned_work_without_claiming_completion() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let path = journal
        .start_snapshot(&["provisioned_app".to_string()])
        .unwrap();
    journal.set_current_key(Some("provisioned_app".to_string()));
    journal
        .save_appx_original_state(
            "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe",
            "Microsoft.BingNews",
            true,
            None,
        )
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    let report = journal.restore_snapshot_with_report(&path, &[]).unwrap();
    assert_eq!(report.restored_count, 0);
    assert!(report.manual_appx_pending);

    let snap = Journal::read_json_snapshot(&path).unwrap();
    assert_ne!(snap.status, "Restored");
    assert!(!snap.restored_keys.contains(&"provisioned_app".to_string()));
    assert!(journal.restore_snapshot(&path, &[]).is_err());
}

#[test]
fn test_targeted_revert_of_provisioned_app_returns_explicit_irreversible_error() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir)).unwrap();

    let snap_path = journal
        .start_snapshot(&["provisioned_app".to_string()])
        .unwrap();
    journal.set_current_key(Some("provisioned_app".to_string()));
    journal
        .save_appx_original_state(
            "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe",
            "Microsoft.BingNews",
            true,
            None,
        )
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    let err = journal
        .revert(&["provisioned_app".to_string()])
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("irreversible"),
        "Expected explicit irreversible error for targeted rollback, got: {err}"
    );

    let snap: win_tweak_core::models::Snapshot =
        serde_json::from_str(&std::fs::read_to_string(&snap_path).unwrap()).unwrap();
    assert!(
        !snap.restored_keys.contains(&"provisioned_app".to_string()),
        "Targeted revert must not mark provisioned_app as restored"
    );
    assert_ne!(snap.status, "Restored");
}

#[test]
fn test_revert_skips_historical_empty_error_v3_snapshot_with_lingering_key() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val_name = "WinTweakTest_HistoricalEmptyErr";
    let opt_key = "startup_item:WinTweakTest_HistoricalEmptyErr";

    reg_set_raw(test_key, val_name, &json!("original.exe"), "String").unwrap();

    let created_older = journal.start_snapshot(&[opt_key.to_string()]).unwrap();
    journal.set_current_key(Some(opt_key.to_string()));
    journal
        .set_reg(test_key, val_name, &json!("modified.exe"), "String")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    let older_path = snap_dir.join("snapshot_20260101_000001.json");
    std::fs::rename(created_older, &older_path).unwrap();

    // Historical v3 CompletedWithErrors snapshot with zero baselines but lingering option key
    let newer_empty_err_path = snap_dir.join("snapshot_20260102_000001.json");
    let newer_empty_err = win_tweak_core::models::Snapshot {
        version: 3,
        status: "CompletedWithErrors".to_string(),
        options: vec![opt_key.to_string()],
        notes: vec!["Failed before capturing baseline".to_string()],
        ..win_tweak_core::models::Snapshot::default()
    };
    std::fs::write(
        &newer_empty_err_path,
        serde_json::to_string_pretty(&newer_empty_err).unwrap(),
    )
    .unwrap();

    let restored = journal.revert(&[opt_key.to_string()]).unwrap();
    assert_eq!(restored, 1);

    let (_, val_after) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(val_after, json!("original.exe"));

    // Once the older snapshot is restored, the empty failed snapshot must not be counted as restorable.
    let second_revert = journal
        .revert(&[opt_key.to_string()])
        .unwrap_err()
        .to_string();
    assert!(
        second_revert.contains("No unrestored journal found"),
        "Expected empty failed snapshot to be ignored, got: {second_revert}"
    );

    let _ = reg_remove_value(test_key, val_name);
}

#[test]
fn test_non_exempt_snapshots_still_block_older_full_restore() {
    let with_unrestored_baseline = |mut snap: win_tweak_core::models::Snapshot| {
        snap.registry.insert(
            r"hkcu:\software\microsoft\windows\currentversion\run_disabled|wintweaktest_nonexempt"
                .to_string(),
            win_tweak_core::models::RegistrySnapshotEntry {
                path: r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled".to_string(),
                name: "WinTweakTest_NonExempt".to_string(),
                key_existed: true,
                exists: false,
                kind: None,
                value: None,
                owners: vec!["startup_item:Demo".to_string()],
            },
        );
        snap
    };

    for (label, newer) in [
        (
            "v2 CompletedWithErrors",
            win_tweak_core::models::Snapshot {
                version: 2,
                status: "CompletedWithErrors".to_string(),
                options: vec!["startup_item:Demo".to_string()],
                ..win_tweak_core::models::Snapshot::default()
            },
        ),
        (
            // Empty v3 InProgress snapshots are exempt; non-empty ones must still block.
            "v3 InProgress (non-empty)",
            with_unrestored_baseline(win_tweak_core::models::Snapshot {
                version: 3,
                status: "InProgress".to_string(),
                options: vec!["startup_item:Demo".to_string()],
                ..win_tweak_core::models::Snapshot::default()
            }),
        ),
        (
            "v3 Completed",
            with_unrestored_baseline(win_tweak_core::models::Snapshot {
                version: 3,
                status: "Completed".to_string(),
                options: vec!["startup_item:Demo".to_string()],
                ..win_tweak_core::models::Snapshot::default()
            }),
        ),
    ] {
        let tmp = tempdir().unwrap();
        let snap_dir = tmp.path().join("snapshots");
        let journal = Journal::new(Some(snap_dir.clone())).unwrap();
        let older_path = snap_dir.join("snapshot_20260101_000001.json");
        let newer_path = snap_dir.join("snapshot_20260102_000001.json");

        let older = win_tweak_core::models::Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["older_opt".to_string()],
            ..win_tweak_core::models::Snapshot::default()
        };
        std::fs::write(&older_path, serde_json::to_string_pretty(&older).unwrap()).unwrap();
        std::fs::write(&newer_path, serde_json::to_string_pretty(&newer).unwrap()).unwrap();

        let err = journal
            .restore_snapshot(&older_path, &[])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Restore newer snapshot first"),
            "Expected {label} snapshot to block older full restore, got: {err}"
        );
    }
}
