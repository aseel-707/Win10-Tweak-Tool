use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use tempfile::tempdir;
use win_tweak_core::{
    error::TweakError,
    journal::Journal,
    models::Snapshot,
    operations::invoke_tweak_batch_with_applier,
    startup::{set_startup_program_state_with_dir, StartupProgram},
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
fn irreversible_only_batch_has_empty_options_notes_key_and_does_not_block_older_restore() {
    let (t, j, older_path) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"demo").unwrap();
    let older = j.snapshot_dir().join("snapshot_000_old.json");
    fs::rename(older_path, &older).unwrap();

    let res =
        invoke_tweak_batch_with_applier(&["cleanup".into()], false, &j, |_, _| Ok(())).unwrap();
    assert!(res.success);
    let snap_path = res.snapshot_path.as_ref().unwrap();
    let snap = Journal::read_json_snapshot(snap_path).unwrap();
    assert!(
        snap.options.is_empty(),
        "Zero-baseline irreversible batch must produce empty options, got {:?}",
        snap.options
    );
    assert!(
        snap.notes.iter().any(|n| n.contains("cleanup")),
        "Zero-baseline irreversible key must be recorded in snapshot notes, got {:?}",
        snap.notes
    );

    // Direct full restore of the older snapshot must succeed without being blocked
    j.restore_snapshot_with_startup_dir(&older, &[], t.path())
        .expect("Irreversible-only snapshot must not block direct full restore of older snapshot");
    assert!(t.path().join("demo.lnk").exists());

    // Reset and verify Journal::revert(&[]) restores only the older reversible key (count == 1)
    let (t2, j2, older_path2) = fixture();
    fs::write(t2.path().join("demo.lnk.disabled"), b"demo2").unwrap();
    let older2 = j2.snapshot_dir().join("snapshot_000_old.json");
    fs::rename(older_path2, &older2).unwrap();
    invoke_tweak_batch_with_applier(&["ramopt".into()], false, &j2, |_, _| Ok(())).unwrap();
    let reverted = j2.revert_with_startup_dir(&[], t2.path()).unwrap();
    assert_eq!(
        reverted, 1,
        "Irreversible-only snapshot must not increment restored_count"
    );
    assert!(t2.path().join("demo.lnk").exists());
}

#[test]
fn legacy_v3_snapshots_with_zero_baseline_options_do_not_block_or_inflate_count() {
    let (t, j, older_path) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"demo").unwrap();
    let older = j.snapshot_dir().join("snapshot_20250101_000000_old.json");
    fs::rename(older_path, &older).unwrap();

    // Write a legacy v3 irreversible-only snapshot directly to disk with cleanup in options
    let legacy_irrev = win_tweak_core::models::Snapshot {
        version: 3,
        status: "Completed".to_string(),
        options: vec!["cleanup".to_string()],
        ..Default::default()
    };
    let legacy_irrev_path = j
        .snapshot_dir()
        .join("snapshot_20260101_000000_legacy_irrev.json");
    fs::write(
        &legacy_irrev_path,
        serde_json::to_string_pretty(&legacy_irrev).unwrap(),
    )
    .unwrap();

    // revert(&[]) must ignore the zero-baseline legacy snapshot and restore only the older key
    let reverted = j.revert_with_startup_dir(&[], t.path()).unwrap();
    assert_eq!(reverted, 1);
    assert!(t.path().join("demo.lnk").exists());

    // Legacy v3 mixed snapshot: reverting only the baseline-owning key must transition to Restored
    let t2 = tempdir().unwrap();
    let j2 = Journal::new(Some(t2.path().join("journal"))).unwrap();
    let src = t2.path().join("mixed.lnk");
    let dst = t2.path().join("mixed.lnk.disabled");
    fs::write(&dst, b"mixed").unwrap();
    let mut legacy_mixed = win_tweak_core::models::Snapshot {
        version: 3,
        status: "Completed".to_string(),
        options: vec!["startup".to_string(), "cleanup".to_string()],
        ..Default::default()
    };
    legacy_mixed.file_moves.insert(
        "move1".to_string(),
        win_tweak_core::models::FileMoveSnapshotEntry {
            source: src.to_string_lossy().to_string(),
            destination: dst.to_string_lossy().to_string(),
            owners: vec!["startup".to_string()],
        },
    );
    let mixed_path = j2
        .snapshot_dir()
        .join("snapshot_20260102_000000_legacy_mixed.json");
    fs::write(
        &mixed_path,
        serde_json::to_string_pretty(&legacy_mixed).unwrap(),
    )
    .unwrap();

    let count = j2
        .revert_with_startup_dir(&["startup".to_string()], t2.path())
        .unwrap();
    assert_eq!(count, 1);
    assert!(src.exists());
    let updated = Journal::read_json_snapshot(&mixed_path).unwrap();
    assert_eq!(updated.status, "Restored");
}

#[test]
fn failed_irreversible_tweak_with_captured_baseline_exposes_partial_rollback_key() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    let src = t.path().join("irrev_partial.lnk");
    let dst = t.path().join("irrev_partial.lnk.disabled");
    fs::write(&src, b"partial").unwrap();

    let res = invoke_tweak_batch_with_applier(&["cleanup".into()], false, &j, |_, j| {
        j.record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())?;
        fs::rename(&src, &dst).unwrap();
        Err(TweakError::System("simulated mid-apply failure".into()))
    })
    .unwrap();

    assert!(!res.success);
    assert_eq!(res.partial_rollback_key.as_deref(), Some("cleanup"));
    let undo = res.rollback_applied_keys();
    assert_eq!(undo, vec!["cleanup".to_string()]);

    let snap_path = res.snapshot_path.as_ref().unwrap();
    j.restore_snapshot_with_startup_dir(snap_path, &undo, t.path())
        .unwrap();
    assert!(src.exists());
    let snap_after = Journal::read_json_snapshot(snap_path).unwrap();
    assert_eq!(snap_after.status, "Restored");
}

#[test]
fn debloat_and_provisioned_app_retain_options_when_appx_baseline_captured() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();

    let res = invoke_tweak_batch_with_applier(
        &["debloat".into(), "provisioned_app".into()],
        false,
        &j,
        |def, j| {
            if def.key == "debloat" {
                j.save_appx_original_state(
                    "Microsoft.BingNews_4.0.0.0_x64__8wekyb3d8bbwe",
                    "Microsoft.BingNews_8wekyb3d8bbwe",
                    false,
                    None,
                )?;
            } else if def.key == "provisioned_app" {
                j.save_appx_original_state(
                    "Microsoft.BingWeather_4.0.0.0_neutral_~_8wekyb3d8bbwe",
                    "Microsoft.BingWeather",
                    true,
                    None,
                )?;
            }
            Ok(())
        },
    )
    .unwrap();

    assert!(res.success);
    let snap = Journal::read_json_snapshot(res.snapshot_path.as_ref().unwrap()).unwrap();
    assert_eq!(
        snap.options,
        vec!["debloat".to_string(), "provisioned_app".to_string()]
    );
    assert!(snap.notes.is_empty());
}

#[test]
fn failed_standalone_startup_toggle_prunes_key_and_does_not_block_older_restore() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();

    let older_path = j
        .start_snapshot(&["startup_item:Demo".to_string()])
        .unwrap();
    j.set_current_key(Some("startup_item:Demo".to_string()));
    j.record_file_move(
        t.path().join("demo.lnk").to_str().unwrap(),
        t.path().join("demo.lnk.disabled").to_str().unwrap(),
    )
    .unwrap();
    j.complete_snapshot("Completed", &[]).unwrap();
    fs::write(t.path().join("demo.lnk.disabled"), b"demo").unwrap();

    let older = j.snapshot_dir().join("snapshot_20260101_000001.json");
    fs::rename(older_path, &older).unwrap();

    let unauthorized_item = StartupProgram {
        name: "Demo".to_string(),
        command: "demo.exe".to_string(),
        command_kind: "String".to_string(),
        location: "HKCU Run".to_string(),
        reg_path: r"HKCU:\Software\Unauthorized\Run".to_string(),
        enabled: true,
    };
    let err = set_startup_program_state_with_dir(&unauthorized_item, false, &j, t.path())
        .expect_err("Unauthorized Run key must fail before capturing any baseline");
    assert!(matches!(err, TweakError::Safety(_)));

    let summaries = j.list_snapshots().unwrap();
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].status, "CompletedWithErrors");
    assert!(summaries[0].options.is_empty());
    assert!(summaries[0].pending_keys.is_empty());

    let failed_snap = Journal::read_json_snapshot(&summaries[0].path).unwrap();
    assert!(failed_snap.registry.is_empty());
    assert!(failed_snap.file_moves.is_empty());

    j.restore_snapshot_with_startup_dir(&older, &[], t.path())
        .unwrap();
    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"demo");
    assert!(!t.path().join("demo.lnk.disabled").exists());
}

#[test]
fn partial_failure_startup_toggle_retains_key_and_stays_restorable() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();

    let older_path = j
        .start_snapshot(&["startup_item:Other".to_string()])
        .unwrap();
    j.set_current_key(Some("startup_item:Other".to_string()));
    j.record_file_move(
        t.path().join("other.lnk").to_str().unwrap(),
        t.path().join("other.lnk.disabled").to_str().unwrap(),
    )
    .unwrap();
    j.complete_snapshot("Completed", &[]).unwrap();
    fs::write(t.path().join("other.lnk.disabled"), b"other").unwrap();

    let older = j.snapshot_dir().join("snapshot_20260101_000001.json");
    fs::rename(older_path, &older).unwrap();

    let demo_src = t.path().join("demo.lnk");
    fs::write(&demo_src, b"demo").unwrap();

    // Hold FILE_SHARE_READ | FILE_SHARE_WRITE without FILE_SHARE_DELETE so canonicalize and
    // record_file_move succeed, but MoveFileExW fails with a sharing violation.
    let lock_handle = OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(&demo_src)
        .unwrap();

    let item = StartupProgram {
        name: "Demo".to_string(),
        command: demo_src.to_string_lossy().to_string(),
        command_kind: String::new(),
        location: "Startup Folder".to_string(),
        reg_path: demo_src.to_string_lossy().to_string(),
        enabled: true,
    };
    let res = set_startup_program_state_with_dir(&item, false, &j, t.path());
    drop(lock_handle);
    assert!(
        res.is_err(),
        "Locked startup file move must fail after recording baseline"
    );

    let summaries = j.list_snapshots().unwrap();
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].status, "CompletedWithErrors");
    assert_eq!(summaries[0].options, vec!["startup_item:Demo".to_string()]);
    let partial_snap = Journal::read_json_snapshot(&summaries[0].path).unwrap();
    assert_eq!(partial_snap.file_moves.len(), 1);

    // Partial failure captured a baseline, so it must NOT be exempt from overlap checks.
    let blocked = j
        .restore_snapshot_with_startup_dir(&older, &[], t.path())
        .unwrap_err()
        .to_string();
    assert!(
        blocked.contains("Restore newer snapshot first"),
        "Expected partial-failure snapshot to block older full restore, got: {blocked}"
    );

    // The partial-failure snapshot remains restorable and once restored unblocks older restores.
    assert_eq!(
        j.revert_with_startup_dir(&["startup_item:Demo".to_string()], t.path())
            .unwrap(),
        1
    );
    j.restore_snapshot_with_startup_dir(&older, &[], t.path())
        .unwrap();
    assert_eq!(fs::read(t.path().join("other.lnk")).unwrap(), b"other");
}

#[test]
fn historical_empty_error_snapshot_with_lingering_key_does_not_block_targeted_or_full_revert() {
    // 1. Targeted revert skips historical empty CompletedWithErrors snapshot without altering it.
    {
        let t = tempdir().unwrap();
        let j = Journal::new(Some(t.path().join("journal"))).unwrap();

        let older_path = j
            .start_snapshot(&["startup_item:Demo".to_string()])
            .unwrap();
        j.set_current_key(Some("startup_item:Demo".to_string()));
        j.record_file_move(
            t.path().join("demo.lnk").to_str().unwrap(),
            t.path().join("demo.lnk.disabled").to_str().unwrap(),
        )
        .unwrap();
        j.complete_snapshot("Completed", &[]).unwrap();
        fs::write(t.path().join("demo.lnk.disabled"), b"demo").unwrap();

        let older = j.snapshot_dir().join("snapshot_20260101_000001.json");
        fs::rename(older_path, &older).unwrap();

        let historical_path = j.snapshot_dir().join("snapshot_20260102_000001.json");
        let historical = Snapshot {
            version: 3,
            status: "CompletedWithErrors".to_string(),
            options: vec!["startup_item:Demo".to_string()],
            notes: vec!["Destination startup file already exists".to_string()],
            ..Snapshot::default()
        };
        fs::write(
            &historical_path,
            serde_json::to_string_pretty(&historical).unwrap(),
        )
        .unwrap();
        let historical_before = fs::read(&historical_path).unwrap();

        let restored = j
            .revert_with_startup_dir(&["startup_item:Demo".to_string()], t.path())
            .unwrap();
        assert_eq!(restored, 1);
        assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"demo");
        assert!(!t.path().join("demo.lnk.disabled").exists());
        assert_eq!(fs::read(&historical_path).unwrap(), historical_before);
    }

    // 2. Direct full restore of an older snapshot succeeds past a newer historical empty error snapshot.
    {
        let t = tempdir().unwrap();
        let j = Journal::new(Some(t.path().join("journal"))).unwrap();

        let older_path = j
            .start_snapshot(&["startup_item:Demo".to_string()])
            .unwrap();
        j.set_current_key(Some("startup_item:Demo".to_string()));
        j.record_file_move(
            t.path().join("demo.lnk").to_str().unwrap(),
            t.path().join("demo.lnk.disabled").to_str().unwrap(),
        )
        .unwrap();
        j.complete_snapshot("Completed", &[]).unwrap();
        fs::write(t.path().join("demo.lnk.disabled"), b"demo").unwrap();

        let older = j.snapshot_dir().join("snapshot_20260101_000001.json");
        fs::rename(older_path, &older).unwrap();

        let historical_path = j.snapshot_dir().join("snapshot_20260102_000001.json");
        let historical = Snapshot {
            version: 3,
            status: "CompletedWithErrors".to_string(),
            options: vec!["startup_item:Demo".to_string()],
            notes: vec!["Unauthorized Run key".to_string()],
            ..Snapshot::default()
        };
        fs::write(
            &historical_path,
            serde_json::to_string_pretty(&historical).unwrap(),
        )
        .unwrap();

        j.restore_snapshot_with_startup_dir(&older, &[], t.path())
            .unwrap();
        assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"demo");
        assert!(!t.path().join("demo.lnk.disabled").exists());
    }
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
    assert_eq!(diffs.len(), 2);
    assert_eq!(diffs[0].name, "NtfsMemoryUsage");
    assert_eq!(diffs[1].name, "DisableDeleteNotification");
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
