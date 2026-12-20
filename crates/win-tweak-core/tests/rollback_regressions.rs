use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use tempfile::tempdir;
use win_tweak_core::{
    error::TweakError,
    journal::Journal,
    models::{canonical_registry_id, RegistrySnapshotEntry, Snapshot},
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

fn absent_dns_entry(alias: &str, owner: &str) -> win_tweak_core::models::DnsSnapshotEntry {
    win_tweak_core::models::DnsSnapshotEntry {
        interface_alias: alias.to_string(),
        interface_guid: "11111111-2222-3333-4444-555555555555".to_string(),
        address_family: "IPv4".to_string(),
        automatic: false,
        server_addresses: vec!["1.1.1.1".to_string()],
        owners: vec![owner.to_string()],
    }
}

fn file_move_entry(
    dir: &std::path::Path,
    filename: &str,
    owner: &str,
) -> win_tweak_core::models::FileMoveSnapshotEntry {
    win_tweak_core::models::FileMoveSnapshotEntry {
        source: dir.join(filename).to_string_lossy().to_string(),
        destination: dir
            .join(format!("{filename}.disabled"))
            .to_string_lossy()
            .to_string(),
        owners: vec![owner.to_string()],
    }
}

#[test]
fn selective_restore_of_unrelated_key_succeeds_with_disconnected_dns_adapter() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();

    let mut snap = win_tweak_core::models::Snapshot {
        status: "Completed".to_string(),
        options: vec!["dns_cf".to_string(), "startup".to_string()],
        ..Default::default()
    };
    snap.dns.insert(
        "USB-Dock".to_string(),
        absent_dns_entry("USB-Dock", "dns_cf"),
    );
    snap.file_moves.insert(
        "demo".to_string(),
        file_move_entry(t.path(), "demo.lnk", "startup"),
    );

    let snap_path = j.snapshot_dir().join("snapshot_20261210_120000.json");
    fs::write(&snap_path, serde_json::to_string_pretty(&snap).unwrap()).unwrap();

    j.restore_snapshot_with_startup_dir(&snap_path, &["startup".to_string()], t.path())
        .unwrap();

    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"sample");
    let updated = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(updated.status, "PartiallyRestored");
    assert_eq!(updated.restored_keys, vec!["startup".to_string()]);
}

#[test]
fn restore_of_remaining_keys_succeeds_when_disconnected_dns_already_restored() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();

    let mut snap = win_tweak_core::models::Snapshot {
        status: "PartiallyRestored".to_string(),
        options: vec!["dns_cf".to_string(), "startup".to_string()],
        restored_keys: vec!["dns_cf".to_string()],
        ..Default::default()
    };
    snap.dns.insert(
        "USB-Dock".to_string(),
        absent_dns_entry("USB-Dock", "dns_cf"),
    );
    snap.file_moves.insert(
        "demo".to_string(),
        file_move_entry(t.path(), "demo.lnk", "startup"),
    );

    let snap_path = j.snapshot_dir().join("snapshot_20261210_120000.json");
    fs::write(&snap_path, serde_json::to_string_pretty(&snap).unwrap()).unwrap();

    j.restore_snapshot_with_startup_dir(&snap_path, &[], t.path())
        .unwrap();

    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"sample");
    let updated = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(updated.status, "Restored");
    assert!(updated.restored_keys.contains(&"dns_cf".to_string()));
    assert!(updated.restored_keys.contains(&"startup".to_string()));
}

#[test]
fn full_restore_with_disconnected_dns_adapter_persists_partially_restored() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();

    let mut snap = win_tweak_core::models::Snapshot {
        status: "Completed".to_string(),
        options: vec!["dns_cf".to_string(), "startup".to_string()],
        ..Default::default()
    };
    snap.dns.insert(
        "USB-Dock".to_string(),
        absent_dns_entry("USB-Dock", "dns_cf"),
    );
    snap.file_moves.insert(
        "demo".to_string(),
        file_move_entry(t.path(), "demo.lnk", "startup"),
    );

    let snap_path = j.snapshot_dir().join("snapshot_20261210_120000.json");
    fs::write(&snap_path, serde_json::to_string_pretty(&snap).unwrap()).unwrap();

    let err = j
        .restore_snapshot_with_startup_dir(&snap_path, &[], t.path())
        .unwrap_err();
    assert!(
        err.to_string().contains("DNS restore error for USB-Dock"),
        "Expected disconnected adapter error, got: {err}"
    );

    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"sample");
    let updated = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(updated.status, "PartiallyRestored");
    assert_eq!(updated.restored_keys, vec!["startup".to_string()]);
    assert!(!updated.restored_keys.contains(&"dns_cf".to_string()));
}

#[test]
fn full_revert_continues_to_non_overlapping_older_snapshots_and_blocks_overlapping() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();
    fs::write(t.path().join("old.lnk.disabled"), b"older").unwrap();
    fs::write(t.path().join("new.lnk.disabled"), b"newer").unwrap();

    // Oldest snapshot: unrelated startup file move (must be restored)
    let mut oldest = win_tweak_core::models::Snapshot {
        status: "Completed".to_string(),
        options: vec!["startup".to_string()],
        ..Default::default()
    };
    oldest.file_moves.insert(
        "old".to_string(),
        file_move_entry(t.path(), "old.lnk", "startup"),
    );
    let oldest_path = j.snapshot_dir().join("snapshot_20261208_120000.json");
    fs::write(&oldest_path, serde_json::to_string_pretty(&oldest).unwrap()).unwrap();

    // Middle snapshot: overlapping DNS entry for the same disconnected adapter (must be blocked)
    let mut middle = win_tweak_core::models::Snapshot {
        status: "Completed".to_string(),
        options: vec!["dns_cf".to_string()],
        ..Default::default()
    };
    middle.dns.insert(
        "USB-Dock".to_string(),
        absent_dns_entry("USB-Dock", "dns_cf"),
    );
    let middle_path = j.snapshot_dir().join("snapshot_20261209_120000.json");
    fs::write(&middle_path, serde_json::to_string_pretty(&middle).unwrap()).unwrap();

    // Newest snapshot: disconnected DNS adapter + unrelated startup file move
    let mut newest = win_tweak_core::models::Snapshot {
        status: "Completed".to_string(),
        options: vec!["dns_cf".to_string(), "startup".to_string()],
        ..Default::default()
    };
    newest.dns.insert(
        "USB-Dock".to_string(),
        absent_dns_entry("USB-Dock", "dns_cf"),
    );
    newest.file_moves.insert(
        "new".to_string(),
        file_move_entry(t.path(), "new.lnk", "startup"),
    );
    let newest_path = j.snapshot_dir().join("snapshot_20261210_120000.json");
    fs::write(&newest_path, serde_json::to_string_pretty(&newest).unwrap()).unwrap();

    let err = j.revert_with_startup_dir(&[], t.path()).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("DNS restore error for USB-Dock"),
        "Expected disconnected adapter error in summary, got: {msg}"
    );
    assert!(
        msg.contains("Restore newer dependent options first"),
        "Expected overlap block error for middle snapshot in summary, got: {msg}"
    );

    // Unrelated tweaks in both newest and oldest snapshots were restored
    assert_eq!(fs::read(t.path().join("new.lnk")).unwrap(), b"newer");
    assert_eq!(fs::read(t.path().join("old.lnk")).unwrap(), b"older");

    let newest_after = Journal::read_json_snapshot(&newest_path).unwrap();
    assert_eq!(newest_after.status, "PartiallyRestored");
    assert_eq!(newest_after.restored_keys, vec!["startup".to_string()]);

    let middle_after = Journal::read_json_snapshot(&middle_path).unwrap();
    assert_eq!(middle_after.status, "Completed");
    assert!(middle_after.restored_keys.is_empty());

    let oldest_after = Journal::read_json_snapshot(&oldest_path).unwrap();
    assert_eq!(oldest_after.status, "Restored");
    assert_eq!(oldest_after.restored_keys, vec!["startup".to_string()]);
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
fn failed_provisioned_capture_is_retained_but_not_offered_for_automatic_rollback() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();

    let res = invoke_tweak_batch_with_applier(&["provisioned_app".into()], false, &j, |_, j| {
        j.save_appx_original_state(
            "Microsoft.BingWeather_4.0.0.0_neutral_~_8wekyb3d8bbwe",
            "Microsoft.BingWeather",
            true,
            None,
        )?;
        Err(TweakError::System("simulated mid-apply failure".into()))
    })
    .unwrap();

    assert!(res.partial_rollback_key.is_none());
    assert!(res.rollback_applied_keys().is_empty());
    let snapshot = Journal::read_json_snapshot(res.snapshot_path.as_ref().unwrap()).unwrap();
    assert_eq!(snapshot.options, vec!["provisioned_app".to_string()]);
    assert!(snapshot.appx.values().any(|entry| entry.is_provisioned));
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
fn revert_skips_unapplied_in_progress_key_and_restores_older_snapshot() {
    let t = tempdir().unwrap();
    let snap_dir = t.path().join("snapshots");

    // Older completed snapshot applies opt_b.
    let older_src = t.path().join("opt_b.lnk");
    let older_dst = t.path().join("opt_b.lnk.disabled");
    fs::write(&older_dst, b"older-b").unwrap();
    {
        let j = Journal::new(Some(snap_dir.clone())).unwrap();
        let older_path = j.start_snapshot(&["opt_b".into()]).unwrap();
        j.set_current_key(Some("opt_b".into()));
        j.record_file_move(older_src.to_str().unwrap(), older_dst.to_str().unwrap())
            .unwrap();
        j.complete_snapshot("Completed", &[]).unwrap();
        fs::rename(older_path, snap_dir.join("snapshot_000_old.json")).unwrap();
    }

    // Newer crashed v3 InProgress snapshot declares [opt_a, opt_b] but crashes after opt_a.
    let newer_src = t.path().join("opt_a.lnk");
    let newer_dst = t.path().join("opt_a.lnk.disabled");
    fs::write(&newer_dst, b"newer-a").unwrap();
    let newer_path = {
        let j = Journal::new(Some(snap_dir.clone())).unwrap();
        let p = j.start_snapshot(&["opt_a".into(), "opt_b".into()]).unwrap();
        j.set_current_key(Some("opt_a".into()));
        j.record_file_move(newer_src.to_str().unwrap(), newer_dst.to_str().unwrap())
            .unwrap();
        // Drop without complete_snapshot to simulate a mid-batch crash.
        p
    };

    let recovery = Journal::new(Some(snap_dir)).unwrap();
    let restored = recovery
        .revert_with_startup_dir(&["opt_b".into()], t.path())
        .unwrap();
    assert_eq!(restored, 1);
    assert_eq!(fs::read(&older_src).unwrap(), b"older-b");
    assert!(
        newer_dst.exists() && !newer_src.exists(),
        "opt_a in the newer InProgress snapshot must remain untouched"
    );
    let newer_snap = Journal::read_json_snapshot(&newer_path).unwrap();
    assert_eq!(newer_snap.status, "InProgress");
    assert!(newer_snap.restored_keys.is_empty());
}

#[test]
fn revert_all_after_mid_batch_crash_restores_only_captured_keys_and_cleans_wal() {
    let t = tempdir().unwrap();
    let snap_dir = t.path().join("snapshots");

    let src = t.path().join("opt_a.lnk");
    let dst = t.path().join("opt_a.lnk.disabled");
    fs::write(&dst, b"captured-a").unwrap();

    let snap_path = {
        let j = Journal::new(Some(snap_dir.clone())).unwrap();
        let p = j.start_snapshot(&["opt_a".into(), "opt_b".into()]).unwrap();
        j.set_current_key(Some("opt_a".into()));
        j.record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())
            .unwrap();
        p
    };

    let wal_path = std::path::PathBuf::from(format!("{}.wal", snap_path.display()));
    assert!(wal_path.exists(), "WAL sidecar should exist after crash");

    let recovery = Journal::new(Some(snap_dir)).unwrap();
    let restored = recovery.revert_with_startup_dir(&[], t.path()).unwrap();
    assert_eq!(restored, 1);
    assert_eq!(fs::read(&src).unwrap(), b"captured-a");
    assert!(
        !wal_path.exists(),
        "WAL sidecar must be deleted after restore"
    );

    let final_snap = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(final_snap.status, "Restored");
    assert_eq!(final_snap.options, vec!["opt_a".to_string()]);
    assert_eq!(final_snap.restored_keys, vec!["opt_a".to_string()]);
}

#[test]
fn restore_older_snapshot_exempts_empty_in_progress_but_blocks_non_empty() {
    let t = tempdir().unwrap();
    let snap_dir = t.path().join("snapshots");

    let older_src = t.path().join("older.lnk");
    let older_dst = t.path().join("older.lnk.disabled");
    fs::write(&older_dst, b"older").unwrap();
    let older_path = snap_dir.join("snapshot_000_old.json");
    {
        let j = Journal::new(Some(snap_dir.clone())).unwrap();
        let p = j.start_snapshot(&["startup".into()]).unwrap();
        j.set_current_key(Some("startup".into()));
        j.record_file_move(older_src.to_str().unwrap(), older_dst.to_str().unwrap())
            .unwrap();
        j.complete_snapshot("Completed", &[]).unwrap();
        fs::rename(p, &older_path).unwrap();
    }

    // Newer v3 InProgress snapshot with captured entries must still block full restore of older.
    let newer_src = t.path().join("newer.lnk");
    let newer_dst = t.path().join("newer.lnk.disabled");
    fs::write(&newer_dst, b"newer").unwrap();
    let non_empty_in_progress = {
        let j = Journal::new(Some(snap_dir.clone())).unwrap();
        let p = j.start_snapshot(&["opt_a".into(), "opt_b".into()]).unwrap();
        j.set_current_key(Some("opt_a".into()));
        j.record_file_move(newer_src.to_str().unwrap(), newer_dst.to_str().unwrap())
            .unwrap();
        p
    };

    let recovery = Journal::new(Some(snap_dir.clone())).unwrap();
    let blocked = recovery.restore_snapshot_with_startup_dir(&older_path, &[], t.path());
    assert!(
        blocked.is_err(),
        "non-empty newer InProgress snapshot must block full restore of older snapshot"
    );

    // Replace non-empty InProgress snapshot with an empty v3 InProgress snapshot (zero captured entries).
    fs::remove_file(&non_empty_in_progress).unwrap();
    let _ = fs::remove_file(format!("{}.wal", non_empty_in_progress.display()));
    {
        let j = Journal::new(Some(snap_dir.clone())).unwrap();
        let _empty_in_progress = j.start_snapshot(&["opt_a".into(), "opt_b".into()]).unwrap();
        // Drop without capturing any baseline or calling complete_snapshot.
    }

    let recovery2 = Journal::new(Some(snap_dir)).unwrap();
    recovery2
        .restore_snapshot_with_startup_dir(&older_path, &[], t.path())
        .unwrap();
    assert_eq!(fs::read(&older_src).unwrap(), b"older");
}

#[test]
fn list_snapshots_in_dir_filters_in_progress_pending_keys_to_captured_baselines() {
    let t = tempdir().unwrap();
    let snap_dir = t.path().join("snapshots");

    let src = t.path().join("opt_a.lnk");
    let dst = t.path().join("opt_a.lnk.disabled");
    fs::write(&dst, b"captured-a").unwrap();

    // Crash after capturing opt_a, leaving opt_b unapplied.
    let partial_path = {
        let j = Journal::new(Some(snap_dir.clone())).unwrap();
        let p = j.start_snapshot(&["opt_a".into(), "opt_b".into()]).unwrap();
        j.set_current_key(Some("opt_a".into()));
        j.record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())
            .unwrap();
        p
    };

    // Also create an empty v3 InProgress snapshot with zero captured baselines.
    let empty_path = {
        let j = Journal::new(Some(snap_dir.clone())).unwrap();
        j.start_snapshot(&["opt_c".into(), "opt_d".into()]).unwrap()
    };

    let summaries = Journal::list_snapshots_in_dir(&snap_dir).unwrap();
    let partial_summary = summaries
        .iter()
        .find(|s| s.path == partial_path)
        .expect("partial InProgress snapshot must be listed");
    assert_eq!(partial_summary.status, "InProgress");
    assert_eq!(partial_summary.pending_keys, vec!["opt_a".to_string()]);

    let empty_summary = summaries
        .iter()
        .find(|s| s.path == empty_path)
        .expect("empty InProgress snapshot must be listed");
    assert_eq!(empty_summary.status, "InProgress");
    assert!(empty_summary.pending_keys.is_empty());
}

#[test]
fn snapshot_baseline_helpers_cover_all_nine_collections() {
    use indexmap::IndexMap;
    use win_tweak_core::models::{
        AppxSnapshotEntry, BcdSnapshotEntry, DnsSnapshotEntry, DohSnapshotEntry,
        FileMoveSnapshotEntry, PowerSettingEntry, PowerSnapshot, RegistrySnapshotEntry,
        ServiceSnapshotEntry, Snapshot, TcpGlobalSnapshotEntry,
    };

    let empty = Snapshot::default();
    assert!(!empty.has_captured_entries());
    assert!(!empty.key_has_captured_entries("k"));

    // 1. registry
    let mut s = Snapshot::default();
    s.registry.insert(
        "r".into(),
        RegistrySnapshotEntry {
            path: "HKCU:\\Software\\Test".into(),
            name: "V".into(),
            key_existed: true,
            exists: false,
            kind: None,
            value: None,
            owners: vec!["k_reg".into()],
        },
    );
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_reg"));
    assert!(!s.key_has_captured_entries("other"));

    // 2. services
    let mut s = Snapshot::default();
    s.services.insert(
        "svc".into(),
        ServiceSnapshotEntry {
            name: "DiagTrack".into(),
            start_mode: "Auto".into(),
            status: "Running".into(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["k_svc".into()],
        },
    );
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_svc"));

    // 3. dns
    let mut s = Snapshot::default();
    s.dns.insert(
        "dns".into(),
        DnsSnapshotEntry {
            interface_alias: "Ethernet".into(),
            interface_guid: "{0000}".into(),
            address_family: "IPv4".into(),
            automatic: true,
            server_addresses: vec![],
            owners: vec!["k_dns".into()],
        },
    );
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_dns"));

    // 4. doh
    let mut s = Snapshot::default();
    s.doh.insert(
        "doh".into(),
        DohSnapshotEntry {
            server_address: "1.1.1.1".into(),
            doh_template: "https://cloudflare-dns.com/dns-query".into(),
            auto_upgrade: true,
            allow_fallback_to_udp: false,
            exists: false,
            owners: vec!["k_doh".into()],
        },
    );
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_doh"));

    // 5. bcd
    let mut s = Snapshot::default();
    s.bcd.insert(
        "bcd".into(),
        BcdSnapshotEntry {
            name: "useplatformclock".into(),
            exists: false,
            value: None,
            owners: vec!["k_bcd".into()],
        },
    );
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_bcd"));

    // 6. file_moves
    let mut s = Snapshot::default();
    s.file_moves.insert(
        "fm".into(),
        FileMoveSnapshotEntry {
            source: "a.lnk".into(),
            destination: "a.lnk.disabled".into(),
            owners: vec!["k_fm".into()],
        },
    );
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_fm"));

    // 7. appx
    let mut s = Snapshot::default();
    s.appx.insert(
        "appx".into(),
        AppxSnapshotEntry {
            package_name: "Pkg".into(),
            package_family_name: "Pkg_fam".into(),
            is_provisioned: false,
            manifest_path: None,
            owners: vec!["k_appx".into()],
        },
    );
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_appx"));

    // 8. tcp
    let s = Snapshot {
        tcp: Some(TcpGlobalSnapshotEntry {
            autotuninglevel: "normal".into(),
            ecncapability: "disabled".into(),
            rss: "enabled".into(),
            congestionprovider: "default".into(),
            owners: vec!["k_tcp".into()],
        }),
        ..Default::default()
    };
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_tcp"));

    // 9. power (both scheme owners and setting owners)
    let mut settings = IndexMap::new();
    settings.insert(
        "ps".into(),
        PowerSettingEntry {
            scheme_guid: "s".into(),
            subgroup_guid: "sg".into(),
            setting_guid: "st".into(),
            ac_value_index: Some(1),
            dc_value_index: Some(1),
            exists: true,
            owners: vec!["k_power_setting".into()],
        },
    );
    let s = Snapshot {
        power: Some(PowerSnapshot {
            scheme: "381b4222-f694-41f0-9685-ff5bb260df2e".into(),
            created_schemes: vec![],
            settings,
            owners: vec!["k_power_scheme".into()],
        }),
        ..Default::default()
    };
    assert!(s.has_captured_entries());
    assert!(s.key_has_captured_entries("k_power_scheme"));
    assert!(s.key_has_captured_entries("k_power_setting"));
    assert!(!s.key_has_captured_entries("other"));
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

#[test]
fn restore_snapshot_with_report_skips_max_action_only_and_zero_baseline_debloat() {
    let (t, j, p) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();

    // Mixed selection containing a recorded reversible key plus Max preset action-only
    // keys (with duplicates) and zero-baseline debloat.
    let keys: Vec<String> = [
        "startup",
        "cleanup",
        "extcleanup",
        "shadercache",
        "ramopt",
        "cleanup",
        "debloat",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let outcome = j
        .restore_snapshot_with_startup_dir_report(&p, &keys, t.path())
        .unwrap();
    assert_eq!(outcome.restored_keys, vec!["startup".to_string()]);
    assert_eq!(outcome.restored_count, 1);
    assert_eq!(
        outcome.skipped_irreversible_keys,
        vec![
            "cleanup".to_string(),
            "extcleanup".to_string(),
            "shadercache".to_string(),
            "ramopt".to_string(),
            "debloat".to_string(),
        ]
    );
    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"sample");

    let snap = Journal::read_json_snapshot(&p).unwrap();
    assert_eq!(snap.status, "Restored");
    assert_eq!(snap.restored_keys, vec!["startup".to_string()]);
}

#[test]
fn revert_with_report_skips_max_action_only_and_zero_baseline_debloat() {
    let (t, j, p) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();

    let keys: Vec<String> = [
        "startup",
        "cleanup",
        "extcleanup",
        "shadercache",
        "ramopt",
        "debloat",
        "ramopt",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let outcome = j.revert_with_startup_dir_report(&keys, t.path()).unwrap();
    assert_eq!(outcome.restored_keys, vec!["startup".to_string()]);
    assert_eq!(outcome.restored_count, 1);
    assert_eq!(
        outcome.skipped_irreversible_keys,
        vec![
            "cleanup".to_string(),
            "extcleanup".to_string(),
            "shadercache".to_string(),
            "ramopt".to_string(),
            "debloat".to_string(),
        ]
    );
    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"sample");

    let snap = Journal::read_json_snapshot(&p).unwrap();
    assert_eq!(snap.status, "Restored");
}

#[test]
fn action_only_selection_errors_without_falling_through_to_full_restore() {
    let (t, j, p) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"untouched").unwrap();

    let action_only = vec!["cleanup".to_string(), "ramopt".to_string()];

    let snap_err = j
        .restore_snapshot_with_startup_dir_report(&p, &action_only, t.path())
        .unwrap_err();
    assert!(
        snap_err.to_string().contains("No restorable keys selected"),
        "unexpected restore_snapshot error: {snap_err}"
    );
    assert!(
        !t.path().join("demo.lnk").exists(),
        "action-only restore_snapshot must never trigger full restore"
    );

    let revert_err = j
        .revert_with_startup_dir_report(&action_only, t.path())
        .unwrap_err();
    assert!(
        revert_err
            .to_string()
            .contains("No restorable keys selected"),
        "unexpected revert error: {revert_err}"
    );
    assert!(
        !t.path().join("demo.lnk").exists(),
        "action-only revert must never trigger full restore"
    );

    // Selecting only zero-baseline debloat must also fail instead of full restore.
    let debloat_only = vec!["debloat".to_string()];
    assert!(j
        .restore_snapshot_with_startup_dir_report(&p, &debloat_only, t.path())
        .is_err());
    assert!(j
        .revert_with_startup_dir_report(&debloat_only, t.path())
        .is_err());
    assert!(!t.path().join("demo.lnk").exists());

    // Empty slice (&[]) full-snapshot restore semantics remain intact.
    let full_outcome = j
        .restore_snapshot_with_startup_dir_report(&p, &[], t.path())
        .unwrap();
    assert_eq!(full_outcome.restored_keys, vec!["startup".to_string()]);
    assert_eq!(full_outcome.restored_count, 1);
    assert!(full_outcome.skipped_irreversible_keys.is_empty());
    assert_eq!(fs::read(t.path().join("demo.lnk")).unwrap(), b"untouched");
}

#[test]
fn debloat_with_captured_appx_baseline_is_restored_not_skipped() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();

    let res = invoke_tweak_batch_with_applier(
        &["startup".into(), "debloat".into(), "cleanup".into()],
        false,
        &j,
        |def, j| {
            if def.key == "startup" {
                j.record_file_move(
                    t.path().join("demo.lnk").to_str().unwrap(),
                    t.path().join("demo.lnk.disabled").to_str().unwrap(),
                )?;
            } else if def.key == "debloat" {
                j.save_appx_original_state(
                    "Microsoft.BingNews_4.0.0.0_x64__8wekyb3d8bbwe",
                    "Microsoft.BingNews_8wekyb3d8bbwe",
                    false,
                    None,
                )?;
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(res.success);

    let snap_path = res.snapshot_path.as_ref().unwrap();
    let snap = Journal::read_json_snapshot(snap_path).unwrap();
    assert_eq!(
        snap.options,
        vec!["startup".to_string(), "debloat".to_string()]
    );

    let keys: Vec<String> = ["startup", "debloat", "cleanup", "extcleanup", "ramopt"]
        .into_iter()
        .map(String::from)
        .collect();

    // Validation must accept mixed keys while keeping debloat in restorable keys.
    Journal::validate_snapshot_for_restore_with_startup_dir(&snap, &keys, Some(t.path())).unwrap();

    // Use dry-run mode to verify both snapshot and revert outcomes without invoking PowerShell.
    j.set_dry_run(true);

    let snap_outcome = j
        .restore_snapshot_with_startup_dir_report(snap_path, &keys, t.path())
        .unwrap();
    assert_eq!(
        snap_outcome.restored_keys,
        vec!["startup".to_string(), "debloat".to_string()]
    );
    assert_eq!(snap_outcome.restored_count, 2);
    assert_eq!(
        snap_outcome.skipped_irreversible_keys,
        vec![
            "cleanup".to_string(),
            "extcleanup".to_string(),
            "ramopt".to_string(),
        ]
    );

    let revert_outcome = j.revert_with_startup_dir_report(&keys, t.path()).unwrap();
    assert_eq!(
        revert_outcome.restored_keys,
        vec!["startup".to_string(), "debloat".to_string()]
    );
    assert_eq!(revert_outcome.restored_count, 2);
    assert_eq!(
        revert_outcome.skipped_irreversible_keys,
        vec![
            "cleanup".to_string(),
            "extcleanup".to_string(),
            "ramopt".to_string(),
        ]
    );
}

#[test]
fn unknown_or_unapplied_reversible_keys_still_fail_when_mixed_with_action_only() {
    let (t, j, p) = fixture();
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();

    let with_unknown = vec![
        "startup".to_string(),
        "cleanup".to_string(),
        "unknown_key".to_string(),
    ];
    let with_unapplied = vec![
        "startup".to_string(),
        "cleanup".to_string(),
        "telemetry".to_string(),
    ];

    assert!(j
        .restore_snapshot_with_startup_dir_report(&p, &with_unknown, t.path())
        .is_err());
    assert!(j
        .restore_snapshot_with_startup_dir_report(&p, &with_unapplied, t.path())
        .is_err());
    assert!(!t.path().join("demo.lnk").exists());

    let revert_err = j
        .revert_with_startup_dir_report(&with_unknown, t.path())
        .unwrap_err();
    assert!(
        revert_err.to_string().contains("unknown_key"),
        "expected missing-journal error mentioning unknown_key, got: {revert_err}"
    );
}

#[test]
fn provisioned_app_with_pending_entry_is_not_silently_skipped() {
    let t = tempdir().unwrap();
    let j = Journal::new(Some(t.path().join("journal"))).unwrap();

    let res = invoke_tweak_batch_with_applier(
        &["startup".into(), "provisioned_app".into()],
        false,
        &j,
        |def, j| {
            if def.key == "startup" {
                j.record_file_move(
                    t.path().join("demo.lnk").to_str().unwrap(),
                    t.path().join("demo.lnk.disabled").to_str().unwrap(),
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
    fs::write(t.path().join("demo.lnk.disabled"), b"sample").unwrap();

    let snap_path = res.snapshot_path.as_ref().unwrap();
    let keys = vec![
        "startup".to_string(),
        "provisioned_app".to_string(),
        "cleanup".to_string(),
    ];

    let snap_err = j
        .restore_snapshot_with_startup_dir_report(snap_path, &keys, t.path())
        .unwrap_err();
    assert!(
        snap_err
            .to_string()
            .to_ascii_lowercase()
            .contains("provisioned"),
        "expected provisioned-package protection error, got: {snap_err}"
    );
}
