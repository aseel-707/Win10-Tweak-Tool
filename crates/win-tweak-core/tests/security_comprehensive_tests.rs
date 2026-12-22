use serde_json::json;
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use tempfile::tempdir;
use win_tweak_core::catalog::get_catalog;
use win_tweak_core::cleaner::{
    clear_safe_directory, clear_safe_directory_with_stats, is_scoped_temp_path,
    open_verified_dir_handle, validate_safe_cleanup_path, validate_spool_cleanup_path_with_root,
    verify_ancestor_chain_handles,
};
use win_tweak_core::debloat::{
    is_safe_to_remove, restore_appx_package, restore_appx_packages, PROTECTED_APPX_PATTERNS,
    SAFE_DEBLOAT_PATTERNS,
};
use win_tweak_core::error::TweakError;
use win_tweak_core::get_system32_exe;
use win_tweak_core::journal::Journal;
use win_tweak_core::models::{
    canonical_registry_id, AppxSnapshotEntry, DnsSnapshotEntry, FileMoveSnapshotEntry,
    RegistrySnapshotEntry, Snapshot,
};
use win_tweak_core::plan::get_tweak_plan;
use win_tweak_core::presets::{
    diff_profile, export_profile, import_profile, import_profile_with_info,
};
use win_tweak_core::registry::{
    parse_registry_path, reg_get_raw, reg_key_exists, reg_remove_key_if_empty, reg_remove_value,
    reg_set_raw,
};
use win_tweak_core::startup::{
    set_startup_program_state, set_startup_program_state_with_dir, StartupProgram,
};

static ENV_MUTEX: Mutex<()> = Mutex::new(());

fn create_junction(link: &Path, target: &Path) -> bool {
    Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link.as_os_str())
        .arg(target.as_os_str())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

struct EnvGuard {
    key: &'static str,
    previous: Option<String>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &Path) -> Self {
        let previous = std::env::var(key).ok();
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
            path: format!("HKCU:\\Software\\WinTweakTest_Sec_{}_{}", pid, suffix),
            values: Vec::new(),
        }
    }

    fn track_value(&mut self, name: &str) {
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
// 1. Cleanup & Filesystem Boundary Security
// =========================================================================

#[test]
fn test_cleaner_rejects_malformed_relative_unc_and_device_paths() {
    let invalid_paths = [
        "",
        "   ",
        "C:temp",
        "D:relative\\subdir",
        "relative\\path",
        r"\\server\share",
        r"\\.\C:\",
        r"\\?\C:\Windows\System32",
        r"C:\Temp\sub\..\..\Windows",
    ];

    for raw in invalid_paths {
        let res = validate_safe_cleanup_path(Path::new(raw));
        assert!(
            matches!(res, Err(TweakError::Safety(_))),
            "Expected TweakError::Safety for invalid cleanup path '{}', got {:?}",
            raw,
            res
        );
    }
}

#[test]
fn test_cleaner_rejects_case_and_forward_slash_protected_paths() {
    let protected = [
        "c:/windows",
        "c:/windows/system32",
        "C:/Program Files",
        "C:/Users",
    ];

    for raw in protected {
        let res = validate_safe_cleanup_path(Path::new(raw));
        assert!(
            matches!(res, Err(TweakError::Safety(_))),
            "Protected path '{}' must be rejected with Safety error, got {:?}",
            raw,
            res
        );
    }
}

#[test]
fn test_cleaner_protects_current_exe_dir_and_backup_dir_and_ancestors() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let res_dir = validate_safe_cleanup_path(exe_dir);
            assert!(
                matches!(res_dir, Err(TweakError::Safety(_))),
                "Current executable directory must be protected: {:?}",
                res_dir
            );

            let sub = exe_dir.join("nested_subdir");
            let res_sub = validate_safe_cleanup_path(&sub);
            assert!(
                matches!(res_sub, Err(TweakError::Safety(_))),
                "Subdirectory of current executable directory must be protected: {:?}",
                res_sub
            );
        }
    }

    if let Ok(user_profile) = std::env::var("USERPROFILE") {
        let profile = PathBuf::from(&user_profile);
        let backup_dir = profile.join("WindowsTweakTool_Backup");
        let backup_sub = backup_dir.join("snapshots");
        let appdata = profile.join("AppData");

        for p in [&backup_dir, &backup_sub, &appdata] {
            let res = validate_safe_cleanup_path(p);
            assert!(
                matches!(res, Err(TweakError::Safety(_))),
                "Protected profile/backup/ancestor path {:?} must be rejected: {:?}",
                p,
                res
            );
        }
    }
}

#[test]
fn test_is_scoped_temp_path_boundaries() {
    assert!(is_scoped_temp_path(Path::new(
        r"C:\Users\Test\AppData\Local\Temp"
    )));
    assert!(is_scoped_temp_path(Path::new(r"D:\Work\temp\sub")));
    assert!(!is_scoped_temp_path(Path::new(r"C:\Users\Test\Documents")));
    assert!(!is_scoped_temp_path(Path::new(
        r"C:\Users\Test\Temp\..\Desktop"
    )));
    assert!(!is_scoped_temp_path(Path::new(r"C:\")));
}

#[test]
fn test_spool_cleanup_rejects_traversal_and_junction_ancestors() {
    let tmp = tempdir().unwrap();
    let fake_win = tmp.path().join("FakeWindows");
    let spool_parent = fake_win.join("System32").join("spool");
    let real_printers = spool_parent.join("PRINTERS");
    let outside = tmp.path().join("OutsideTarget");
    fs::create_dir_all(&real_printers).unwrap();
    fs::create_dir_all(&outside).unwrap();

    // Valid spool directory passes
    assert!(validate_spool_cleanup_path_with_root(&real_printers, &fake_win).is_ok());

    // Traversal escaping PRINTERS must fail
    let escaped = real_printers.join("..").join("drivers");
    let res = validate_spool_cleanup_path_with_root(&escaped, &fake_win);
    assert!(matches!(res, Err(TweakError::Safety(_))));

    // Spool PRINTERS replaced by a junction must fail
    let fake_win_j = tmp.path().join("FakeWindowsJunction");
    let spool_parent_j = fake_win_j.join("System32").join("spool");
    fs::create_dir_all(&spool_parent_j).unwrap();
    let printers_j = spool_parent_j.join("PRINTERS");
    assert!(create_junction(&printers_j, &outside));

    let res_j = validate_spool_cleanup_path_with_root(&printers_j, &fake_win_j);
    assert!(
        matches!(res_j, Err(TweakError::Safety(_))),
        "Spool PRINTERS junction must be rejected, got {:?}",
        res_j
    );
    let _ = fs::remove_dir(&printers_j);

    // Ancestor `spool` replaced by a junction must also fail
    let fake_win_anc = tmp.path().join("FakeWindowsAncJunction");
    let sys32_anc = fake_win_anc.join("System32");
    fs::create_dir_all(&sys32_anc).unwrap();
    let outside_spool = tmp.path().join("OutsideSpool");
    fs::create_dir_all(outside_spool.join("PRINTERS")).unwrap();
    let spool_j = sys32_anc.join("spool");
    assert!(create_junction(&spool_j, &outside_spool));

    let res_anc = validate_spool_cleanup_path_with_root(&spool_j.join("PRINTERS"), &fake_win_anc);
    assert!(
        matches!(res_anc, Err(TweakError::Safety(_))),
        "Spool ancestor junction must be rejected, got {:?}",
        res_anc
    );
    let _ = fs::remove_dir(&spool_j);
}

#[test]
fn test_verify_ancestor_chain_handles_blocks_sandbox_escape() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("sandbox_root");
    let outside = tmp.path().join("outside_dir");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();

    let canon_root = dunce::canonicalize(&root).unwrap();
    let outside_file = outside.join("secret.txt");
    fs::write(&outside_file, "secret").unwrap();

    let res = verify_ancestor_chain_handles(&outside_file, &canon_root);
    assert!(
        matches!(res, Err(TweakError::Safety(_))),
        "Path outside canonical_root must be rejected by verify_ancestor_chain_handles: {:?}",
        res
    );
}

#[test]
fn test_cleaner_partial_failure_accounting_with_locked_file() {
    let tmp = tempdir().unwrap();
    let work_dir = tmp.path().join("partial_lock_dir");
    fs::create_dir_all(&work_dir).unwrap();

    let deletable = work_dir.join("deletable.tmp");
    let locked = work_dir.join("locked.tmp");
    fs::write(&deletable, b"0123456789").unwrap();
    fs::write(&locked, b"locked_payload").unwrap();

    // Open `locked` with share_mode(0) so Windows denies DELETE access.
    let _lock_handle = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();

    let stats = clear_safe_directory_with_stats(&work_dir).unwrap();
    assert_eq!(stats.files_removed, 1);
    assert_eq!(stats.files_failed, 1);
    assert!(stats.bytes_freed >= 10);
    assert!(!deletable.exists());
    assert!(locked.exists());

    // Calling clear_safe_directory on a directory with a remaining locked file must surface Safety error
    let err_res = clear_safe_directory(&work_dir);
    assert!(
        matches!(err_res, Err(TweakError::Safety(_))),
        "Expected Safety error when locked files fail to delete, got {:?}",
        err_res
    );
}

// =========================================================================
// 2. Registry Boundary & Type Safety
// =========================================================================

#[test]
fn test_registry_rejects_unauthorized_hives_and_malformed_prefixes() {
    let bad_paths = [
        "HKEY_CURRENT_CONFIG\\System",
        "HKEY_PERFORMANCE_DATA\\Global",
        "HKEY_DYN_DATA\\Config",
        "Registry::HKCR\\exefile",
        "Microsoft.PowerShell.Core\\Registry::HKU\\.DEFAULT",
        "HKLM::\\Software\\Test",
        "HKCR:\\.exe",
        "HKU:\\.DEFAULT",
    ];

    for p in bad_paths {
        let parsed = parse_registry_path(p);
        assert!(
            parsed.is_err(),
            "Unauthorized/malformed registry path '{}' must fail parse_registry_path",
            p
        );
        assert!(
            !reg_key_exists(p),
            "reg_key_exists must return false for rejected path '{}'",
            p
        );
    }
}

#[test]
fn test_registry_blocks_top_level_protected_keys_case_and_slashes() {
    let protected = [
        "HKLM:\\",
        "HKCU:\\",
        "hklm:\\SOFTWARE\\",
        "HKLM:\\SAM",
        "HKLM:\\SAM\\Domains\\Account",
        "HKLM:\\SECURITY",
        "HKLM:\\SECURITY\\Policy",
        "HKLM:\\HARDWARE",
        "HKLM:\\HARDWARE\\ACPI",
        "hkcu:\\Software\\",
    ];

    for p in protected {
        let res_set = reg_set_raw(p, "TestVal", &json!(1), "DWord");
        assert!(
            matches!(res_set, Err(TweakError::Safety(_))),
            "reg_set_raw must reject protected key '{}' with Safety error, got {:?}",
            p,
            res_set
        );
        let res_del = reg_remove_value(p, "TestVal");
        assert!(
            matches!(res_del, Err(TweakError::Safety(_))),
            "reg_remove_value must reject protected key '{}' with Safety error, got {:?}",
            p,
            res_del
        );
    }
}

#[test]
fn test_registry_negative_dword_and_expand_string_roundtrip() {
    let mut guard = TestRegKeyGuard::new("types");
    guard.track_value("NegInt");
    guard.track_value("NegStr");
    guard.track_value("ExpPath");

    reg_set_raw(&guard.path, "NegInt", &json!(-1), "DWord").unwrap();
    let (kind_i, val_i) = reg_get_raw(&guard.path, "NegInt").unwrap().unwrap();
    assert_eq!(kind_i, "DWord");
    assert_eq!(val_i, json!(u32::MAX));

    reg_set_raw(&guard.path, "NegStr", &json!("-1"), "DWord").unwrap();
    let (kind_s, val_s) = reg_get_raw(&guard.path, "NegStr").unwrap().unwrap();
    assert_eq!(kind_s, "DWord");
    assert_eq!(val_s, json!(u32::MAX));

    reg_set_raw(
        &guard.path,
        "ExpPath",
        &json!("%SystemRoot%\\System32"),
        "ExpandString",
    )
    .unwrap();
    let (kind_e, val_e) = reg_get_raw(&guard.path, "ExpPath").unwrap().unwrap();
    assert_eq!(kind_e, "ExpandString");
    assert_eq!(val_e, json!("%SystemRoot%\\System32"));
}

// =========================================================================
// 3. Journal Locking, Concurrency & Snapshot Integrity
// =========================================================================

#[test]
fn test_journal_lock_blocks_concurrent_transactions_and_restores() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let j1 = Journal::new(Some(snap_dir.clone())).unwrap();
    let j2 = Journal::new(Some(snap_dir)).unwrap();

    let snap_path = j1.start_snapshot(&["safe".to_string()]).unwrap();

    // While j1 holds the exclusive lock, j2 must be blocked from starting, restoring, or reverting.
    assert!(
        j2.start_snapshot(&["safe".to_string()]).is_err(),
        "Concurrent start_snapshot must fail while lock is held"
    );
    assert!(
        j2.restore_snapshot(&snap_path, &[]).is_err(),
        "Concurrent restore_snapshot must fail while lock is held"
    );
    assert!(
        j2.revert(&[]).is_err(),
        "Concurrent revert must fail while lock is held"
    );

    j1.complete_snapshot("Completed", &[]).unwrap();

    // After j1 releases the lock, j2 can start and complete cleanly.
    j2.start_snapshot(&["safe".to_string()]).unwrap();
    j2.complete_snapshot("Completed", &[]).unwrap();
}

#[test]
fn test_journal_reads_utf8_bom_snapshot() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let _journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let snap_path = snap_dir.join("snapshot_bom.json");
    let snap = Snapshot {
        options: vec!["safe".to_string()],
        ..Snapshot::default()
    };
    let json_body = serde_json::to_string_pretty(&snap).unwrap();
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(json_body.as_bytes());
    fs::write(&snap_path, with_bom).unwrap();

    let parsed = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(parsed.version, 3);
    assert_eq!(parsed.options, vec!["safe".to_string()]);
}

#[test]
fn test_journal_rejects_legacy_v2_dns_snapshot_and_relative_file_moves() {
    let mut legacy_dns = Snapshot {
        version: 2,
        options: vec!["dns_cf".to_string()],
        ..Snapshot::default()
    };
    legacy_dns.dns.insert(
        "Ethernet|IPv4".to_string(),
        DnsSnapshotEntry {
            interface_alias: "Ethernet".to_string(),
            interface_guid: "{11111111-2222-3333-4444-555555555555}".to_string(),
            address_family: "IPv4".to_string(),
            automatic: true,
            server_addresses: vec!["1.1.1.1".to_string()],
            owners: vec!["dns_cf".to_string()],
        },
    );
    let res_dns = Journal::validate_snapshot_for_restore(&legacy_dns, &[]);
    assert!(
        res_dns.is_err(),
        "Legacy v2 DNS snapshot must be rejected by validate_snapshot_for_restore"
    );

    let mut bad_move = Snapshot {
        options: vec!["startup_item:evil".to_string()],
        ..Snapshot::default()
    };
    bad_move.file_moves.insert(
        "move_1".to_string(),
        FileMoveSnapshotEntry {
            source: "relative\\src.lnk".to_string(),
            destination: "relative\\src.lnk.disabled".to_string(),
            owners: vec!["startup_item:evil".to_string()],
        },
    );
    let res_move = Journal::validate_snapshot_for_restore(&bad_move, &[]);
    assert!(
        res_move.is_err(),
        "Relative file_moves paths must be rejected by validate_snapshot_for_restore"
    );
}

#[test]
fn test_malicious_mixed_snapshot_aborts_before_any_registry_mutation() {
    let tmp = tempdir().unwrap();
    let mut guard = TestRegKeyGuard::new("mixed_snap");
    guard.track_value("Sentinel");

    // Pre-populate sentinel with known value
    reg_set_raw(&guard.path, "Sentinel", &json!("ORIGINAL"), "String").unwrap();

    let mut snap = Snapshot {
        status: "Completed".to_string(),
        options: vec!["safe".to_string()],
        ..Snapshot::default()
    };
    snap.registry.insert(
        canonical_registry_id(&guard.path, "Sentinel"),
        RegistrySnapshotEntry {
            path: guard.path.clone(),
            name: "Sentinel".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("String".to_string()),
            value: Some(json!("MUTATED_BY_SNAPSHOT")),
            owners: vec!["safe".to_string()],
        },
    );
    snap.registry.insert(
        canonical_registry_id("HKCR:\\.exe", "Bad"),
        RegistrySnapshotEntry {
            path: "HKCR:\\.exe".to_string(), // Unauthorized hive
            name: "Bad".to_string(),
            key_existed: true,
            exists: false,
            kind: None,
            value: None,
            owners: vec!["safe".to_string()],
        },
    );

    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let snap_path = snap_dir.join("snapshot_20260101_000001.json");
    fs::write(&snap_path, serde_json::to_string_pretty(&snap).unwrap()).unwrap();

    let res = journal.restore_snapshot(&snap_path, &[]);
    assert!(
        res.is_err(),
        "Mixed malicious snapshot must fail validation"
    );

    // Sentinel MUST remain untouched
    let (_, val) = reg_get_raw(&guard.path, "Sentinel").unwrap().unwrap();
    assert_eq!(val, json!("ORIGINAL"));
}

#[test]
fn test_corrupt_newer_snapshot_blocks_selective_restore_of_older_snapshot() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let older_path = snap_dir.join("snapshot_20260101_000001.json");
    let newer_corrupt_path = snap_dir.join("snapshot_20260102_000001.json");

    let older = Snapshot {
        status: "Completed".to_string(),
        options: vec!["safe".to_string()],
        ..Snapshot::default()
    };
    fs::write(&older_path, serde_json::to_string_pretty(&older).unwrap()).unwrap();
    fs::write(&newer_corrupt_path, "{ not valid json !!!").unwrap();

    let res = journal.restore_snapshot(&older_path, &["safe".to_string()]);
    assert!(
        res.is_err(),
        "Selective restore of older snapshot must fail when a newer snapshot is unreadable"
    );
    let msg = res.unwrap_err().to_string();
    assert!(
        msg.contains("Cannot evaluate rollback safety"),
        "Expected rollback safety error, got: {}",
        msg
    );
}

#[test]
fn test_legacy_v2_dns_snapshot_json_without_guid_or_automatic_deserializes_and_does_not_block_older_rollback(
) {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    // Create an older non-overlapping v3 snapshot with a startup file move.
    let older_src = tmp.path().join("older_startup.lnk");
    let older_dst = tmp.path().join("older_startup.lnk.disabled");
    fs::write(&older_dst, b"older-startup-payload").unwrap();

    let older_path = snap_dir.join("snapshot_20260101_000001.json");
    {
        let p = journal
            .start_snapshot(&["startup_item:older".to_string()])
            .unwrap();
        journal.set_current_key(Some("startup_item:older".to_string()));
        journal
            .record_file_move(older_src.to_str().unwrap(), older_dst.to_str().unwrap())
            .unwrap();
        journal.complete_snapshot("Completed", &[]).unwrap();
        fs::rename(p, &older_path).unwrap();
    }

    // Write a newer raw legacy v2 DNS snapshot omitting InterfaceGuid, Automatic, and Owners.
    let newer_v2_path = snap_dir.join("snapshot_20260102_000001.json");
    let raw_v2_dns_json = r#"{
        "Version": 2,
        "CreatedAt": "2026-01-02T00:00:01Z",
        "Status": "Completed",
        "Options": ["dns_cf"],
        "Dns": {
            "Ethernet|IPv4": {
                "InterfaceAlias": "Ethernet",
                "AddressFamily": "IPv4",
                "ServerAddresses": ["1.1.1.1", "1.0.0.1"]
            }
        }
    }"#;
    fs::write(&newer_v2_path, raw_v2_dns_json).unwrap();

    // 1. Direct JSON deserialization succeeds with default values for missing legacy fields.
    let parsed_v2 = Journal::read_json_snapshot(&newer_v2_path)
        .expect("Legacy v2 DNS snapshot omitting InterfaceGuid/Automatic must deserialize cleanly");
    assert_eq!(parsed_v2.version, 2);
    let dns_entry = parsed_v2
        .dns
        .get("Ethernet|IPv4")
        .expect("Legacy v2 DNS entry must be present");
    assert!(dns_entry.interface_guid.is_empty());
    assert!(!dns_entry.automatic);
    assert!(dns_entry.owners.is_empty());
    assert_eq!(
        dns_entry.server_addresses,
        vec!["1.1.1.1".to_string(), "1.0.0.1".to_string()]
    );

    // 2. list_snapshots_in_dir reports the v2 snapshot's real status, NOT "Corrupt".
    let summaries = Journal::list_snapshots_in_dir(&snap_dir).unwrap();
    let v2_summary = summaries
        .iter()
        .find(|s| s.path == newer_v2_path)
        .expect("Legacy v2 DNS snapshot must be listed");
    assert_eq!(v2_summary.status, "Completed");
    assert_eq!(v2_summary.version, Some(2));
    assert!(
        v2_summary.error.is_none(),
        "Legacy v2 DNS snapshot must not have a parse error, got: {:?}",
        v2_summary.error
    );

    // 3. validate_snapshot_for_restore returns the explicit legacy DNS rejection error.
    let v2_validate_err = Journal::validate_snapshot_for_restore(&parsed_v2, &[])
        .expect_err("Legacy v2 DNS snapshot must be rejected by validate_snapshot_for_restore");
    let v2_err_msg = v2_validate_err.to_string();
    assert!(
        v2_err_msg.contains("Legacy snapshot did not record DNS automatic/static mode"),
        "Expected explicit legacy DNS rejection message, got: {}",
        v2_err_msg
    );

    // 4a. While the newer legacy v2 DNS snapshot is still "Completed", full rollback of the
    // older snapshot is blocked by the normal v2 ordering guard (NOT a corrupt-snapshot error).
    let blocked_res = journal.restore_snapshot_with_startup_dir(&older_path, &[], tmp.path());
    match blocked_res {
        Err(TweakError::Journal(msg)) => {
            assert!(
                msg.contains("Restore newer snapshot first: snapshot_20260102_000001.json"),
                "Expected v2 ordering guard error, got: {}",
                msg
            );
            assert!(
                !msg.to_lowercase().contains("corrupt")
                    && !msg.contains("Cannot evaluate rollback safety"),
                "Legacy v2 DNS snapshot must not fail as corrupt, got: {}",
                msg
            );
        }
        other => panic!(
            "Expected Err(TweakError::Journal(\"Restore newer snapshot first: ...\")), got: {:?}",
            other
        ),
    }

    // 4b. Once the newer legacy v2 DNS snapshot is "Restored" (still omitting InterfaceGuid,
    // Automatic, and Owners), it lists cleanly as "Restored" and no longer blocks rolling back
    // the older snapshot.
    let raw_v2_dns_restored_json = r#"{
        "Version": 2,
        "CreatedAt": "2026-01-02T00:00:01Z",
        "Status": "Restored",
        "Options": ["dns_cf"],
        "Dns": {
            "Ethernet|IPv4": {
                "InterfaceAlias": "Ethernet",
                "AddressFamily": "IPv4",
                "ServerAddresses": ["1.1.1.1", "1.0.0.1"]
            }
        }
    }"#;
    fs::write(&newer_v2_path, raw_v2_dns_restored_json).unwrap();

    let summaries_restored = Journal::list_snapshots_in_dir(&snap_dir).unwrap();
    let v2_restored_summary = summaries_restored
        .iter()
        .find(|s| s.path == newer_v2_path)
        .expect("Restored legacy v2 DNS snapshot must be listed");
    assert_eq!(v2_restored_summary.status, "Restored");
    assert!(
        v2_restored_summary.error.is_none(),
        "Restored legacy v2 DNS snapshot must not have a parse error, got: {:?}",
        v2_restored_summary.error
    );

    journal
        .restore_snapshot_with_startup_dir(&older_path, &[], tmp.path())
        .expect(
            "Older snapshot must roll back cleanly once newer legacy v2 DNS snapshot is Restored",
        );
    assert_eq!(fs::read(&older_src).unwrap(), b"older-startup-payload");
}

// =========================================================================
// 4. Startup Item Sandbox & Traversal Security
// =========================================================================

#[test]
fn test_startup_folder_sandbox_and_collision_guards() {
    let _env_lock = ENV_MUTEX.lock().unwrap();
    let tmp = tempdir().unwrap();
    let fake_appdata = tmp.path().join("AppData");
    let startup_dir = fake_appdata.join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
    let outside_dir = tmp.path().join("Outside");
    fs::create_dir_all(&startup_dir).unwrap();
    fs::create_dir_all(&outside_dir).unwrap();

    let _guard = EnvGuard::set("APPDATA", &fake_appdata);
    let journal = Journal::new(Some(tmp.path().join("journal"))).unwrap();

    // 1. Escape outside Startup Folder must fail with Safety
    let outside_file = outside_dir.join("escape.lnk");
    fs::write(&outside_file, b"outside").unwrap();
    let escape_item = StartupProgram {
        name: "escape.lnk".to_string(),
        command: outside_file.to_string_lossy().to_string(),
        command_kind: "File".to_string(),
        location: "Startup Folder".to_string(),
        reg_path: outside_file.to_string_lossy().to_string(),
        enabled: true,
    };
    let res_escape =
        set_startup_program_state_with_dir(&escape_item, false, &journal, &startup_dir);
    assert!(matches!(res_escape, Err(TweakError::Safety(_))));
    assert!(outside_file.exists());

    // 2. Destination collision (.disabled already exists) must fail without overwriting
    let inside_file = startup_dir.join("app.lnk");
    let existing_disabled = startup_dir.join("app.lnk.disabled");
    fs::write(&inside_file, b"active_payload").unwrap();
    fs::write(&existing_disabled, b"preserved_disabled_payload").unwrap();
    let collision_item = StartupProgram {
        name: "app.lnk".to_string(),
        command: inside_file.to_string_lossy().to_string(),
        command_kind: "File".to_string(),
        location: "Startup Folder".to_string(),
        reg_path: inside_file.to_string_lossy().to_string(),
        enabled: true,
    };
    let res_collision =
        set_startup_program_state_with_dir(&collision_item, false, &journal, &startup_dir);
    assert!(matches!(res_collision, Err(TweakError::Safety(_))));
    assert_eq!(
        fs::read(&existing_disabled).unwrap(),
        b"preserved_disabled_payload"
    );

    // 3. Enabling a Startup Folder item without `.disabled` suffix must fail
    let bad_enable_item = StartupProgram {
        name: "app.lnk".to_string(),
        command: inside_file.to_string_lossy().to_string(),
        command_kind: "File".to_string(),
        location: "Startup Folder".to_string(),
        reg_path: inside_file.to_string_lossy().to_string(),
        enabled: false,
    };
    let res_bad_enable =
        set_startup_program_state_with_dir(&bad_enable_item, true, &journal, &startup_dir);
    assert!(matches!(res_bad_enable, Err(TweakError::Safety(_))));

    // 4. Unknown location must fail
    let unknown_loc = StartupProgram {
        name: "mystery".to_string(),
        command: "cmd.exe".to_string(),
        command_kind: "String".to_string(),
        location: "Services".to_string(),
        reg_path: "HKLM:\\SYSTEM".to_string(),
        enabled: true,
    };
    let res_unknown =
        set_startup_program_state_with_dir(&unknown_loc, false, &journal, &startup_dir);
    assert!(matches!(res_unknown, Err(TweakError::Safety(_))));
}

// =========================================================================
// 5. Profile Cryptographic Integrity & Plan Conflict Validation
// =========================================================================

#[test]
fn test_profile_import_rejects_malformed_checksums_and_payloads() {
    let tmp = tempdir().unwrap();

    let cases = [
        (
            "short_checksum.json",
            json!({
                "version": 3,
                "keys": ["telemetry"],
                "checksum": "a".repeat(63)
            }),
        ),
        (
            "long_checksum.json",
            json!({
                "version": 3,
                "keys": ["telemetry"],
                "checksum": "a".repeat(65)
            }),
        ),
        (
            "non_hex_checksum.json",
            json!({
                "version": 3,
                "keys": ["telemetry"],
                "checksum": "z".repeat(64)
            }),
        ),
        (
            "whitespace_checksum.json",
            json!({
                "version": 3,
                "keys": ["telemetry"],
                "checksum": "   "
            }),
        ),
        (
            "missing_checksum_v3.json",
            json!({
                "version": 3,
                "keys": ["telemetry"]
            }),
        ),
        (
            "empty_keys.json",
            json!({
                "version": 2,
                "keys": []
            }),
        ),
        (
            "non_string_keys.json",
            json!({
                "version": 2,
                "keys": ["telemetry", 123]
            }),
        ),
    ];

    for (name, payload) in cases {
        let p = tmp.path().join(name);
        fs::write(&p, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
        let res = import_profile_with_info(&p);
        assert!(
            res.is_err(),
            "Profile '{}' with malformed payload must be rejected",
            name
        );
    }

    // Sanity: exported valid profile passes verification
    let valid_path = tmp.path().join("valid.json");
    export_profile(&valid_path, &["telemetry".to_string()]).unwrap();
    let info = import_profile_with_info(&valid_path).unwrap();
    assert_eq!(info.checksum_verified, Some(true));
    assert_eq!(info.keys, vec!["telemetry".to_string()]);
}

#[test]
fn test_tweak_plan_rejects_unsupported_and_conflicting_keys() {
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    // msimode is unsupported
    let msi = get_tweak_plan(&["msimode".to_string()], &catalog_keys, false);
    assert!(
        !msi.success,
        "msimode must be marked unsuccessful by get_tweak_plan"
    );
    assert!(
        msi.items.iter().any(|i| i.key == "msimode" && !i.supported),
        "msimode must be marked unsupported in plan items"
    );

    // coreisolation + harden_dma conflict
    let dma_conflict = get_tweak_plan(
        &["coreisolation".to_string(), "harden_dma".to_string()],
        &catalog_keys,
        false,
    );
    assert!(
        !dma_conflict.success && !dma_conflict.errors.is_empty(),
        "coreisolation + harden_dma must conflict"
    );

    // doh_encrypted + dns_cf conflict
    let doh_conflict = get_tweak_plan(
        &["doh_encrypted".to_string(), "dns_cf".to_string()],
        &catalog_keys,
        false,
    );
    assert!(
        !doh_conflict.success && !doh_conflict.errors.is_empty(),
        "doh_encrypted + dns_cf must conflict"
    );

    // GUI-only keys rejected in CLI mode
    for gui_key in ["autoBooster", "autoRamClean"] {
        let res = get_tweak_plan(&[gui_key.to_string()], &catalog_keys, false);
        assert!(
            !res.success && !res.errors.is_empty(),
            "GUI-only key '{}' must be rejected in CLI mode",
            gui_key
        );
    }
}

// =========================================================================
// 6. Debloat Protection & Trusted Executable Resolver
// =========================================================================

#[test]
fn test_debloat_protected_appx_dominates_and_unknown_rejected() {
    for prot in PROTECTED_APPX_PATTERNS {
        assert!(
            !is_safe_to_remove(prot),
            "Protected AppX '{}' must never be removable",
            prot
        );
        // Even if combined with a safe pattern string, protected must win
        let hybrid = format!("{}_{}", prot, SAFE_DEBLOAT_PATTERNS[0]);
        assert!(
            !is_safe_to_remove(&hybrid),
            "Hybrid '{}' containing protected AppX must be blocked",
            hybrid
        );
    }

    // Arbitrary unknown packages are not removable
    for unknown in [
        "Contoso.CustomEnterpriseApp",
        "Contoso.NetflixBackup",
        "Microsoft.BingNewsroom",
        "Microsoft.Windows.CriticalSystemComponent",
        "",
        "   ",
    ] {
        assert!(
            !is_safe_to_remove(unknown),
            "Unknown AppX '{}' must not be removable",
            unknown
        );
    }

    // Known safe debloat package with version suffix is allowed
    assert!(is_safe_to_remove(
        "Microsoft.BingNews_4.55.12345.0_x64__8wekyb3d8bbwe"
    ));
}

#[test]
fn test_restore_provisioned_appx_returns_explicit_irreversible_error() {
    let entry = AppxSnapshotEntry {
        package_name: "Microsoft.BingNews".to_string(),
        package_family_name: "Microsoft.BingNews_8wekyb3d8bbwe".to_string(),
        manifest_path: None,
        is_provisioned: true,
        owners: vec!["debloat".to_string()],
    };
    let res = restore_appx_package(&entry);
    assert!(matches!(res, Err(TweakError::Debloat(_))));
    let msg = res.unwrap_err().to_string();
    assert!(
        msg.contains("irreversible"),
        "Expected irreversible error message, got: {}",
        msg
    );
}

#[test]
fn test_restore_appx_packages_batch_prevalidates_without_spawning() {
    assert!(restore_appx_packages(&[]).is_empty());

    let tmp = tempdir().unwrap();
    let fake_manifest = tmp.path().join("AppxManifest.xml");
    fs::write(&fake_manifest, "<Package/>").unwrap();

    let entries = vec![
        AppxSnapshotEntry {
            package_name: "Microsoft.BingNews".to_string(),
            package_family_name: "Microsoft.BingNews_8wekyb3d8bbwe".to_string(),
            manifest_path: None,
            is_provisioned: true,
            owners: vec!["provisioned_app".to_string()],
        },
        AppxSnapshotEntry {
            package_name: "Microsoft.BingWeather".to_string(),
            package_family_name: "Microsoft.BingWeather_8wekyb3d8bbwe".to_string(),
            manifest_path: Some(fake_manifest.to_string_lossy().to_string()),
            is_provisioned: false,
            owners: vec!["debloat".to_string()],
        },
        AppxSnapshotEntry {
            package_name: "Microsoft.People".to_string(),
            package_family_name: "Pkg\u{2019}; calc #".to_string(),
            manifest_path: None,
            is_provisioned: false,
            owners: vec!["debloat".to_string()],
        },
        AppxSnapshotEntry {
            package_name: "Microsoft.Todos".to_string(),
            package_family_name: String::new(),
            manifest_path: None,
            is_provisioned: false,
            owners: vec!["debloat".to_string()],
        },
    ];

    let results = restore_appx_packages(&entries);
    assert_eq!(results.len(), 4);
    assert!(matches!(results[0], Err(TweakError::Debloat(_))));
    assert!(results[0]
        .as_ref()
        .unwrap_err()
        .to_string()
        .contains("irreversible"));
    assert!(matches!(results[1], Err(TweakError::Safety(_))));
    assert!(matches!(results[2], Err(TweakError::Safety(_))));
    assert!(matches!(results[3], Err(TweakError::Debloat(_))));
}

#[test]
fn test_get_system32_exe_rejects_traversal_absolute_and_empty_inputs() {
    let malicious = [
        "",
        "   ",
        "..\x5cexplorer.exe",
        "..\\..\\Windows\\notepad.exe",
        "../explorer.exe",
        r"C:\Windows\System32\cmd.exe",
        r"C:\Windows\explorer.exe",
        r"\\server\share\evil.exe",
        "cmd.exe\0.txt",
    ];

    for input in malicious {
        let res = get_system32_exe(input);
        assert!(
            matches!(res, Err(TweakError::Safety(_))),
            "Expected TweakError::Safety for get_system32_exe({:?}), got {:?}",
            input,
            res
        );
    }

    // Valid trusted executables still resolve inside System32
    let cmd = get_system32_exe("cmd.exe").unwrap();
    assert!(cmd.is_file());
    let ps = get_system32_exe("powershell").unwrap();
    assert!(ps.is_file());
}

// =========================================================================
// 7. PowerShell Injection, Unicode Quote Breakout & Snapshot Validation
// =========================================================================

#[test]
fn test_powershell_unicode_quotes_and_metacharacters_rejected() {
    use win_tweak_core::network::{restore_dns_interface, restore_doh_server};
    use win_tweak_core::{
        create_system_restore_point, is_valid_powershell_safe_str, models::DohSnapshotEntry,
    };

    let payloads = [
        "",
        "Ethernet'; calc.exe #",
        "Ethernet\u{2018}; calc.exe #",
        "Ethernet\u{2019}; calc.exe #",
        "Ethernet\u{201A}; calc.exe #",
        "Ethernet\u{201B}; calc.exe #",
        "Ethernet$(whoami)",
        "Ethernet`nwhoami",
        "Ethernet|calc",
        "Ethernet&calc",
        "Ethernet\0Null",
        "Ethernet\r\ncalc",
    ];

    for payload in payloads {
        assert!(
            !is_valid_powershell_safe_str(payload),
            "Payload {:?} must be rejected by is_valid_powershell_safe_str",
            payload
        );

        let dns_res = restore_dns_interface(payload, true, &[]);
        assert!(
            matches!(dns_res, Err(TweakError::Safety(_))),
            "restore_dns_interface must reject {:?} with Safety error, got {:?}",
            payload,
            dns_res
        );

        let rp_res = create_system_restore_point(payload);
        assert!(
            matches!(
                rp_res,
                Err(TweakError::Safety(_)) | Err(TweakError::AccessDenied)
            ),
            "create_system_restore_point must fail closed on {:?}, got {:?}",
            payload,
            rp_res
        );
    }

    // Valid adapter aliases pass
    assert!(is_valid_powershell_safe_str("Ethernet"));
    assert!(is_valid_powershell_safe_str("Wi-Fi"));
    assert!(is_valid_powershell_safe_str("vEthernet (Default Switch)"));

    // Invalid DNS server IPs rejected even with valid alias
    let bad_ip_res = restore_dns_interface(
        "Ethernet",
        false,
        &["1.1.1.1\u{2019}; calc.exe #".to_string()],
    );
    assert!(matches!(bad_ip_res, Err(TweakError::Safety(_))));

    // Malicious DoH server IP & template rejected
    let bad_doh_ip = DohSnapshotEntry {
        server_address: "1.1.1.1\u{2019}; calc #".to_string(),
        doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
        auto_upgrade: true,
        allow_fallback_to_udp: false,
        exists: true,
        owners: vec!["doh_encrypted".to_string()],
    };
    assert!(matches!(
        restore_doh_server(&bad_doh_ip),
        Err(TweakError::Safety(_))
    ));

    let bad_doh_tpl = DohSnapshotEntry {
        server_address: "1.1.1.1".to_string(),
        doh_template: "https://evil.example/q\u{2019};calc".to_string(),
        auto_upgrade: true,
        allow_fallback_to_udp: false,
        exists: true,
        owners: vec!["doh_encrypted".to_string()],
    };
    assert!(matches!(
        restore_doh_server(&bad_doh_tpl),
        Err(TweakError::Safety(_))
    ));

    // Malicious AppX manifest path & family name rejected
    let tmp = tempdir().unwrap();
    let fake_manifest = tmp.path().join("AppxManifest.xml");
    fs::write(&fake_manifest, "<Package/>").unwrap();
    let bad_appx_manifest = AppxSnapshotEntry {
        package_name: "Microsoft.BingNews".to_string(),
        package_family_name: "Microsoft.BingNews_8wekyb3d8bbwe".to_string(),
        is_provisioned: false,
        manifest_path: Some(fake_manifest.to_string_lossy().to_string()),
        owners: vec!["debloat".to_string()],
    };
    assert!(matches!(
        restore_appx_package(&bad_appx_manifest),
        Err(TweakError::Safety(_))
    ));

    let bad_appx_family = AppxSnapshotEntry {
        package_name: "Microsoft.BingNews".to_string(),
        package_family_name: "Pkg\u{2019}; calc #".to_string(),
        is_provisioned: false,
        manifest_path: None,
        owners: vec!["debloat".to_string()],
    };
    assert!(matches!(
        restore_appx_package(&bad_appx_family),
        Err(TweakError::Safety(_))
    ));

    // Snapshot pre-validation rejects malicious DNS, DoH, and AppX entries before execution
    let mut bad_snap = Snapshot {
        options: vec!["dns_cf".to_string()],
        ..Snapshot::default()
    };
    bad_snap.dns.insert(
        "evil".to_string(),
        DnsSnapshotEntry {
            interface_alias: "Ethernet\u{2019}; calc".to_string(),
            interface_guid: String::new(),
            address_family: "IPv4".to_string(),
            automatic: false,
            server_addresses: vec!["1.1.1.1".to_string()],
            owners: vec!["dns_cf".to_string()],
        },
    );
    assert!(Journal::validate_snapshot_for_restore(&bad_snap, &[]).is_err());

    let mut bad_doh_snap = Snapshot {
        options: vec!["doh_encrypted".to_string()],
        ..Snapshot::default()
    };
    bad_doh_snap.doh.insert("1.1.1.1".to_string(), bad_doh_tpl);
    assert!(Journal::validate_snapshot_for_restore(&bad_doh_snap, &[]).is_err());

    let mut bad_appx_snap = Snapshot {
        options: vec!["debloat".to_string()],
        ..Snapshot::default()
    };
    bad_appx_snap
        .appx
        .insert("evil".to_string(), bad_appx_family);
    assert!(Journal::validate_snapshot_for_restore(&bad_appx_snap, &[]).is_err());
}

#[test]
fn test_appx_manifest_static_validation_allows_missing_and_secondary_drive_but_rejects_tampering() {
    use win_tweak_core::{
        classify_appx_manifest_path, is_safe_appx_manifest_path_static, AppxManifestPathStatus,
    };

    let program_files =
        std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());

    let missing_winapps = format!(
        r"{}\WindowsApps\Microsoft.NonExistentApp_1.0.0.0_x64__8wekyb3d8bbwe\AppxManifest.xml",
        program_files.trim_end_matches('\\')
    );
    let missing_sysapps = format!(
        r"{}\SystemApps\Microsoft.NonExistentSystemApp_8wekyb3d8bbwe\AppxManifest.xml",
        system_root.trim_end_matches('\\')
    );
    let secondary_drive_manifest =
        r"D:\WindowsApps\Microsoft.SecondaryApp_1.0.0.0_x64__8wekyb3d8bbwe\AppxManifest.xml"
            .to_string();

    for trusted_static in [
        &missing_winapps,
        &missing_sysapps,
        &secondary_drive_manifest,
    ] {
        assert!(
            is_safe_appx_manifest_path_static(Path::new(trusted_static)),
            "Expected static validation to accept {:?}",
            trusted_static
        );
    }

    // Live missing-manifest classification uses standard system roots so the test
    // does not depend on the host machine's D: drive layout (e.g. a D:\WindowsApps junction).
    for trusted_missing in [&missing_winapps, &missing_sysapps] {
        assert_eq!(
            classify_appx_manifest_path(Path::new(trusted_missing)),
            AppxManifestPathStatus::MissingInTrustedRoot,
            "Expected MissingInTrustedRoot for {:?}",
            trusted_missing
        );
    }

    // Snapshot with missing trusted manifests (including empty family)
    // must pass pre-restore validation so unrelated tweaks are not aborted.
    let mut snap = Snapshot {
        options: vec!["debloat".to_string()],
        ..Snapshot::default()
    };
    snap.appx.insert(
        "Microsoft.NonExistentApp_1.0.0.0_x64__8wekyb3d8bbwe".to_string(),
        AppxSnapshotEntry {
            package_name: "Microsoft.NonExistentApp_1.0.0.0_x64__8wekyb3d8bbwe".to_string(),
            package_family_name: "Microsoft.NonExistentApp_8wekyb3d8bbwe".to_string(),
            is_provisioned: false,
            manifest_path: Some(missing_winapps.clone()),
            owners: vec!["debloat".to_string()],
        },
    );
    snap.appx.insert(
        "Microsoft.EmptyFamilyApp_1.0.0.0_x64__8wekyb3d8bbwe".to_string(),
        AppxSnapshotEntry {
            package_name: "Microsoft.EmptyFamilyApp_1.0.0.0_x64__8wekyb3d8bbwe".to_string(),
            package_family_name: String::new(),
            is_provisioned: false,
            manifest_path: Some(missing_sysapps.clone()),
            owners: vec!["debloat".to_string()],
        },
    );
    assert!(
        Journal::validate_snapshot_for_restore(&snap, &[]).is_ok(),
        "Snapshot with missing manifests under trusted roots must pass pre-restore validation"
    );

    // Missing manifest + empty family fails only that entry with TweakError::Debloat
    // (and spawns no PowerShell process since there are zero runnable entries).
    let empty_family_entry = AppxSnapshotEntry {
        package_name: "Microsoft.EmptyFamilyApp_1.0.0.0_x64__8wekyb3d8bbwe".to_string(),
        package_family_name: String::new(),
        is_provisioned: false,
        manifest_path: Some(missing_sysapps),
        owners: vec!["debloat".to_string()],
    };
    let empty_family_res = restore_appx_packages(&[empty_family_entry]);
    assert_eq!(empty_family_res.len(), 1);
    assert!(matches!(empty_family_res[0], Err(TweakError::Debloat(_))));

    // Tampered manifest paths must fail pre-restore validation with TweakError::Journal
    // and fail restore_appx_packages with TweakError::Safety without spawning PowerShell.
    let tampered_paths = [
        r"C:\Temp\AppxManifest.xml",
        r"C:\Program Files\WindowsApps\..\Temp\AppxManifest.xml",
        r"D:\WindowsApps\..\Temp\AppxManifest.xml",
        r"\\server\share\WindowsApps\Pkg\AppxManifest.xml",
    ];
    for tampered in tampered_paths {
        assert!(!is_safe_appx_manifest_path_static(Path::new(tampered)));
        assert_eq!(
            classify_appx_manifest_path(Path::new(tampered)),
            AppxManifestPathStatus::Unsafe
        );

        let entry = AppxSnapshotEntry {
            package_name: "Microsoft.BingNews".to_string(),
            package_family_name: "Microsoft.BingNews_8wekyb3d8bbwe".to_string(),
            is_provisioned: false,
            manifest_path: Some(tampered.to_string()),
            owners: vec!["debloat".to_string()],
        };

        let mut bad_snap = Snapshot {
            options: vec!["debloat".to_string()],
            ..Snapshot::default()
        };
        bad_snap.appx.insert("evil".to_string(), entry.clone());
        assert!(
            matches!(
                Journal::validate_snapshot_for_restore(&bad_snap, &[]),
                Err(TweakError::Journal(_))
            ),
            "Expected TweakError::Journal for tampered manifest {:?}",
            tampered
        );

        let restore_res = restore_appx_packages(&[entry]);
        assert_eq!(restore_res.len(), 1);
        assert!(
            matches!(restore_res[0], Err(TweakError::Safety(_))),
            "Expected TweakError::Safety for tampered manifest {:?}",
            tampered
        );
    }
}

// =========================================================================
// 8. Explorer Context Menu Hardening Audit
// =========================================================================

#[test]
fn test_contextmenu_tweak_eliminates_shell_injection_and_uses_qualified_paths() {
    let report = win_tweak_core::presets::diff_keys(&["contextmenu".to_string()], false)
        .expect("contextmenu dry-run diff must succeed");
    assert!(!report.items.is_empty());

    let mut saw_open_ps_cmd = false;
    let mut saw_take_ownership_cmd = false;

    for item in &report.items {
        let path_lower = item.path.to_ascii_lowercase();
        if path_lower.ends_with("\\command") {
            let cmd = item
                .proposed_value
                .as_str()
                .expect("command registry value must be a string");
            assert_eq!(
                item.kind, "ExpandString",
                "Command entry {} must use ExpandString for %SystemRoot% expansion",
                item.path
            );
            assert!(
                cmd.contains("%SystemRoot%\\System32\\"),
                "Command entry {} must reference a fully-qualified %SystemRoot%\\System32 binary, got: {}",
                item.path,
                cmd
            );
            assert!(
                !cmd.contains("cmd.exe /c") && !cmd.contains("cmd /c"),
                "Command entry {} must not invoke cmd.exe /c: {}",
                item.path,
                cmd
            );

            if path_lower.contains("openpsadmin") {
                saw_open_ps_cmd = true;
                assert!(
                    !cmd.contains("%V") && !cmd.contains("%1"),
                    "OpenPSAdmin must not interpolate raw %V/%1 into PowerShell -Command: {}",
                    cmd
                );
            }
            if path_lower.contains("takeownership") {
                saw_take_ownership_cmd = true;
                assert!(
                    cmd.contains("*S-1-5-32-544:F"),
                    "TakeOwnership must use locale-independent Administrators SID *S-1-5-32-544:F, got: {}",
                    cmd
                );
                assert!(
                    !cmd.to_ascii_lowercase().contains("administrators:f"),
                    "TakeOwnership must not hardcode English group name administrators:F: {}",
                    cmd
                );
            }
        }
    }

    assert!(saw_open_ps_cmd, "Expected OpenPSAdmin command entry");
    assert!(
        saw_take_ownership_cmd,
        "Expected TakeOwnership command entry"
    );
}

// =========================================================================
// 9. BCD & Powercfg Argument Injection Defense
// =========================================================================

#[test]
fn test_bcd_and_power_reject_argument_injection_and_security_bypass() {
    use win_tweak_core::bcd::{delete_bcd_value, set_bcd_value};
    use win_tweak_core::models::PowerSettingEntry;
    use win_tweak_core::power::{
        delete_power_scheme, get_power_setting_value, restore_power_setting,
        set_active_power_scheme, set_power_value,
    };
    use win_tweak_core::{is_valid_bcd_element, is_valid_bcd_setting, is_valid_bcd_value};

    for bad_elem in [
        "/import",
        "-export",
        "testsigning",
        "TESTSIGNING",
        "nointegritychecks",
        "disable_integrity_checks",
        "debug",
        "bootdebug",
        "loadoptions",
        "noexecute",
        "0x16000049",
        "0x16000048",
        "0x260000A0",
        "0x25000020",
        "nx",
        "NX",
        "hypervisorlaunchtype",
        "vsmlaunchtype",
        "flightsigning",
        "kernel",
        "hal",
        "path",
        "useplatformclock",
        "bad elem",
        "",
    ] {
        assert!(
            !is_valid_bcd_element(bad_elem),
            "is_valid_bcd_element must reject element {:?}",
            bad_elem
        );
        assert!(
            !is_valid_bcd_setting(bad_elem, "yes"),
            "is_valid_bcd_setting must reject element {:?}",
            bad_elem
        );
        assert!(
            matches!(set_bcd_value(bad_elem, "yes"), Err(TweakError::Safety(_))),
            "set_bcd_value must reject element {:?}",
            bad_elem
        );
        assert!(
            matches!(delete_bcd_value(bad_elem), Err(TweakError::Safety(_))),
            "delete_bcd_value must reject element {:?}",
            bad_elem
        );
    }

    for bad_val in [
        "/import",
        "-f",
        "yes; calc",
        "",
        "bad value",
        "OptOut",
        "AlwaysOff",
        "1",
        "0",
        "yes ",
    ] {
        assert!(
            !is_valid_bcd_value(bad_val),
            "is_valid_bcd_value must reject value {:?}",
            bad_val
        );
        assert!(
            !is_valid_bcd_setting("disabledynamictick", bad_val),
            "is_valid_bcd_setting must reject value {:?}",
            bad_val
        );
        assert!(
            matches!(
                set_bcd_value("disabledynamictick", bad_val),
                Err(TweakError::Safety(_))
            ),
            "set_bcd_value must reject value {:?}",
            bad_val
        );
    }

    for good_elem in [
        "disabledynamictick",
        "DisableDynamicTick",
        "DISABLEDYNAMICTICK",
    ] {
        assert!(
            is_valid_bcd_element(good_elem),
            "is_valid_bcd_element must accept allowlisted element {:?}",
            good_elem
        );
        for good_val in ["yes", "no", "Yes", "No", "true", "false", "on", "off"] {
            assert!(
                is_valid_bcd_value(good_val),
                "is_valid_bcd_value must accept allowlisted value {:?}",
                good_val
            );
            assert!(
                is_valid_bcd_setting(good_elem, good_val),
                "is_valid_bcd_setting must accept ({:?}, {:?})",
                good_elem,
                good_val
            );
        }
    }

    let tmp_bcd = tempdir().unwrap();
    let bcd_journal = Journal::new(Some(tmp_bcd.path().join("snapshots"))).unwrap();
    for bad_elem in [
        "0x16000049",
        "0x16000048",
        "nx",
        "hypervisorlaunchtype",
        "kernel",
    ] {
        assert!(
            matches!(
                bcd_journal.save_bcd_original_state(bad_elem),
                Err(TweakError::Safety(_))
            ),
            "Journal::save_bcd_original_state must reject element {:?}",
            bad_elem
        );
    }

    let valid_guid = "54533251-82be-4824-96c1-47b60b740d00";
    for bad_guid in [
        "/hibernate",
        "-import",
        "not-a-guid",
        "..\\..\\Control\\Lsa",
        "54533251-82be-4824-96c1-47b60b740d0g",
        "",
    ] {
        assert!(matches!(
            set_active_power_scheme(bad_guid),
            Err(TweakError::Safety(_))
        ));
        assert!(matches!(
            delete_power_scheme(bad_guid),
            Err(TweakError::Safety(_))
        ));
        assert!(matches!(
            get_power_setting_value(bad_guid, valid_guid, valid_guid),
            Err(TweakError::Safety(_))
        ));
        assert!(matches!(
            set_power_value(bad_guid, valid_guid, 100),
            Err(TweakError::Safety(_))
        ));
        let bad_entry = PowerSettingEntry {
            scheme_guid: bad_guid.to_string(),
            subgroup_guid: valid_guid.to_string(),
            setting_guid: valid_guid.to_string(),
            ac_value_index: Some(100),
            dc_value_index: None,
            exists: true,
            owners: vec!["cpu_unpark".to_string()],
        };
        assert!(matches!(
            restore_power_setting(&bad_entry),
            Err(TweakError::Safety(_))
        ));
    }
}

// =========================================================================
// 10. Journal Rollback Boundary & Oversized Snapshot Protections
// =========================================================================

#[test]
fn test_journal_rollback_rejects_escape_moves_bad_services_protected_reg_and_oversized() {
    use win_tweak_core::models::{BcdSnapshotEntry, PowerSnapshot, ServiceSnapshotEntry};

    // 1. file_moves outside Startup directory must be rejected
    let mut outside_move = Snapshot {
        options: vec!["startup_item:hijack".to_string()],
        ..Snapshot::default()
    };
    outside_move.file_moves.insert(
        "hijack".to_string(),
        FileMoveSnapshotEntry {
            source: r"C:\Windows\System32\hijack.dll".to_string(),
            destination: r"C:\Users\Public\payload.dll".to_string(),
            owners: vec!["startup_item:hijack".to_string()],
        },
    );
    assert!(Journal::validate_snapshot_for_restore(&outside_move, &[]).is_err());

    // 2. Service name traversal and invalid start_mode (0/1 boot/system) must be rejected
    let mut bad_svc_name = Snapshot {
        options: vec!["services".to_string()],
        ..Snapshot::default()
    };
    bad_svc_name.services.insert(
        "bad".to_string(),
        ServiceSnapshotEntry {
            name: "WinDefend\\Parameters".to_string(),
            start_mode: "3".to_string(),
            status: "Stopped".to_string(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["services".to_string()],
        },
    );
    assert!(Journal::validate_snapshot_for_restore(&bad_svc_name, &[]).is_err());

    let mut bad_svc_mode = Snapshot {
        options: vec!["services".to_string()],
        ..Snapshot::default()
    };
    bad_svc_mode.services.insert(
        "DiagTrack".to_string(),
        ServiceSnapshotEntry {
            name: "DiagTrack".to_string(),
            start_mode: "0".to_string(), // SERVICE_BOOT_START disallowed
            status: "Stopped".to_string(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["services".to_string()],
        },
    );
    assert!(Journal::validate_snapshot_for_restore(&bad_svc_mode, &[]).is_err());

    // 3. Protected registry subpaths (SAM / SECURITY) rejected in pre-validation
    for protected_reg in ["HKLM:\\SAM\\Domains\\Account", "HKLM:\\SECURITY\\Policy"] {
        let mut bad_reg = Snapshot {
            options: vec!["safe".to_string()],
            ..Snapshot::default()
        };
        bad_reg.registry.insert(
            canonical_registry_id(protected_reg, "Val"),
            RegistrySnapshotEntry {
                path: protected_reg.to_string(),
                name: "Val".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(json!(1)),
                owners: vec!["safe".to_string()],
            },
        );
        assert!(
            Journal::validate_snapshot_for_restore(&bad_reg, &[]).is_err(),
            "Protected registry path {} must be rejected by validate_snapshot_for_restore",
            protected_reg
        );
    }

    // 4. Malicious BCD & Power snapshot entries rejected in pre-validation
    for bad_bcd_elem in [
        "testsigning",
        "0x16000049",
        "0x16000048",
        "0x260000A0",
        "0x25000020",
        "nx",
        "hypervisorlaunchtype",
        "vsmlaunchtype",
        "flightsigning",
        "kernel",
        "hal",
        "path",
    ] {
        let mut bad_bcd = Snapshot {
            options: vec!["timerres".to_string()],
            ..Snapshot::default()
        };
        bad_bcd.bcd.insert(
            bad_bcd_elem.to_string(),
            BcdSnapshotEntry {
                name: bad_bcd_elem.to_string(),
                exists: true,
                value: Some("on".to_string()),
                owners: vec!["timerres".to_string()],
            },
        );
        assert!(
            matches!(
                Journal::validate_snapshot_for_restore(&bad_bcd, &[]),
                Err(TweakError::Journal(_))
            ),
            "validate_snapshot_for_restore must reject non-allowlisted BCD element {:?}",
            bad_bcd_elem
        );
    }

    let mut bad_bcd_val = Snapshot {
        options: vec!["timerres".to_string()],
        ..Snapshot::default()
    };
    bad_bcd_val.bcd.insert(
        "disabledynamictick".to_string(),
        BcdSnapshotEntry {
            name: "disabledynamictick".to_string(),
            exists: true,
            value: Some("OptOut".to_string()),
            owners: vec!["timerres".to_string()],
        },
    );
    assert!(matches!(
        Journal::validate_snapshot_for_restore(&bad_bcd_val, &[]),
        Err(TweakError::Journal(_))
    ));

    for valid_val in ["yes", "no", "Yes", "No"] {
        let mut good_bcd = Snapshot {
            options: vec!["timerres".to_string()],
            ..Snapshot::default()
        };
        good_bcd.bcd.insert(
            "disabledynamictick".to_string(),
            BcdSnapshotEntry {
                name: "disabledynamictick".to_string(),
                exists: true,
                value: Some(valid_val.to_string()),
                owners: vec!["timerres".to_string()],
            },
        );
        assert!(
            Journal::validate_snapshot_for_restore(&good_bcd, &[]).is_ok(),
            "validate_snapshot_for_restore must accept disabledynamictick={:?}",
            valid_val
        );
    }

    let bad_power = Snapshot {
        options: vec!["cpu_unpark".to_string()],
        power: Some(PowerSnapshot {
            scheme: "/hibernate".to_string(),
            created_schemes: Vec::new(),
            settings: Default::default(),
            owners: vec!["cpu_unpark".to_string()],
        }),
        ..Snapshot::default()
    };
    assert!(Journal::validate_snapshot_for_restore(&bad_power, &[]).is_err());

    // 5. Oversized snapshot (> 16 MB) rejected cleanly without unbounded parsing
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let _journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let huge_snap = snap_dir.join("snapshot_oversized.json");
    fs::write(&huge_snap, vec![b' '; 16 * 1024 * 1024 + 64]).unwrap();
    let res = Journal::read_json_snapshot(&huge_snap);
    assert!(
        res.is_err(),
        "Oversized snapshot (>16 MB) must be rejected by read_json_snapshot"
    );
}

// =========================================================================
// 11. Startup Allowlist, Self-Rename & Reparse Point Protections
// =========================================================================

#[test]
fn test_startup_rejects_arbitrary_run_key_self_rename_and_junctions() {
    let _env_lock = ENV_MUTEX.lock().unwrap();
    let tmp = tempdir().unwrap();
    let fake_appdata = tmp.path().join("AppData");
    let startup_dir = fake_appdata.join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
    let outside_dir = tmp.path().join("Outside");
    fs::create_dir_all(&startup_dir).unwrap();
    fs::create_dir_all(&outside_dir).unwrap();

    let _guard = EnvGuard::set("APPDATA", &fake_appdata);
    let journal = Journal::new(Some(tmp.path().join("journal"))).unwrap();

    // 1. Arbitrary reg_path with "Run" in location must be rejected
    let arbitrary_run = StartupProgram {
        name: "EvilPolicy".to_string(),
        command: "calc.exe".to_string(),
        command_kind: "String".to_string(),
        location: "HKLM Run".to_string(),
        reg_path: "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender".to_string(),
        enabled: true,
    };
    assert!(matches!(
        set_startup_program_state(&arbitrary_run, false, &journal),
        Err(TweakError::Safety(_))
    ));

    // 2. Targeting the Startup directory itself must be rejected
    let self_dir_item = StartupProgram {
        name: "Startup".to_string(),
        command: startup_dir.to_string_lossy().to_string(),
        command_kind: "File".to_string(),
        location: "Startup Folder".to_string(),
        reg_path: startup_dir.to_string_lossy().to_string(),
        enabled: true,
    };
    assert!(matches!(
        set_startup_program_state_with_dir(&self_dir_item, false, &journal, &startup_dir),
        Err(TweakError::Safety(_))
    ));

    // 3. Reparse point / junction inside Startup Folder must be rejected
    let junction_inside = startup_dir.join("evil_link");
    assert!(create_junction(&junction_inside, &outside_dir));
    let junction_item = StartupProgram {
        name: "evil_link".to_string(),
        command: junction_inside.to_string_lossy().to_string(),
        command_kind: "File".to_string(),
        location: "Startup Folder".to_string(),
        reg_path: junction_inside.to_string_lossy().to_string(),
        enabled: true,
    };
    let res_j = set_startup_program_state_with_dir(&junction_item, false, &journal, &startup_dir);
    let _ = fs::remove_dir(&junction_inside);
    assert!(matches!(res_j, Err(TweakError::Safety(_))));
}

#[test]
fn test_startup_toggle_and_rollback_reject_ancestor_junctions() {
    let tmp = tempdir().unwrap();
    let start_menu = tmp
        .path()
        .join("FakeAppData\\Microsoft\\Windows\\Start Menu");
    fs::create_dir_all(&start_menu).unwrap();

    let outside_programs = tmp.path().join("OutsidePrograms");
    let outside_startup = outside_programs.join("Startup");
    fs::create_dir_all(&outside_startup).unwrap();

    let real_file = outside_startup.join("victim.lnk");
    let disabled_file = outside_startup.join("victim.lnk.disabled");
    fs::write(&real_file, b"original_lnk").unwrap();
    fs::write(&disabled_file, b"disabled_lnk").unwrap();

    // Replace ancestor `Programs` with a junction pointing outside the profile tree
    let programs_junction = start_menu.join("Programs");
    assert!(create_junction(&programs_junction, &outside_programs));

    let startup_via_junction = programs_junction.join("Startup");
    let item_via_junction = startup_via_junction.join("victim.lnk");
    let disabled_via_junction = startup_via_junction.join("victim.lnk.disabled");

    let journal_dir = tmp.path().join("journal");
    let journal = Journal::new(Some(journal_dir.clone())).unwrap();

    // 1. Toggling a startup item through an ancestor junction must fail with Safety
    let toggle_item = StartupProgram {
        name: "victim.lnk".to_string(),
        command: item_via_junction.to_string_lossy().to_string(),
        command_kind: "File".to_string(),
        location: "Startup Folder".to_string(),
        reg_path: item_via_junction.to_string_lossy().to_string(),
        enabled: true,
    };
    let res_toggle =
        set_startup_program_state_with_dir(&toggle_item, false, &journal, &startup_via_junction);
    assert!(
        matches!(res_toggle, Err(TweakError::Safety(_))),
        "Ancestor junction above Startup must be rejected during toggle, got {:?}",
        res_toggle
    );
    assert!(real_file.exists());

    // 2. Snapshot FileMove rollback through an ancestor junction must fail without modifying files
    let mut snap = Snapshot {
        version: 3,
        created_at: "2026-12-10T00:00:00Z".to_string(),
        status: "Completed".to_string(),
        options: vec!["startup_item:victim.lnk".to_string()],
        ..Snapshot::default()
    };
    snap.file_moves.insert(
        item_via_junction.to_string_lossy().to_string(),
        FileMoveSnapshotEntry {
            source: item_via_junction.to_string_lossy().to_string(),
            destination: disabled_via_junction.to_string_lossy().to_string(),
            owners: vec!["startup_item:victim.lnk".to_string()],
        },
    );
    let snap_path = journal_dir.join("snapshot_20261210_120000_000_anc_junction.json");
    fs::write(&snap_path, serde_json::to_string_pretty(&snap).unwrap()).unwrap();

    let res_rollback =
        journal.restore_snapshot_with_startup_dir(&snap_path, &[], &startup_via_junction);
    assert!(
        res_rollback.is_err(),
        "Ancestor junction above Startup must be rejected during rollback"
    );
    assert_eq!(fs::read(&real_file).unwrap(), b"original_lnk");
    assert_eq!(fs::read(&disabled_file).unwrap(), b"disabled_lnk");

    let _ = fs::remove_dir(&programs_junction);
}

#[test]
fn test_startup_directory_handle_lock_blocks_renaming_startup() {
    let tmp = tempdir().unwrap();
    let programs_dir = tmp
        .path()
        .join("FakeAppData\\Microsoft\\Windows\\Start Menu\\Programs");
    let startup_dir = programs_dir.join("Startup");
    fs::create_dir_all(&startup_dir).unwrap();

    // Hold verified non-FILE_SHARE_DELETE handles on Startup and its ancestor Programs
    let startup_handle = open_verified_dir_handle(&startup_dir).unwrap();
    let programs_handle = open_verified_dir_handle(&programs_dir).unwrap();

    let swapped_startup = programs_dir.join("Startup_Swapped");
    assert!(
        fs::rename(&startup_dir, &swapped_startup).is_err(),
        "Renaming Startup must be blocked while the verified directory handle lock is held"
    );

    let swapped_programs = tmp
        .path()
        .join("FakeAppData\\Microsoft\\Windows\\Start Menu\\Programs_Swapped");
    assert!(
        fs::rename(&programs_dir, &swapped_programs).is_err(),
        "Renaming ancestor directory must be blocked while the verified directory handle lock is held"
    );

    drop(startup_handle);
    drop(programs_handle);

    fs::rename(&startup_dir, &swapped_startup).unwrap();
    assert!(swapped_startup.exists());
}

#[test]
fn test_startup_rollback_refuses_to_overwrite_existing_src_path() {
    let tmp = tempdir().unwrap();
    let startup_dir = tmp
        .path()
        .join("FakeAppData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup");
    fs::create_dir_all(&startup_dir).unwrap();

    let src_path = startup_dir.join("guarded.lnk");
    let dst_path = startup_dir.join("guarded.lnk.disabled");
    fs::write(&src_path, b"existing_active_file").unwrap();
    fs::write(&dst_path, b"disabled_backup_file").unwrap();

    let journal_dir = tmp.path().join("journal");
    let journal = Journal::new(Some(journal_dir.clone())).unwrap();

    let mut snap = Snapshot {
        version: 3,
        created_at: "2026-12-10T00:00:00Z".to_string(),
        status: "Completed".to_string(),
        options: vec!["startup_item:guarded.lnk".to_string()],
        ..Snapshot::default()
    };
    snap.file_moves.insert(
        src_path.to_string_lossy().to_string(),
        FileMoveSnapshotEntry {
            source: src_path.to_string_lossy().to_string(),
            destination: dst_path.to_string_lossy().to_string(),
            owners: vec!["startup_item:guarded.lnk".to_string()],
        },
    );
    let snap_path = journal_dir.join("snapshot_20261210_120000_000_no_overwrite.json");
    fs::write(&snap_path, serde_json::to_string_pretty(&snap).unwrap()).unwrap();

    let res = journal.restore_snapshot_with_startup_dir(&snap_path, &[], &startup_dir);
    assert!(
        res.is_err(),
        "Rollback must fail instead of overwriting an existing file at src_path"
    );
    assert_eq!(fs::read(&src_path).unwrap(), b"existing_active_file");
    assert_eq!(fs::read(&dst_path).unwrap(), b"disabled_backup_file");
}

// =========================================================================
// 12. Cleaner Edge Cases & Registry Coercion / Protected Branch Guards
// =========================================================================

#[test]
fn test_cleaner_rejects_unc_subpath_nul_dangling_junction_and_case_mismatched_protected() {
    // 1. UNC subpath, device paths, and NUL bytes rejected
    for bad in [
        r"\\server\share\subdir",
        r"//server/share/subdir",
        r"\\.\C:\Temp",
        r"\\?\C:\Temp",
        "C:\\Temp\\foo\0bar",
    ] {
        assert!(
            matches!(
                validate_safe_cleanup_path(Path::new(bad)),
                Err(TweakError::Safety(_))
            ),
            "Expected Safety error for {:?}",
            bad
        );
    }

    // 2. Dangling junction (exists() == false, is_reparse_point() == true) must be rejected
    let tmp = tempdir().unwrap();
    let ephemeral_target = tmp.path().join("ephemeral_target");
    let dangling_junction = tmp.path().join("dangling_junction");
    fs::create_dir_all(&ephemeral_target).unwrap();
    assert!(create_junction(&dangling_junction, &ephemeral_target));
    fs::remove_dir(&ephemeral_target).unwrap();
    assert!(!dangling_junction.exists());

    assert!(matches!(
        validate_safe_cleanup_path(&dangling_junction),
        Err(TweakError::Safety(_))
    ));
    assert!(matches!(
        clear_safe_directory(&dangling_junction),
        Err(TweakError::Safety(_))
    ));
    let _ = fs::remove_dir(&dangling_junction);

    // 3. Case-mismatched non-existent protected subpath must still be rejected
    if let Ok(up) = std::env::var("USERPROFILE") {
        let lower_backup_sub = format!(
            "{}\\windowstweaktool_backup\\nonexistent_sub_999",
            up.to_ascii_lowercase()
        );
        assert!(
            matches!(
                validate_safe_cleanup_path(Path::new(&lower_backup_sub)),
                Err(TweakError::Safety(_))
            ),
            "Case-mismatched non-existent backup subpath must be rejected: {}",
            lower_backup_sub
        );
    }
}

#[test]
fn test_registry_blocks_protected_branch_delete_and_invalid_numeric_coercion() {
    // Protected branch deletion rejected
    for protected in [
        "HKLM:\\SAM\\Test",
        "HKLM:\\SECURITY\\Test",
        "HKLM:\\HARDWARE\\Test",
    ] {
        assert!(
            matches!(
                reg_remove_key_if_empty(protected),
                Err(TweakError::Safety(_))
            ),
            "reg_remove_key_if_empty must reject protected branch {}",
            protected
        );
    }

    // Invalid DWord / QWord string coercion must return Err instead of silently writing 0
    let mut guard = TestRegKeyGuard::new("bad_numeric");
    guard.track_value("BadDword");
    guard.track_value("BadQword");
    assert!(reg_set_raw(&guard.path, "BadDword", &json!("not_a_number"), "DWord").is_err());
    assert!(reg_set_raw(&guard.path, "BadDword", &json!("0xZZZZ"), "DWord").is_err());
    assert!(reg_set_raw(&guard.path, "BadQword", &json!("not_a_number"), "QWord").is_err());
    assert!(reg_set_raw(&guard.path, "BadQword", &json!({}), "QWord").is_err());
}

// =========================================================================
// 13. Maintenance, Profiles, Crypto & Hardware Bounds Hardening
// =========================================================================

#[test]
fn test_winget_injection_html_escaping_profile_limits_and_crypto_ct() {
    use win_tweak_core::crypto::{compute_sha256, constant_time_hex_eq, verify_sha256};
    use win_tweak_core::maintenance::{
        export_html_benchmark_report, html_escape, install_selected_winget_apps,
        is_valid_winget_app_id,
    };

    // 1. WinGet flag injection rejected before spawning any process
    for bad_id in [
        "--override",
        "-m",
        "--source",
        "7zip.7zip --override calc",
        "../evil.pkg",
        "no_dot_id",
        "",
    ] {
        assert!(!is_valid_winget_app_id(bad_id));
        assert!(
            matches!(
                install_selected_winget_apps(&[bad_id.to_string()]),
                Err(TweakError::Safety(_))
            ),
            "install_selected_winget_apps must reject {:?}",
            bad_id
        );
    }
    assert!(is_valid_winget_app_id("7zip.7zip"));
    assert!(is_valid_winget_app_id("Notepad++.Notepad++"));
    assert!(is_valid_winget_app_id("Microsoft.VCRedist.2015+.x64"));

    // 2. HTML escaping neutralizes XSS characters & HTML report rejects reparse output dir
    let escaped = html_escape("<script>alert(\"x\" & 'y')</script>");
    assert_eq!(
        escaped,
        "&lt;script&gt;alert(&quot;x&quot; &amp; &#39;y&#39;)&lt;/script&gt;"
    );

    let tmp = tempdir().unwrap();
    let real_out = tmp.path().join("real_reports");
    let link_out = tmp.path().join("link_reports");
    fs::create_dir_all(&real_out).unwrap();
    assert!(create_junction(&link_out, &real_out));
    assert!(matches!(
        export_html_benchmark_report(&link_out, false),
        Err(TweakError::Safety(_))
    ));
    let _ = fs::remove_dir(&link_out);

    // 3. Oversized profile (>256 KB) and >128-key profile rejected
    let huge_profile = tmp.path().join("oversized_profile.json");
    fs::write(&huge_profile, vec![b' '; 256 * 1024 + 64]).unwrap();
    assert!(import_profile_with_info(&huge_profile).is_err());

    let too_many_keys: Vec<String> = (0..129).map(|i| format!("key_{}", i)).collect();
    let many_keys_path = tmp.path().join("too_many_keys.json");
    fs::write(
        &many_keys_path,
        serde_json::to_string(&too_many_keys).unwrap(),
    )
    .unwrap();
    assert!(import_profile_with_info(&many_keys_path).is_err());

    // 4. Constant-time SHA-256 verification checks
    let digest = compute_sha256(b"win-tweak-security-test").unwrap();
    assert!(constant_time_hex_eq(&digest, &digest.to_uppercase()));
    assert!(!constant_time_hex_eq(&digest, &"0".repeat(64)));
    assert!(!constant_time_hex_eq(&digest, &digest[..63]));
    assert!(verify_sha256(b"win-tweak-security-test", &digest));
    assert!(verify_sha256(
        b"win-tweak-security-test",
        &format!("SHA256:{}", digest.to_uppercase())
    ));
    assert!(!verify_sha256(b"tampered", &digest));
}

#[test]
fn test_wal_rejects_reparse_point_and_oversized_wal() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let _seed_journal = Journal::new(Some(snap_dir.clone())).unwrap();
    let outside_dir = tmp.path().join("outside_target");
    fs::create_dir_all(&outside_dir).unwrap();

    // 1. Reparse point / junction at snapshot_<stamp>.json.wal must be rejected during replay
    let replay_snap_path = snap_dir.join("snapshot_20261211_000001_reparse.json");
    let replay_wal_path = snap_dir.join("snapshot_20261211_000001_reparse.json.wal");
    let base_snap = Snapshot {
        options: vec!["reparse_test".to_string()],
        ..Default::default()
    };
    fs::write(
        &replay_snap_path,
        serde_json::to_string_pretty(&base_snap).unwrap(),
    )
    .unwrap();
    assert!(
        create_junction(&replay_wal_path, &outside_dir),
        "Failed to create junction at WAL path for replay security test"
    );
    let replay_res = Journal::read_json_snapshot(&replay_snap_path);
    assert!(
        matches!(replay_res, Err(TweakError::Safety(_))),
        "Reparse point at WAL path must be rejected during replay, got {:?}",
        replay_res
    );
    let _ = fs::remove_dir(&replay_wal_path);

    // 2. Reparse point / junction at snapshot_<stamp>.json.wal must be rejected during WAL append
    let journal_dir = tmp.path().join("journal_write_reparse");
    let journal = Journal::new(Some(journal_dir.clone())).unwrap();
    let active_snap_path = journal
        .start_snapshot(&["write_reparse_test".to_string()])
        .unwrap();
    journal.set_current_key(Some("write_reparse_test".to_string()));
    let active_wal_path = std::path::PathBuf::from(format!("{}.wal", active_snap_path.display()));
    let moved_wal_path = journal_dir.join("moved_original.wal");
    // Rename the open WAL out of the way so a reparse point can be planted at the exact WAL path
    fs::rename(&active_wal_path, &moved_wal_path).unwrap();
    assert!(
        create_junction(&active_wal_path, &outside_dir),
        "Failed to plant junction at active WAL path"
    );
    let write_res = journal
        .save_registry_original_state(r"HKCU:\Software\WinTweakTest_WalReparseWrite", "TestVal");
    assert!(
        matches!(write_res, Err(TweakError::Safety(_))),
        "Reparse point at WAL path must be rejected during write/append, got {:?}",
        write_res
    );
    let _ = fs::remove_dir(&active_wal_path);
    let _ = fs::rename(&moved_wal_path, &active_wal_path);
    let _ = journal.complete_snapshot("Completed", &[]);

    // 3. Combined base snapshot + WAL exceeding MAX_SNAPSHOT_BYTES (16 MB) must be rejected
    let oversized_snap_path = snap_dir.join("snapshot_20261211_000002_oversized.json");
    let oversized_wal_path = snap_dir.join("snapshot_20261211_000002_oversized.json.wal");
    fs::write(
        &oversized_snap_path,
        serde_json::to_string_pretty(&base_snap).unwrap(),
    )
    .unwrap();
    fs::write(&oversized_wal_path, vec![b' '; 16 * 1024 * 1024]).unwrap();
    let oversized_res = Journal::read_json_snapshot(&oversized_snap_path);
    assert!(
        matches!(oversized_res, Err(TweakError::Journal(_))),
        "Combined snapshot + WAL exceeding 16 MB must be rejected, got {:?}",
        oversized_res
    );
}

#[test]
fn test_export_profile_rejects_symlinks_ancestor_junctions_and_traversal() {
    let tmp = tempdir().unwrap();
    let keys = vec!["telemetry".to_string()];

    // 1. Reject `..` path traversal components before touching the filesystem
    let sub_dir = tmp.path().join("sub");
    fs::create_dir_all(&sub_dir).unwrap();
    let traversal_path = sub_dir.join("..").join("escaped_profile.json");
    let res_traversal = export_profile(&traversal_path, &keys);
    assert!(
        matches!(res_traversal, Err(TweakError::Safety(_))),
        "export_profile must reject '..' traversal path, got {:?}",
        res_traversal
    );
    assert!(
        !tmp.path().join("escaped_profile.json").exists(),
        "Traversal export must not create a file outside the intended directory"
    );

    let rel_traversal = Path::new("..").join("rel_escaped_profile.json");
    assert!(
        matches!(
            export_profile(&rel_traversal, &keys),
            Err(TweakError::Safety(_))
        ),
        "export_profile must reject relative '..' traversal path"
    );

    // 2. Reject immediate parent junction
    let outside_dir = tmp.path().join("outside_target");
    fs::create_dir_all(&outside_dir).unwrap();
    let parent_junction = tmp.path().join("parent_junction");
    assert!(create_junction(&parent_junction, &outside_dir));

    let res_parent_j = export_profile(&parent_junction.join("profile.json"), &keys);
    assert!(
        matches!(res_parent_j, Err(TweakError::Safety(_))),
        "export_profile must reject immediate parent junction, got {:?}",
        res_parent_j
    );
    assert!(
        !outside_dir.join("profile.json").exists(),
        "Immediate parent junction must not write into outside target"
    );
    let _ = fs::remove_dir(&parent_junction);

    // 3. Reject grandparent ancestor junction (both existing and non-existent intermediate subdirs)
    let outside_gp = tmp.path().join("outside_grandparent");
    let outside_gp_existing_child = outside_gp.join("existing_child");
    fs::create_dir_all(&outside_gp_existing_child).unwrap();
    let gp_junction = tmp.path().join("grandparent_junction");
    assert!(create_junction(&gp_junction, &outside_gp));

    let res_gp_existing = export_profile(
        &gp_junction.join("existing_child").join("profile.json"),
        &keys,
    );
    assert!(
        matches!(res_gp_existing, Err(TweakError::Safety(_))),
        "export_profile must reject grandparent junction with existing child, got {:?}",
        res_gp_existing
    );
    assert!(
        !outside_gp_existing_child.join("profile.json").exists(),
        "Grandparent junction must not write into outside target"
    );

    let res_gp_missing = export_profile(
        &gp_junction
            .join("new_child")
            .join("deep")
            .join("profile.json"),
        &keys,
    );
    assert!(
        matches!(res_gp_missing, Err(TweakError::Safety(_))),
        "export_profile must reject grandparent junction before creating subdirs, got {:?}",
        res_gp_missing
    );
    assert!(
        !outside_gp.join("new_child").exists(),
        "Grandparent junction check must run before create_dir_all"
    );
    let _ = fs::remove_dir(&gp_junction);

    // 4. Reject target reparse point (junction at target path + file symlink when permitted)
    let target_junction = tmp.path().join("target_reparse.json");
    assert!(create_junction(&target_junction, &outside_dir));
    let res_target_j = export_profile(&target_junction, &keys);
    assert!(
        matches!(res_target_j, Err(TweakError::Safety(_))),
        "export_profile must reject reparse point at target path, got {:?}",
        res_target_j
    );
    let _ = fs::remove_dir(&target_junction);

    let sentinel_target = outside_dir.join("sentinel.txt");
    fs::write(&sentinel_target, "DO_NOT_OVERWRITE").unwrap();
    let target_symlink = tmp.path().join("target_symlink.json");
    if std::os::windows::fs::symlink_file(&sentinel_target, &target_symlink).is_ok() {
        let res_sym = export_profile(&target_symlink, &keys);
        assert!(
            matches!(res_sym, Err(TweakError::Safety(_))),
            "export_profile must reject target file symlink, got {:?}",
            res_sym
        );
        assert_eq!(
            fs::read_to_string(&sentinel_target).unwrap(),
            "DO_NOT_OVERWRITE",
            "Target symlink rejection must leave symlink destination untouched"
        );
        let _ = fs::remove_file(&target_symlink);
    }

    // 5. Normal regular file creation and re-export (both longer and shorter payloads)
    let normal_path = tmp.path().join("nested").join("regular_profile.json");
    let keys_long = vec![
        "telemetry".to_string(),
        "harden_smb".to_string(),
        "harden_llmnr".to_string(),
    ];
    export_profile(&normal_path, &keys_long).expect("Initial regular profile export must succeed");
    let info_long = import_profile_with_info(&normal_path).unwrap();
    assert_eq!(info_long.checksum_verified, Some(true));
    assert_eq!(info_long.keys, keys_long);

    let keys_short = vec!["safe".to_string()];
    export_profile(&normal_path, &keys_short)
        .expect("Re-exporting shorter profile over regular file must succeed");
    let info_short = import_profile_with_info(&normal_path).unwrap();
    assert_eq!(info_short.checksum_verified, Some(true));
    assert_eq!(info_short.keys, keys_short);

    // 6. Bare filename (empty path.parent()) resolves against CWD and writes cleanly
    {
        let _env_guard = ENV_MUTEX.lock().unwrap();
        let prev_cwd = std::env::current_dir().unwrap();
        struct CwdGuard(PathBuf);
        impl Drop for CwdGuard {
            fn drop(&mut self) {
                let _ = std::env::set_current_dir(&self.0);
            }
        }
        let _cwd_guard = CwdGuard(prev_cwd);

        let bare_dir = tmp.path().join("bare_cwd");
        fs::create_dir_all(&bare_dir).unwrap();
        std::env::set_current_dir(&bare_dir).unwrap();

        export_profile(Path::new("bare_profile.json"), &keys)
            .expect("Bare filename export in normal CWD must succeed");
        let bare_info = import_profile_with_info(&bare_dir.join("bare_profile.json")).unwrap();
        assert_eq!(bare_info.checksum_verified, Some(true));
        assert_eq!(bare_info.keys, keys);
    }
}

#[test]
fn test_import_profile_hardening_rejects_unsafe_paths_and_allows_local_relative_paths() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    let tmp = tempdir().unwrap();
    let keys = vec!["telemetry".to_string(), "harden_smb".to_string()];

    // 1. Reject empty, UNC, Win32 device prefixes, reserved DOS device names, '..', drive/root-relative
    let unsafe_paths = [
        "",
        "   ",
        r"\\server\share\profile.json",
        "//server/share/profile.json",
        r"\\?\UNC\server\share\profile.json",
        r"\\.\COM1",
        r"\\.\PhysicalDrive0",
        r"\\?\C:\profile.json",
        "//./NUL",
        "//?/C:/profile.json",
        r"\??\C:\profile.json",
        "CON",
        "NUL",
        "con.json",
        r"C:\Temp\NUL",
        r"C:\Temp\CON\profile.json",
        "COM1",
        "LPT1",
        "PRN",
        "AUX",
        r"..\escaped.json",
        r"C:\Temp\..\escaped.json",
        r"C:drive_relative.json",
        r"\root_relative.json",
        r"C:\",
    ];

    for raw in unsafe_paths {
        let p = Path::new(raw);
        assert!(
            matches!(import_profile_with_info(p), Err(TweakError::Safety(_))),
            "import_profile_with_info must reject unsafe path {:?} with Safety error",
            raw
        );
        assert!(
            matches!(import_profile(p), Err(TweakError::Safety(_))),
            "import_profile must reject unsafe path {:?} with Safety error",
            raw
        );
        assert!(
            matches!(diff_profile(p), Err(TweakError::Safety(_))),
            "diff_profile must reject unsafe path {:?} with Safety error",
            raw
        );
    }

    // 2. Reject interior NUL byte
    let nul_wide: Vec<u16> = tmp
        .path()
        .join("prof")
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .chain("ile.json".encode_utf16())
        .collect();
    let nul_path = PathBuf::from(OsString::from_wide(&nul_wide));
    assert!(
        matches!(
            import_profile_with_info(&nul_path),
            Err(TweakError::Safety(_))
        ),
        "import_profile_with_info must reject interior NUL byte"
    );

    // 3. Reject directory target
    assert!(
        matches!(
            import_profile_with_info(tmp.path()),
            Err(TweakError::Safety(_))
        ),
        "import_profile_with_info must reject directory target"
    );

    // Prepare real profiles for valid local absolute/relative tests
    let outside_dir = tmp.path().join("outside_real");
    let outside_sub = outside_dir.join("nested");
    fs::create_dir_all(&outside_sub).unwrap();
    let real_profile = outside_dir.join("real_profile.json");
    let real_nested_profile = outside_sub.join("nested_profile.json");
    export_profile(&real_profile, &keys).unwrap();
    export_profile(&real_nested_profile, &keys).unwrap();

    // 4. Valid local absolute and relative profile paths succeed
    let abs_info = import_profile_with_info(&real_profile)
        .expect("Valid absolute local profile path must succeed");
    assert_eq!(abs_info.checksum_verified, Some(true));
    assert_eq!(abs_info.keys, keys);

    {
        let _env_guard = ENV_MUTEX.lock().unwrap();
        let prev_cwd = std::env::current_dir().unwrap();
        struct CwdGuard(PathBuf);
        impl Drop for CwdGuard {
            fn drop(&mut self) {
                let _ = std::env::set_current_dir(&self.0);
            }
        }
        let _cwd_guard = CwdGuard(prev_cwd);

        std::env::set_current_dir(&outside_dir).unwrap();

        let bare_rel = import_profile_with_info(Path::new("real_profile.json"))
            .expect("Valid bare relative local profile path must succeed");
        assert_eq!(bare_rel.checksum_verified, Some(true));
        assert_eq!(bare_rel.keys, keys);

        let nested_rel = import_profile_with_info(Path::new(r".\nested\nested_profile.json"))
            .expect("Valid nested relative local profile path must succeed");
        assert_eq!(nested_rel.checksum_verified, Some(true));
        assert_eq!(nested_rel.keys, keys);
    }
}

#[test]
fn test_import_profile_hardening_blocks_ancestor_junctions_and_leaf_symlinks() {
    let tmp = tempdir().unwrap();
    let keys = vec!["telemetry".to_string(), "harden_smb".to_string()];

    let outside_dir = tmp.path().join("outside_real");
    let outside_sub = outside_dir.join("nested");
    fs::create_dir_all(&outside_sub).unwrap();
    let real_profile = outside_dir.join("real_profile.json");
    let real_nested_profile = outside_sub.join("nested_profile.json");
    export_profile(&real_profile, &keys).unwrap();
    export_profile(&real_nested_profile, &keys).unwrap();

    // 1. Reject immediate parent directory junction
    let parent_junction = tmp.path().join("import_parent_junction");
    assert!(create_junction(&parent_junction, &outside_dir));
    let res_parent_j = import_profile_with_info(&parent_junction.join("real_profile.json"));
    assert!(
        matches!(res_parent_j, Err(TweakError::Safety(_))),
        "import_profile_with_info must reject immediate parent junction, got {:?}",
        res_parent_j
    );
    let _ = fs::remove_dir(&parent_junction);

    // 2. Reject grandparent directory junction
    let gp_junction = tmp.path().join("import_gp_junction");
    assert!(create_junction(&gp_junction, &outside_dir));
    let res_gp_j =
        import_profile_with_info(&gp_junction.join("nested").join("nested_profile.json"));
    assert!(
        matches!(res_gp_j, Err(TweakError::Safety(_))),
        "import_profile_with_info must reject grandparent junction, got {:?}",
        res_gp_j
    );
    let _ = fs::remove_dir(&gp_junction);

    // 3. Reject leaf directory junction
    let leaf_junction = tmp.path().join("leaf_junction.json");
    assert!(create_junction(&leaf_junction, &outside_dir));
    let res_leaf_j = import_profile_with_info(&leaf_junction);
    assert!(
        matches!(res_leaf_j, Err(TweakError::Safety(_))),
        "import_profile_with_info must reject leaf junction, got {:?}",
        res_leaf_j
    );
    let _ = fs::remove_dir(&leaf_junction);

    // 4. Reject leaf file symlink when permitted
    let leaf_symlink = tmp.path().join("leaf_symlink.json");
    if std::os::windows::fs::symlink_file(&real_profile, &leaf_symlink).is_ok() {
        let res_sym = import_profile_with_info(&leaf_symlink);
        assert!(
            matches!(res_sym, Err(TweakError::Safety(_))),
            "import_profile_with_info must reject leaf file symlink, got {:?}",
            res_sym
        );
        let _ = fs::remove_file(&leaf_symlink);
    }
}
