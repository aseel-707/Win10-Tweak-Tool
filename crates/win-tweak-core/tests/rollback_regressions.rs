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
