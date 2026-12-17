use std::fs;
use tempfile::tempdir;
use win_tweak_core::{
    error::TweakError, journal::Journal, operations::invoke_tweak_batch_with_applier,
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
fn storage_latency_is_reversible_and_trim_registry_is_allowlisted() {
    let def = win_tweak_core::catalog::find_tweak("storage_latency").unwrap();
    assert!(def.reversible);
    assert!(win_tweak_core::allowlist::is_allowed_registry_target(
        r"HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem",
        "NtfsMemoryUsage",
    ));
    assert!(win_tweak_core::allowlist::is_allowed_registry_target(
        r"HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem",
        "DisableDeleteNotification",
    ));

    let dry = Journal::new_dry_run();
    dry.set_current_key(Some("storage_latency".into()));
    (def.apply)(&dry).unwrap();
    let diffs = dry.get_recorded_diffs();
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].name, "NtfsMemoryUsage");
}

#[test]
fn storage_latency_batch_rollback_marks_snapshot_restored_and_unblocks_older_restore() {
    let (t, j, p) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"older").unwrap();
    let older = j.snapshot_dir().join("snapshot_000_old.json");
    fs::rename(p, &older).unwrap();

    let src = t.path().join("storage_latency.lnk");
    let dst = t.path().join("storage_latency.lnk.disabled");
    fs::write(&src, b"storage").unwrap();

    let batch = invoke_tweak_batch_with_applier(&["storage_latency".into()], false, &j, |_, j| {
        j.record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())?;
        fs::rename(&src, &dst).unwrap();
        Ok(())
    })
    .unwrap();

    assert!(batch.success);
    let undo = batch.rollback_applied_keys();
    assert_eq!(undo, vec!["storage_latency".to_string()]);

    let snap_path = batch.snapshot_path.as_ref().unwrap();
    j.restore_snapshot_with_startup_dir(snap_path, &undo, t.path())
        .unwrap();
    assert!(src.exists());

    let snap = Journal::read_json_snapshot(snap_path).unwrap();
    assert_eq!(snap.status, "Restored");
    assert_eq!(snap.restored_keys, vec!["storage_latency".to_string()]);

    assert_eq!(j.revert_with_startup_dir(&[], t.path()).unwrap(), 1);
    assert!(t.path().join("demo.lnk").exists());
}

#[test]
fn storage_latency_mid_tweak_fsutil_failure_rolls_back_and_unblocks_older_restore() {
    let (t, j, p) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"older").unwrap();
    let older = j.snapshot_dir().join("snapshot_000_old.json");
    fs::rename(p, &older).unwrap();

    let src = t.path().join("storage_latency_partial.lnk");
    let dst = t.path().join("storage_latency_partial.lnk.disabled");
    fs::write(&src, b"partial").unwrap();

    let batch = invoke_tweak_batch_with_applier(&["storage_latency".into()], false, &j, |_, j| {
        j.record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())?;
        fs::rename(&src, &dst).unwrap();
        Err(TweakError::System(
            "fsutil behavior set DisableDeleteNotify failed".to_string(),
        ))
    })
    .unwrap();

    assert!(!batch.success);
    let undo = batch.rollback_applied_keys();
    assert_eq!(undo, vec!["storage_latency".to_string()]);

    let snap_path = batch.snapshot_path.as_ref().unwrap();
    j.restore_snapshot_with_startup_dir(snap_path, &undo, t.path())
        .unwrap();
    assert!(src.exists());

    let snap = Journal::read_json_snapshot(snap_path).unwrap();
    assert_eq!(snap.status, "Restored");
    assert_eq!(snap.restored_keys, vec!["storage_latency".to_string()]);

    assert_eq!(j.revert_with_startup_dir(&[], t.path()).unwrap(), 1);
    assert!(t.path().join("demo.lnk").exists());
}
