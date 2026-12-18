use serde_json::json;
use std::fs;
use tempfile::tempdir;
use win_tweak_core::error::TweakError;
use win_tweak_core::journal::Journal;
use win_tweak_core::models::Snapshot;

#[test]
fn test_corrupted_snapshot_binary_garbage() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    // 1. Non-UTF8 binary garbage triggers IO InvalidData
    let bad_file = snap_dir.join("snapshot_corrupted_binary.json");
    fs::write(&bad_file, [0xFF, 0xFE, 0x00, 0xAA, 0xDE, 0xAD, 0xBE, 0xEF]).unwrap();

    let res = journal.restore_snapshot(&bad_file, &[]);
    assert!(res.is_err(), "Restoring binary garbage must fail");
    match res.unwrap_err() {
        TweakError::Io(err) => {
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        }
        TweakError::Json(_) => {}
        other => panic!("Expected Io(InvalidData) or Json error, got: {:?}", other),
    }

    // 2. Valid UTF-8 text that is not JSON triggers Json error
    let text_garbage_file = snap_dir.join("snapshot_corrupted_text.json");
    fs::write(&text_garbage_file, "NOT_JSON_DATA_AT_ALL").unwrap();
    let res_text = journal.restore_snapshot(&text_garbage_file, &[]);
    assert!(res_text.is_err(), "Restoring non-JSON text must fail");
    match res_text.unwrap_err() {
        TweakError::Json(_) => {}
        other => panic!("Expected TweakError::Json, got: {:?}", other),
    }
}

#[test]
fn test_corrupted_snapshot_empty_file() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    let empty_file = snap_dir.join("snapshot_empty.json");
    fs::write(&empty_file, b"").unwrap();

    let res = journal.restore_snapshot(&empty_file, &[]);
    assert!(res.is_err(), "Restoring an empty file must fail");
    match res.unwrap_err() {
        TweakError::Json(_) => {} // EOF while parsing JSON
        other => panic!("Expected TweakError::Json, got: {:?}", other),
    }
}

#[test]
fn test_malformed_truncated_json() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    let truncated_file = snap_dir.join("snapshot_truncated.json");
    fs::write(
        &truncated_file,
        r#"{"Version": 3, "Status": "Completed", "Options": ["safe""#,
    )
    .unwrap();

    let res = journal.restore_snapshot(&truncated_file, &[]);
    assert!(res.is_err(), "Restoring truncated JSON must fail");
    match res.unwrap_err() {
        TweakError::Json(_) => {}
        other => panic!("Expected TweakError::Json, got: {:?}", other),
    }
}

#[test]
fn test_snapshot_missing_mandatory_fields() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    // Missing 'Status' and 'Options'
    let missing_fields_file = snap_dir.join("snapshot_missing_fields.json");
    fs::write(
        &missing_fields_file,
        r#"{"Version": 3, "CreatedAt": "2026-11-06T00:00:00Z"}"#,
    )
    .unwrap();

    let res = journal.restore_snapshot(&missing_fields_file, &[]);
    assert!(
        res.is_err(),
        "Restoring JSON with missing required fields must fail"
    );
    match res.unwrap_err() {
        TweakError::Json(_) => {}
        other => panic!("Expected TweakError::Json, got: {:?}", other),
    }
}

#[test]
fn test_snapshot_invalid_version_boundaries() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    // Version 0
    let v0_file = snap_dir.join("snapshot_v0.json");
    let v0_json = json!({
        "Version": 0,
        "CreatedAt": "2026-11-06T00:00:00Z",
        "Status": "Completed",
        "Options": ["safe"]
    });
    fs::write(&v0_file, serde_json::to_string(&v0_json).unwrap()).unwrap();
    let res0 = journal.restore_snapshot(&v0_file, &[]);
    assert!(res0.is_err());
    match res0.unwrap_err() {
        TweakError::Journal(msg) => assert!(msg.contains("Invalid configuration snapshot version")),
        other => panic!("Expected Journal error, got: {:?}", other),
    }

    // Version 1
    let v1_file = snap_dir.join("snapshot_v1.json");
    let v1_json = json!({
        "Version": 1,
        "CreatedAt": "2026-11-06T00:00:00Z",
        "Status": "Completed",
        "Options": ["safe"]
    });
    fs::write(&v1_file, serde_json::to_string(&v1_json).unwrap()).unwrap();
    let res1 = journal.restore_snapshot(&v1_file, &[]);
    assert!(res1.is_err());
    match res1.unwrap_err() {
        TweakError::Journal(msg) => assert!(msg.contains("Invalid configuration snapshot version")),
        other => panic!("Expected Journal error, got: {:?}", other),
    }

    // Version 4 (unsupported future version)
    let v4_file = snap_dir.join("snapshot_v4.json");
    let v4_json = json!({
        "Version": 4,
        "CreatedAt": "2026-11-06T00:00:00Z",
        "Status": "Completed",
        "Options": ["safe"]
    });
    fs::write(&v4_file, serde_json::to_string(&v4_json).unwrap()).unwrap();
    let res4 = journal.restore_snapshot(&v4_file, &[]);
    assert!(res4.is_err());
    match res4.unwrap_err() {
        TweakError::Journal(msg) => assert!(msg.contains("Invalid configuration snapshot version")),
        other => panic!("Expected Journal error, got: {:?}", other),
    }
}

#[test]
fn test_legacy_snapshot_v2_selective_restore_rejected() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    let v2_file = snap_dir.join("snapshot_v2.json");
    let v2_json = json!({
        "Version": 2,
        "CreatedAt": "2026-11-06T00:00:00Z",
        "Status": "Completed",
        "Options": ["safe", "telemetry"]
    });
    fs::write(&v2_file, serde_json::to_string(&v2_json).unwrap()).unwrap();

    // Selective restore on v2 should be rejected
    let res = journal.restore_snapshot(&v2_file, &["safe".to_string()]);
    assert!(res.is_err());
    match res.unwrap_err() {
        TweakError::Journal(msg) => {
            assert!(msg.contains("Legacy snapshots support full restoration only"))
        }
        other => panic!(
            "Expected Journal error for v2 selective restore, got: {:?}",
            other
        ),
    }
}

#[test]
fn test_restore_nonexistent_file_returns_io_error() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    let non_existent = snap_dir.join("snapshot_ghost_file.json");
    let res = journal.restore_snapshot(&non_existent, &[]);
    assert!(res.is_err());
    match res.unwrap_err() {
        TweakError::Io(_) => {} // Expected file not found IO error
        other => panic!("Expected TweakError::Io, got: {:?}", other),
    }
}

#[test]
fn test_restore_fails_when_transaction_is_active() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    let snap_path = journal.start_snapshot(&["safe".to_string()]).unwrap();

    // Restoring while snapshot is active must be rejected
    let res = journal.restore_snapshot(&snap_path, &[]);
    assert!(res.is_err());
    match res.unwrap_err() {
        TweakError::Journal(msg) => {
            assert!(msg.contains("Finish the active transaction before restoring"))
        }
        other => panic!("Expected Journal error, got: {:?}", other),
    }

    let _ = journal.complete_snapshot("Completed", &[]);
}

#[test]
fn test_revert_gracefully_tolerates_corrupted_files_in_directory() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    // Drop multiple corrupted/malformed snapshots in the journal directory
    let corrupt1 = snap_dir.join("snapshot_20261106_000000_bad1.json");
    fs::write(&corrupt1, b"corrupted garbage content").unwrap();

    let corrupt2 = snap_dir.join("snapshot_20261106_000001_bad2.json");
    fs::write(&corrupt2, b"{\"Version\": 999}").unwrap();

    let corrupt3 = snap_dir.join("snapshot_20261106_000002_bad3.json");
    fs::write(&corrupt3, b"").unwrap();

    // Attempting revert when only corrupted files exist must fail gracefully without panic
    let res = journal.revert(&["safe".to_string()]);
    assert!(
        res.is_err(),
        "Revert must return Err when no valid journal exists"
    );
    match res.unwrap_err() {
        TweakError::Journal(msg) => {
            assert!(msg.contains("No unrestored journal found for: safe"));
        }
        other => panic!("Expected Journal error, got: {:?}", other),
    }
}

#[test]
fn test_snapshot_optional_fields_serde_resilience() {
    // Test that Snapshot deserializes cleanly even when optional containers are omitted
    let minimal_json = r#"{
        "Version": 3,
        "CreatedAt": "2026-11-06T12:00:00Z",
        "Status": "Completed",
        "Options": ["safe", "telemetry"]
    }"#;

    let snap: Snapshot = serde_json::from_str(minimal_json).unwrap();
    assert_eq!(snap.version, 3);
    assert_eq!(snap.status, "Completed");
    assert_eq!(snap.options, vec!["safe", "telemetry"]);
    assert!(snap.registry.is_empty());
    assert!(snap.services.is_empty());
    assert!(snap.dns.is_empty());
    assert!(snap.doh.is_empty());
    assert!(snap.bcd.is_empty());
    assert!(snap.file_moves.is_empty());
    assert!(snap.power.is_none());
    assert!(snap.restored_keys.is_empty());
    assert!(snap.notes.is_empty());
}

#[test]
fn test_snapshot_rejects_parent_dir_in_file_moves() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    for (src, dst) in [
        (
            "C:\\Users\\Alice\\Startup\\..\\Desktop\\evil.lnk",
            "C:\\Users\\Alice\\Startup\\evil.lnk.disabled",
        ),
        (
            "C:\\Users\\Alice\\Startup\\ok.lnk",
            "C:\\Users\\Alice\\Startup\\..\\Desktop\\ok.lnk.disabled",
        ),
    ] {
        let mut snap = Snapshot {
            version: 3,
            created_at: "2026-11-17T00:00:00Z".to_string(),
            status: "Completed".to_string(),
            options: vec!["startup_item:evil".to_string()],
            ..Default::default()
        };
        snap.file_moves.insert(
            src.to_string(),
            win_tweak_core::models::FileMoveSnapshotEntry {
                source: src.to_string(),
                destination: dst.to_string(),
                owners: vec!["startup_item:evil".to_string()],
            },
        );
        let snap_path = snap_dir.join("snapshot_traversal_filemove.json");
        fs::write(&snap_path, serde_json::to_string(&snap).unwrap()).unwrap();
        let res = journal.restore_snapshot(&snap_path, &[]);
        assert!(res.is_err(), "ParentDir in file_moves must be rejected");
        assert!(res.unwrap_err().to_string().contains("Invalid file move"));
    }
}

#[test]
fn dry_run_restore_does_not_write_snapshot_or_create_a_lock() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    journal.set_dry_run(true);
    let path = snap_dir.join("snapshot_preview.json");
    let mut snapshot = Snapshot {
        status: "Completed".into(),
        options: vec!["preview".into()],
        ..Default::default()
    };
    snapshot.registry.insert(
        r"hkcu:\software\microsoft\windows\currentversion\run_disabled|wintweaktest_dryrunpreview"
            .to_string(),
        win_tweak_core::models::RegistrySnapshotEntry {
            path: r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled".to_string(),
            name: "WinTweakTest_DryRunPreview".to_string(),
            key_existed: true,
            exists: false,
            kind: None,
            value: None,
            owners: vec!["preview".into()],
        },
    );
    let original = serde_json::to_vec(&snapshot).unwrap();
    fs::write(&path, &original).unwrap();
    journal.restore_snapshot(&path, &[]).unwrap();
    assert_eq!(journal.revert(&[]).unwrap(), 1);
    assert_eq!(fs::read(path).unwrap(), original);
    assert!(!snap_dir.join(".journal.lock").exists());
}

#[test]
fn failed_completion_keeps_transaction_locked_and_retryable() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let second = Journal::new(Some(snap_dir)).unwrap();
    let path = journal.start_snapshot(&["retry".into()]).unwrap();
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(journal
        .complete_snapshot("Completed", &["done".into()])
        .is_err());
    assert!(journal.is_active());
    assert!(second.start_snapshot(&["other".into()]).is_err());
    drop(reader);
    journal
        .complete_snapshot("Completed", &["done".into()])
        .unwrap();
    assert!(!journal.is_active());
    let saved = Journal::read_json_snapshot(&path).unwrap();
    assert_eq!(saved.notes, ["done"]);
    assert_eq!(saved.status, "Completed");
}

#[test]
fn failed_wal_capture_is_not_committed_and_requires_a_fresh_transaction() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::LockFile;

    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let path = journal.start_snapshot(&["retry".into()]).unwrap();
    let wal_path = std::path::PathBuf::from(format!("{}.wal", path.display()));
    journal.set_current_key(Some("retry".into()));
    let source = tmp.path().join("fixture.lnk");
    let destination = tmp.path().join("fixture.lnk.disabled");
    let src = source.to_str().unwrap();
    let dst = destination.to_str().unwrap();

    let locker = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(1 | 2 | 4)
        .open(&wal_path)
        .unwrap();
    unsafe {
        LockFile(HANDLE(locker.as_raw_handle()), 0, 0, u32::MAX, u32::MAX).unwrap();
    }

    assert!(journal.record_file_move(src, dst).is_err());
    assert!(journal.record_file_move(src, dst).is_err());
    drop(locker);
    assert!(journal.record_file_move(src, dst).is_err());
    assert!(journal.complete_snapshot("Completed", &[]).is_err());
    journal.abort_snapshot();
    assert!(Journal::read_json_snapshot(&path)
        .unwrap()
        .file_moves
        .is_empty());

    let fresh = journal.start_snapshot(&["retry".into()]).unwrap();
    journal.set_current_key(Some("retry".into()));
    journal.record_file_move(src, dst).unwrap();
    assert!(Journal::read_json_snapshot(&fresh)
        .unwrap()
        .file_moves
        .contains_key(src));
    journal.complete_snapshot("Completed", &[]).unwrap();
}

#[test]
fn test_wal_crash_recovery_with_truncated_trailing_line() {
    use std::io::Write;
    use win_tweak_core::registry::{reg_get_raw, reg_remove_value, reg_set_raw};

    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val1_name = "WinTweakTest_WalCrash1";
    let val2_name = "WinTweakTest_WalCrash2";
    let _ = reg_remove_value(test_key, val1_name);
    let _ = reg_remove_value(test_key, val2_name);

    reg_set_raw(test_key, val1_name, &json!(10u32), "DWord").unwrap();
    reg_set_raw(test_key, val2_name, &json!("orig"), "String").unwrap();

    let snap_path = {
        let journal = Journal::new(Some(snap_dir.clone())).unwrap();
        let path = journal
            .start_snapshot(&["opt_a".to_string(), "opt_b".to_string()])
            .unwrap();
        journal.set_current_key(Some("opt_a".to_string()));
        journal
            .set_reg(test_key, val1_name, &json!(99u32), "DWord")
            .unwrap();

        journal.set_current_key(Some("opt_b".to_string()));
        // Second owner claims val1_name and also mutates val2_name
        journal
            .set_reg(test_key, val1_name, &json!(100u32), "DWord")
            .unwrap();
        journal
            .set_reg(test_key, val2_name, &json!("mutated"), "String")
            .unwrap();

        // Drop journal without calling complete_snapshot to simulate abrupt crash
        path
    };

    let wal_path = std::path::PathBuf::from(format!("{}.wal", snap_path.display()));
    assert!(
        wal_path.exists(),
        "WAL sidecar must exist after mid-batch crash"
    );

    // Simulate a partial trailing line written right as power failed (no trailing newline)
    {
        let mut wal_file = fs::OpenOptions::new().append(true).open(&wal_path).unwrap();
        wal_file
            .write_all(br#"{"op":"Registry","id":"hkcu:\software\truncated","entry":{"Path":"HKCU:\Software"#)
            .unwrap();
        wal_file.flush().unwrap();
    }

    // Replaying via read_json_snapshot must recover both committed entries and ignore the truncated tail
    let recovered = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(recovered.status, "InProgress");
    assert_eq!(recovered.registry.len(), 2);
    let entry1 = recovered
        .find_registry_entry(test_key, val1_name)
        .expect("CrashVal1 must be recovered from WAL");
    assert_eq!(entry1.value, Some(json!(10u32)));
    assert_eq!(entry1.owners, vec!["opt_a", "opt_b"]);
    let entry2 = recovered
        .find_registry_entry(test_key, val2_name)
        .expect("CrashVal2 must be recovered from WAL");
    assert_eq!(entry2.value, Some(json!("orig")));
    assert_eq!(entry2.owners, vec!["opt_b"]);

    // Reverting on next launch must restore all committed entries and clean up the WAL sidecar
    let recovery_journal = Journal::new(Some(snap_dir)).unwrap();
    let restored_count = recovery_journal.revert(&[]).unwrap();
    assert_eq!(restored_count, 2);

    let (_, val1) = reg_get_raw(test_key, val1_name).unwrap().unwrap();
    assert_eq!(val1, json!(10u32));
    let (_, val2) = reg_get_raw(test_key, val2_name).unwrap().unwrap();
    assert_eq!(val2, json!("orig"));
    assert!(
        !wal_path.exists(),
        "Leftover WAL sidecar must be deleted after restore"
    );

    let final_snap = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(final_snap.status, "Restored");

    let _ = reg_remove_value(test_key, val1_name);
    let _ = reg_remove_value(test_key, val2_name);
}

#[test]
fn test_completed_snapshot_is_valid_v3_with_no_wal_or_tmp_leftovers() {
    use win_tweak_core::registry::reg_remove_value;

    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val1_name = "WinTweakTest_WalClean1";
    let val2_name = "WinTweakTest_WalClean2";
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    let snap_path = journal.start_snapshot(&["clean_opt".to_string()]).unwrap();
    journal.set_current_key(Some("clean_opt".to_string()));
    journal
        .set_reg(test_key, val1_name, &json!(1u32), "DWord")
        .unwrap();
    journal
        .set_reg(test_key, val2_name, &json!(2u32), "DWord")
        .unwrap();
    journal.set_current_key(None);
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Verify clean JSON Schema v3 file on disk with zero .wal or .tmp files remaining
    let raw = fs::read_to_string(&snap_path).unwrap();
    let parsed: Snapshot = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed.version, 3);
    assert_eq!(parsed.status, "Completed");
    assert_eq!(parsed.registry.len(), 2);

    for entry in fs::read_dir(&snap_dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().to_string();
        assert!(
            !name.ends_with(".wal") && !name.ends_with(".tmp"),
            "Unexpected leftover sidecar/temp file after completion: {}",
            name
        );
    }

    let _ = journal.revert(&[]);
    let _ = reg_remove_value(test_key, val1_name);
    let _ = reg_remove_value(test_key, val2_name);
}

#[test]
fn malformed_registry_baselines_are_rejected_before_restore() {
    use win_tweak_core::models::RegistrySnapshotEntry;
    for (kind, value) in [
        ("DWord", json!(4294967296u64)),
        ("Binary", json!([256])),
        ("MultiString", json!(["ok", 7])),
    ] {
        let mut snapshot = Snapshot::default();
        snapshot.registry.insert(
            "invalid".into(),
            RegistrySnapshotEntry {
                path: r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled".into(),
                name: "WinTweakTest_InvalidBaseline".into(),
                key_existed: true,
                exists: true,
                kind: Some(kind.into()),
                value: Some(value),
                owners: vec![],
            },
        );
        assert!(Journal::validate_snapshot_for_restore(&snapshot, &[]).is_err());
    }
}

#[test]
fn unsupported_reg_none_baseline_aborts_set_and_remove_without_mutation() {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use win_tweak_core::error::TweakError;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_NONE,
        REG_OPTION_NON_VOLATILE, REG_VALUE_TYPE,
    };

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    struct DisposableRegKey {
        subpath: String,
    }
    impl Drop for DisposableRegKey {
        fn drop(&mut self) {
            let sub_w = wide(&self.subpath);
            unsafe {
                let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(sub_w.as_ptr()));
            }
        }
    }

    let subpath = format!(
        "Software\\WinTweakTest_UnsupportedBaseline_{}",
        std::process::id()
    );
    let _cleanup = DisposableRegKey {
        subpath: subpath.clone(),
    };
    let full_path = format!("HKCU:\\{}", subpath);
    let val_name = "UnsupportedRegNone";
    let original_bytes: [u8; 4] = [0xDE, 0xAD, 0xBE, 0xEF];

    // Create disposable HKCU key and seed a REG_NONE value directly via Win32.
    {
        let sub_w = wide(&subpath);
        let val_w = wide(val_name);
        let mut hkey = HKEY::default();
        let err = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
        };
        assert_eq!(err, ERROR_SUCCESS);
        let set_err = unsafe {
            RegSetValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                0,
                REG_NONE,
                Some(&original_bytes),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        assert_eq!(set_err, ERROR_SUCCESS);
    }

    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let snap_path = journal.start_snapshot(&["reg_none_test".into()]).unwrap();
    let wal_path = std::path::PathBuf::from(format!("{}.wal", snap_path.display()));
    journal.set_current_key(Some("reg_none_test".into()));

    // Both set_reg and remove_reg_value must reject the unsupported REG_NONE baseline.
    let set_err = journal
        .set_reg(&full_path, val_name, &json!(1u32), "DWord")
        .unwrap_err();
    assert!(matches!(set_err, TweakError::Registry(_)));

    let remove_err = journal.remove_reg_value(&full_path, val_name).unwrap_err();
    assert!(matches!(remove_err, TweakError::Registry(_)));

    // WAL must remain empty.
    let wal_contents = fs::read_to_string(&wal_path).unwrap();
    assert!(wal_contents.trim().is_empty());

    // Original REG_NONE value and bytes must still be intact in the disposable key.
    {
        let sub_w = wide(&subpath);
        let val_w = wide(val_name);
        let mut hkey = HKEY::default();
        let open_err = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        assert_eq!(open_err, ERROR_SUCCESS);

        let mut raw_type = REG_VALUE_TYPE::default();
        let mut buf = [0u8; 16];
        let mut len = buf.len() as u32;
        let query_err = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut raw_type),
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        assert_eq!(query_err, ERROR_SUCCESS);
        assert_eq!(raw_type, REG_NONE);
        assert_eq!(&buf[..len as usize], &original_bytes);
    }
}

#[test]
fn failed_apply_completion_aborts_transaction_and_preserves_wal_for_restore() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use win_tweak_core::journal::JournalLock;
    use win_tweak_core::operations::invoke_tweak_batch_with_applier;

    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let startup_dir = tmp.path().join("Startup");
    fs::create_dir_all(&startup_dir).unwrap();

    let src = startup_dir.join("ApplyDemo.lnk");
    let dst = startup_dir.join("ApplyDemo.lnk.disabled");
    fs::write(&src, b"apply demo payload").unwrap();

    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    let mut snap_path: Option<PathBuf> = None;
    let mut reader_lock: Option<fs::File> = None;
    let keys = ["startup".into(), "storage_latency".into()];
    let res = invoke_tweak_batch_with_applier(&keys, false, &journal, |def, j| {
        if def.key == "storage_latency" {
            return Err(TweakError::Journal(
                "injected failure before capture".into(),
            ));
        }
        j.record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())?;
        fs::rename(&src, &dst).unwrap();
        let path = j.active_snapshot_path().expect("active snapshot path");
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        snap_path = Some(path);
        reader_lock = Some(reader);
        Ok(())
    });

    assert!(
        res.is_err(),
        "apply must propagate complete_snapshot error when snapshot file is locked"
    );
    assert!(
        !journal.is_active(),
        "journal must not remain active after failed apply completion"
    );
    assert!(
        JournalLock::acquire(&snap_dir).is_ok(),
        ".journal.lock must be free after failed apply completion"
    );

    let snap_path = snap_path.expect("snapshot path recorded");
    let wal_path = PathBuf::from(format!("{}.wal", snap_path.display()));
    assert!(
        wal_path.exists(),
        "WAL sidecar must remain on disk so rollback can replay baselines"
    );
    assert!(!src.exists() && dst.exists());

    drop(reader_lock);

    let replayed = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(replayed.status, "InProgress");
    assert_eq!(replayed.file_moves.len(), 1);

    let err = journal
        .restore_snapshot_with_startup_dir(&snap_path, &["storage_latency".into()], &startup_dir)
        .expect_err("ownerless key must not be restored from an interrupted batch");
    assert!(err.to_string().contains("storage_latency"));
    assert!(!src.exists() && dst.exists());
    assert!(wal_path.exists());

    journal
        .restore_snapshot_with_startup_dir(&snap_path, &[], &startup_dir)
        .unwrap();
    assert!(src.exists() && !dst.exists());
    assert_eq!(fs::read(&src).unwrap(), b"apply demo payload");
    assert!(!wal_path.exists());
    assert_eq!(
        Journal::read_json_snapshot(&snap_path).unwrap().status,
        "Restored"
    );
}

#[test]
fn abort_snapshot_guard_releases_lock_and_preserves_wal_for_restore() {
    use std::path::PathBuf;
    use win_tweak_core::journal::{JournalLock, SnapshotAbortGuard};

    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let startup_dir = tmp.path().join("Startup");
    fs::create_dir_all(&startup_dir).unwrap();

    let src = startup_dir.join("GuardDemo.lnk");
    let dst = startup_dir.join("GuardDemo.lnk.disabled");
    fs::write(&src, b"guard demo payload").unwrap();

    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let snap_path = {
        let path = journal.start_snapshot(&["startup".into()]).unwrap();
        let _guard = SnapshotAbortGuard::new(&journal);
        journal.set_current_key(Some("startup".into()));
        journal
            .record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())
            .unwrap();
        fs::rename(&src, &dst).unwrap();
        path
    };

    assert!(
        !journal.is_active(),
        "dropping armed SnapshotAbortGuard must clear active snapshot"
    );
    assert!(
        JournalLock::acquire(&snap_dir).is_ok(),
        "dropping armed SnapshotAbortGuard must release .journal.lock"
    );

    let wal_path = PathBuf::from(format!("{}.wal", snap_path.display()));
    assert!(wal_path.exists(), "WAL sidecar must remain on disk");

    journal
        .restore_snapshot_with_startup_dir(&snap_path, &[], &startup_dir)
        .unwrap();
    assert!(src.exists() && !dst.exists());
    assert_eq!(fs::read(&src).unwrap(), b"guard demo payload");
    assert!(!wal_path.exists());
}

#[test]
fn snapshot_list_distinguishes_ownerless_full_restore_from_an_empty_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let snaps = journal.snapshot_dir();
    let original = tmp.path().join("fixture.lnk");
    let moved = tmp.path().join("fixture.lnk.disabled");
    let mut snapshot = win_tweak_core::models::Snapshot {
        version: 3,
        status: "Completed".to_string(),
        ..Default::default()
    };
    snapshot.file_moves.insert(
        original.to_string_lossy().into_owned(),
        win_tweak_core::models::FileMoveSnapshotEntry {
            source: original.to_string_lossy().into_owned(),
            destination: moved.to_string_lossy().into_owned(),
            owners: Vec::new(),
        },
    );
    let save = |name, value: &win_tweak_core::models::Snapshot| {
        std::fs::write(snaps.join(name), serde_json::to_vec(value).unwrap()).unwrap();
    };
    save("snapshot_000_pending.json", &snapshot);
    snapshot.status = "PartiallyRestored".to_string();
    snapshot.ownerless_reversible_restored = true;
    save("snapshot_005_durable_marker.json", &snapshot);
    snapshot.ownerless_reversible_restored = false;
    snapshot.status = "Restored".to_string();
    save("snapshot_001_restored.json", &snapshot);
    snapshot.status = "Completed".to_string();
    snapshot.file_moves.clear();
    save("snapshot_002_empty.json", &snapshot);
    std::fs::write(snaps.join("snapshot_003_corrupt.json"), b"{ broken").unwrap();
    snapshot.appx.insert(
        "fixture".to_string(),
        win_tweak_core::models::AppxSnapshotEntry {
            package_name: "fixture".to_string(),
            package_family_name: "fixture".to_string(),
            is_provisioned: true,
            manifest_path: None,
            owners: Vec::new(),
        },
    );
    save("snapshot_004_provisioned.json", &snapshot);

    let list = journal.list_snapshots().unwrap();
    assert_eq!(list.len(), 6);
    assert!(list.iter().all(|entry| entry.pending_keys.is_empty()));
    for entry in list {
        let expected = entry.filename == "snapshot_000_pending.json";
        assert_eq!(entry.has_pending_ownerless, expected);
        assert_eq!(entry.can_restore_full(), expected);
    }
}

#[test]
fn selective_restore_leaves_ownerless_baseline_pending_for_full_revert() {
    use win_tweak_core::journal::SnapshotAbortGuard;

    let tmp = tempdir().unwrap();
    let startup_dir = tmp.path().join("Startup");
    fs::create_dir_all(&startup_dir).unwrap();
    let owned = startup_dir.join("Owned.lnk");
    let ownerless = startup_dir.join("Ownerless.lnk");
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let keys = ["startup".into()];
    let path = journal.start_snapshot(&keys).unwrap();
    let guard = SnapshotAbortGuard::new(&journal);

    journal.set_current_key(Some("startup".into()));
    for source in [&owned, &ownerless] {
        let target = source.with_extension("lnk.disabled");
        fs::write(source, b"startup payload").unwrap();
        journal
            .record_file_move(source.to_str().unwrap(), target.to_str().unwrap())
            .unwrap();
        fs::rename(source, target).unwrap();
        journal.set_current_key(None);
    }
    drop(guard);

    journal
        .restore_snapshot_with_startup_dir(&path, &keys, &startup_dir)
        .unwrap();
    assert!(owned.exists());
    assert!(!ownerless.exists());
    assert_eq!(
        Journal::read_json_snapshot(&path).unwrap().status,
        "PartiallyRestored"
    );

    assert_eq!(
        journal.revert_with_startup_dir(&[], &startup_dir).unwrap(),
        1
    );
    assert_eq!(fs::read(ownerless).unwrap(), b"startup payload");
    assert_eq!(
        Journal::read_json_snapshot(&path).unwrap().status,
        "Restored"
    );
}
