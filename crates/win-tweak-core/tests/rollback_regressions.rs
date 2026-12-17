use std::fs;
use tempfile::tempdir;
use win_tweak_core::{
    error::TweakError,
    journal::Journal,
    models::{canonical_registry_id, RegistrySnapshotEntry, Snapshot},
    operations::invoke_tweak_batch_with_applier,
};

fn fixture() -> (tempfile::TempDir, Journal, std::path::PathBuf) {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    let p = j.start_snapshot(&["startup".into()]).unwrap();
    j.set_current_key(Some("startup".into()));
    j.record_file_move(
        t.path().join("demo.lnk").to_str().unwrap(),
        t.path().join("demo.lnk.disabled").to_str().unwrap(),
    )
    .unwrap();
    j.complete_snapshot("Completed", &[]).unwrap();
    (t, j, p)
}

#[test]
fn restores_existing_file() {
    let (t, j, p) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();
    j.restore_snapshot_with_startup_dir(&p, &[], t.path())
        .unwrap();
    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"sample");
}

#[test]
fn missing_both_files_should_fail() {
    let (t, j, p) = fixture();
    let result = j.restore_snapshot_with_startup_dir(&p, &[], t.path());
    let s = Journal::read_json_snapshot(&p).unwrap();
    println!(
        "result={result:?}, status={}, restored={:?}",
        s.status, s.restored_keys
    );
    assert!(result.is_err() && s.restored_keys.is_empty());
}

#[test]
fn reject_key_outside_snapshot() {
    let (t, j, p) = fixture();
    let result = j.restore_snapshot_with_startup_dir(&p, &["telemetry".into()], t.path());
    let s = Journal::read_json_snapshot(&p).unwrap();
    println!(
        "result={result:?}, status={}, options={:?}, restored={:?}",
        s.status, s.options, s.restored_keys
    );
    assert!(result.is_err() && s.restored_keys.is_empty());
}

#[test]
fn skipped_should_not_count_as_restored() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    let r = invoke_tweak_batch_with_applier(
        &["startup".into(), "stickykeys".into()],
        false,
        &j,
        |_, _| Err(TweakError::AccessDenied),
    )
    .unwrap();
    assert_eq!(r.skipped_count(), 1);
    assert!(r.rollback_applied_keys().is_empty());
    assert!(j.list_snapshots().unwrap()[0].pending_keys.is_empty());
    let count = j.revert(&["stickykeys".into()]);
    println!("skipped stickykeys, revert={count:?}");
    assert!(!matches!(count, Ok(n) if n>0));
}

#[test]
fn failed_after_file_move_should_allow_undo() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    let src = t.path().join("demo.lnk");
    let dst = t.path().join("demo.lnk.disabled");
    fs::write(&src, b"demo").unwrap();
    let r = invoke_tweak_batch_with_applier(&["startup".into()], false, &j, |_, j| {
        j.record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())?;
        fs::rename(&src, &dst).unwrap();
        Err(TweakError::AccessDenied)
    })
    .unwrap();
    let undo = r.rollback_applied_keys();
    println!("undo={undo:?}, moved={}", dst.exists());
    j.restore_snapshot_with_startup_dir(r.snapshot_path.as_ref().unwrap(), &undo, t.path())
        .unwrap();
    assert!(src.exists());
    assert!(undo.contains(&"startup".to_string()));
}

#[test]
fn simulated_success_is_not_verified() {
    let j = Journal::new_dry_run();
    let r = invoke_tweak_batch_with_applier(&["startup".into()], false, &j, |_, _| Ok(())).unwrap();
    println!("{} verified_count={}", r.message, r.verified_count);
    assert_eq!(r.verified_count, 0);
    assert!(!r.results[0].verified);
    assert!(r.snapshot_path.is_none());
}

#[test]
fn invalid_mixed_selection_does_not_move_files_or_modify_snapshot() {
    let (t, j, p) = fixture();
    let before = fs::read(&p).unwrap();
    let backup = t.path().join("demo.lnk.disabled");
    fs::write(&backup, b"demo").unwrap();
    assert!(j
        .restore_snapshot_with_startup_dir(&p, &["startup".into(), "telemetry".into()], t.path())
        .is_err());
    assert!(backup.exists());
    assert_eq!(fs::read(&p).unwrap(), before);
}

#[test]
fn original_already_present_is_preserved_and_cannot_be_counted_twice() {
    let (t, j, p) = fixture();
    let original = t.path().join("demo.lnk");
    fs::write(&original, b"original").unwrap();
    let keys = ["startup".into()];
    j.restore_snapshot_with_startup_dir(&p, &keys, t.path())
        .unwrap();
    assert_eq!(fs::read(&original).unwrap(), b"original");
    assert!(j
        .restore_snapshot_with_startup_dir(&p, &keys, t.path())
        .is_err());
}

#[test]
fn empty_failure_does_not_block_prior_full_rollback() {
    let (t, j, p) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"demo").unwrap();
    let older = j.snapshot_dir().join("snapshot_000_old.json");
    fs::rename(p, &older).unwrap();
    let failed = invoke_tweak_batch_with_applier(&["stickykeys".into()], false, &j, |_, _| {
        Err(TweakError::AccessDenied)
    })
    .unwrap();
    assert!(!failed.success);
    assert_eq!(j.revert_with_startup_dir(&[], t.path()).unwrap(), 1);
    assert!(t.path().join("demo.lnk").exists());
}

#[test]
fn failed_full_restore_of_empty_options_snapshot_is_not_marked_restored() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    let p = j.start_snapshot(&[]).unwrap();
    j.record_file_move(
        t.path().join("demo.lnk").to_str().unwrap(),
        t.path().join("demo.lnk.disabled").to_str().unwrap(),
    )
    .unwrap();
    j.complete_snapshot("Completed", &[]).unwrap();

    // Neither file exists, so full restore must fail and must NOT mark the snapshot Restored.
    let result = j.restore_snapshot_with_startup_dir(&p, &[], t.path());
    assert!(result.is_err());

    let snap = Journal::read_json_snapshot(&p).unwrap();
    assert_eq!(snap.status, "Completed");
    assert!(snap.restored_keys.is_empty());

    // Once the disabled file is present, a subsequent full restore succeeds and marks Restored.
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();
    j.restore_snapshot_with_startup_dir(&p, &[], t.path())
        .unwrap();
    let restored_snap = Journal::read_json_snapshot(&p).unwrap();
    assert_eq!(restored_snap.status, "Restored");
    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"sample");
}

#[test]
fn selective_restore_of_empty_options_snapshot_is_not_marked_restored() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    let p = j.start_snapshot(&[]).unwrap();
    j.record_file_move(
        t.path().join("demo.lnk").to_str().unwrap(),
        t.path().join("demo.lnk.disabled").to_str().unwrap(),
    )
    .unwrap();
    j.complete_snapshot("Completed", &[]).unwrap();

    let backup = t.path().join("demo.lnk.disabled");
    fs::write(&backup, b"sample").unwrap();

    let result = j.restore_snapshot_with_startup_dir(&p, &["startup".into()], t.path());
    assert!(result.is_err());
    assert!(backup.exists());
    assert!(!t.path().join("demo.lnk").exists());

    let snap = Journal::read_json_snapshot(&p).unwrap();
    assert_eq!(snap.status, "Completed");
    assert!(snap.restored_keys.is_empty());
}

#[test]
fn selective_restore_blocked_by_newer_unowned_entry() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();

    let reg_path = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let reg_name = "WinTweakTest_UnownedOverlap";
    let reg_id = canonical_registry_id(reg_path, reg_name);

    let mut older = Snapshot {
        version: 3,
        status: "Completed".to_string(),
        options: vec!["startup".to_string()],
        ..Default::default()
    };
    older.registry.insert(
        reg_id.clone(),
        RegistrySnapshotEntry {
            path: reg_path.to_string(),
            name: reg_name.to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(serde_json::json!(1)),
            owners: vec!["startup".to_string()],
        },
    );

    let mut newer = Snapshot {
        version: 3,
        status: "Completed".to_string(),
        options: vec![],
        ..Default::default()
    };
    newer.registry.insert(
        reg_id,
        RegistrySnapshotEntry {
            path: reg_path.to_string(),
            name: reg_name.to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(serde_json::json!(2)),
            owners: vec![],
        },
    );

    let older_path = j.snapshot_dir().join("snapshot_20260101_000001.json");
    let newer_path = j.snapshot_dir().join("snapshot_20260101_000002.json");
    fs::write(&older_path, serde_json::to_string_pretty(&older).unwrap()).unwrap();
    fs::write(&newer_path, serde_json::to_string_pretty(&newer).unwrap()).unwrap();

    let err = j
        .restore_snapshot(&older_path, &["startup".to_string()])
        .unwrap_err();
    match err {
        TweakError::Journal(msg) => {
            assert!(
                msg.contains("Restore newer dependent options first")
                    && msg.contains("snapshot_20260101_000002.json"),
                "Expected overlap error referencing newer snapshot, got: {msg}"
            );
        }
        other => panic!("Expected TweakError::Journal, got: {other:?}"),
    }
}
