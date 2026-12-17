use serde_json::json;
use std::fs;
use std::process::Command;
use tempfile::tempdir;
use win_tweak_core::cleaner::{clear_safe_directory, is_reparse_point};
use win_tweak_core::error::TweakError;
use win_tweak_core::is_elevated;
use win_tweak_core::journal::Journal;
use win_tweak_core::registry::{parse_registry_path, reg_get_raw, reg_remove_value, reg_set_raw};
use win_tweak_core::services::ServiceManager;

/// Helper to create a Windows NTFS Directory Junction using mklink /J
fn create_junction(link: &std::path::Path, target: &std::path::Path) -> bool {
    let status = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link.as_os_str())
        .arg(target.as_os_str())
        .status();

    match status {
        Ok(s) => s.success(),
        Err(_) => false,
    }
}

// =========================================================================
// 1. Cleaner & Sandbox Boundary / Reparse Point Security Tests
// =========================================================================

#[test]
fn test_cleaner_blocks_reparse_point_as_target() {
    let tmp = tempdir().unwrap();
    let outside_dir = tmp.path().join("outside_target");
    let junction_link = tmp.path().join("junction_dir");

    fs::create_dir_all(&outside_dir).unwrap();
    let canary_file = outside_dir.join("critical_data.txt");
    fs::write(&canary_file, "CANARY_SECRET_DATA").unwrap();

    assert!(
        create_junction(&junction_link, &outside_dir),
        "Failed to create junction for testing"
    );
    assert!(is_reparse_point(&junction_link));

    // Calling clear_safe_directory directly on a junction MUST fail
    let res = clear_safe_directory(&junction_link);
    assert!(
        res.is_err(),
        "clear_safe_directory must reject targets that are reparse points/junctions"
    );

    match res.unwrap_err() {
        TweakError::Safety(msg) => {
            assert!(
                msg.contains("reparse point") || msg.contains("junction"),
                "Expected reparse point safety error, got: {}",
                msg
            );
        }
        other => panic!("Expected TweakError::Safety, got: {:?}", other),
    }

    // Ensure target contents outside were NOT touched or deleted
    assert!(
        canary_file.exists(),
        "Canary file must remain intact when junction was targeted"
    );
    assert_eq!(
        fs::read_to_string(&canary_file).unwrap(),
        "CANARY_SECRET_DATA"
    );

    // Cleanup junction link
    let _ = fs::remove_dir(&junction_link);
}

#[test]
fn test_cleaner_does_not_escape_via_nested_junction() {
    let tmp = tempdir().unwrap();
    let sandbox_dir = tmp.path().join("sandbox");
    let outside_dir = tmp.path().join("outside_vault");

    fs::create_dir_all(&sandbox_dir).unwrap();
    fs::create_dir_all(&outside_dir).unwrap();

    // Normal safe files to delete inside sandbox
    let safe_file = sandbox_dir.join("temp_trash.tmp");
    fs::write(&safe_file, "Temporary log data").unwrap();

    // Critical outside canary file that must never be deleted
    let outside_canary = outside_dir.join("do_not_delete.sys");
    fs::write(&outside_canary, "PROTECTED_OS_DATA").unwrap();

    // Create a junction inside the sandbox pointing outside
    let nested_junction = sandbox_dir.join("evil_junction");
    assert!(
        create_junction(&nested_junction, &outside_dir),
        "Failed to create nested junction"
    );
    assert!(is_reparse_point(&nested_junction));

    // Run clean on sandbox
    let result = clear_safe_directory(&sandbox_dir);
    assert!(result.is_err());

    // The safe file inside should be deleted
    assert!(!safe_file.exists());

    // The outside target MUST NOT be touched
    assert!(
        outside_canary.exists(),
        "File outside sandbox was wiped via junction escape!"
    );
    assert_eq!(
        fs::read_to_string(&outside_canary).unwrap(),
        "PROTECTED_OS_DATA"
    );

    // Cleanup
    let _ = fs::remove_dir(&nested_junction);
}

#[test]
fn test_cleaner_blocks_ancestor_junction_before_canonicalization() {
    let tmp = tempdir().unwrap();
    let real_outer = tmp.path().join("real_outer");
    let junction_parent = tmp.path().join("junction_parent");

    fs::create_dir_all(&real_outer).unwrap();
    assert!(create_junction(&junction_parent, &real_outer));

    // Target inside junction_parent: original path contains a junction ancestor
    let target = junction_parent.join("sub_cache");
    fs::create_dir_all(&target).unwrap();

    let res = win_tweak_core::cleaner::validate_safe_cleanup_path(&target);
    assert!(
        res.is_err(),
        "Path containing junction in ancestor must be rejected before canonicalization"
    );
    let err_msg = res.unwrap_err().to_string();
    assert!(
        err_msg.contains("reparse point") || err_msg.contains("junction"),
        "Error message must specify reparse point or junction: {}",
        err_msg
    );
}

#[test]
fn test_cleaner_nonexistent_directory_safety() {
    let tmp = tempdir().unwrap();
    let non_existent = tmp.path().join("missing_directory_12345");
    let freed = clear_safe_directory(&non_existent).unwrap();
    assert_eq!(freed, 0);
}

// =========================================================================
// 2. Registry FFI Safety & Input Validation Tests
// =========================================================================

#[test]
fn test_registry_path_boundary_enforcement() {
    // Only HKCU and HKLM are allowed
    assert!(parse_registry_path("HKCU:\\Software\\Test").is_ok());
    assert!(parse_registry_path("HKCU\\Software\\Test").is_ok());
    assert!(parse_registry_path("HKEY_CURRENT_USER\\Software\\Test").is_ok());
    assert!(parse_registry_path("HKLM:\\Software\\Test").is_ok());
    assert!(parse_registry_path("HKLM\\Software\\Test").is_ok());
    assert!(parse_registry_path("HKEY_LOCAL_MACHINE\\Software\\Test").is_ok());

    // PowerShell prefixes stripped cleanly
    assert!(
        parse_registry_path("Microsoft.PowerShell.Core\\Registry::HKCU\\Software\\Test").is_ok()
    );
    assert!(parse_registry_path("Registry::HKLM\\Software\\Test").is_ok());

    // Unauthorized or dangerous roots must be strictly rejected
    assert!(parse_registry_path("HKCR\\CLSID\\{00000000-0000-0000-0000-000000000000}").is_err());
    assert!(parse_registry_path("HKEY_CLASSES_ROOT\\CLSID").is_err());
    assert!(parse_registry_path("HKU\\.DEFAULT").is_err());
    assert!(parse_registry_path("HKEY_USERS\\.DEFAULT").is_err());
    assert!(parse_registry_path("HKCC\\System").is_err());
    assert!(parse_registry_path("C:\\Windows\\System32").is_err());
    assert!(parse_registry_path("../../etc/passwd").is_err());
    assert!(parse_registry_path("").is_err());
}

#[test]
fn test_registry_handles_excessive_inputs_safely() {
    let base_key = "HKCU:\\Software\\WinTweakTest_SecurityExcessive";

    // 1. Excessively long value name (Win32 max value name is 16,383 chars, subkey is 255)
    let long_name = "X".repeat(2000);
    // Setting an excessively long name or invalid name should fail gracefully without panic or buffer overrun
    let _ = reg_set_raw(base_key, &long_name, &json!("data"), "String");

    // 2. Excessively long string payload (100 KB payload)
    let huge_payload = "A".repeat(100_000);
    let res = reg_set_raw(base_key, "HugeStringVal", &json!(huge_payload), "String");
    assert!(
        res.is_ok(),
        "Registry should handle large strings without buffer overflow"
    );

    let (kind, val) = reg_get_raw(base_key, "HugeStringVal").unwrap().unwrap();
    assert_eq!(kind, "String");
    assert_eq!(val.as_str().unwrap().len(), 100_000);

    // 3. Excessively long subpath (single key component exceeding Win32 255-char limit)
    let excessively_long_path = format!("HKCU:\\Software\\{}", "A".repeat(300));
    let err_res = reg_set_raw(&excessively_long_path, "test", &json!(1), "DWord");
    assert!(
        err_res.is_err(),
        "Exceeding registry subkey limit (255 chars) must return Err safely"
    );

    // 4. Unsupported / unknown registry type string rejected cleanly
    let unsupported = reg_set_raw(base_key, "BadType", &json!(1), "NonExistentRegistryType");
    assert!(unsupported.is_err());

    // Cleanup
    let _ = reg_remove_value(base_key, "HugeStringVal");
    let _ = reg_remove_value(base_key, &long_name);
}

#[test]
fn test_registry_null_and_malformed_string_handling() {
    let base_key = "HKCU:\\Software\\WinTweakTest_SecurityNulls";

    // Embedded null bytes in string value
    let embedded_null = "Hello\0World";
    reg_set_raw(base_key, "NullStringVal", &json!(embedded_null), "String").unwrap();

    let (kind, val) = reg_get_raw(base_key, "NullStringVal").unwrap().unwrap();
    assert_eq!(kind, "String");
    // String::from_utf16_lossy and truncate should safely slice at the first null without panic
    assert_eq!(val.as_str().unwrap(), "Hello");

    // Empty MultiString
    reg_set_raw(base_key, "EmptyMulti", &json!([]), "MultiString").unwrap();
    let (m_kind, m_val) = reg_get_raw(base_key, "EmptyMulti").unwrap().unwrap();
    assert_eq!(m_kind, "MultiString");
    assert_eq!(m_val, json!([]));

    // Cleanup
    let _ = reg_remove_value(base_key, "NullStringVal");
    let _ = reg_remove_value(base_key, "EmptyMulti");
}

// =========================================================================
// 3. Pre-check Elevation Validity Test (is_elevated)
// =========================================================================

#[test]
fn test_elevation_check_integrity() {
    // is_elevated() must execute without memory access violations or panics
    let elevated = is_elevated();
    println!(
        "Security Audit: Current process elevation status = {}",
        elevated
    );

    // Check with documented Windows token membership semantics:
    // If running in a standard user or non-elevated terminal, elevated should be false.
    // Ensure that calling is_elevated multiple times produces deterministic results.
    let elevated_second_call = is_elevated();
    assert_eq!(elevated, elevated_second_call);
}

// =========================================================================
// 4. Service Management & Win32 Handle RAII Safety
// =========================================================================

#[test]
fn test_services_handle_safety_on_invalid_service() {
    // Non-existent service name (also outside catalog allowlist)
    let non_existent_svc = "ThisServiceDoesNotExist_WinTweakSecurityAudit_99999";

    // Attempting to configure a non-allowlisted service must fail with Safety before opening SCM
    let res_cfg = ServiceManager::set_service_startup(non_existent_svc, 4); // 4 = SERVICE_DISABLED
    assert!(
        matches!(res_cfg, Err(TweakError::Safety(_))),
        "Expected TweakError::Safety for non-allowlisted service, got: {res_cfg:?}"
    );

    // Attempting to stop a non-existent service must still return Err without leaking handles
    let res_stop = ServiceManager::stop_service(non_existent_svc);
    assert!(res_stop.is_err());
}

#[test]
fn test_service_write_boundaries_reject_non_allowlisted_services() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let snap_path = journal.start_snapshot(&["services".to_string()]).unwrap();
    journal.set_current_key(Some("services".to_string()));

    let dry_journal = Journal::new(Some(tmp.path().join("dry_snapshots"))).unwrap();
    dry_journal.set_dry_run(true);

    for blocked in ["WinDefend", "EventLog", "LanmanServer", "Spooler"] {
        assert!(
            matches!(
                ServiceManager::set_service_startup(blocked, 4),
                Err(TweakError::Safety(_))
            ),
            "ServiceManager::set_service_startup must reject '{blocked}' with TweakError::Safety"
        );
        assert!(
            matches!(
                journal.save_service_original_state(blocked),
                Err(TweakError::Safety(_))
            ),
            "Journal::save_service_original_state must reject '{blocked}' with TweakError::Safety"
        );
        assert!(
            matches!(
                journal.set_service_startup(blocked, 4),
                Err(TweakError::Safety(_))
            ),
            "Journal::set_service_startup must reject '{blocked}' with TweakError::Safety"
        );
        assert!(
            matches!(
                dry_journal.set_service_startup(blocked, 4),
                Err(TweakError::Safety(_))
            ),
            "Journal::set_service_startup (dry-run) must reject '{blocked}' with TweakError::Safety"
        );
    }

    journal.complete_snapshot("Completed", &[]).unwrap();
    let snap = Journal::read_json_snapshot(&snap_path).unwrap();
    assert!(
        snap.services.is_empty(),
        "Rejected non-allowlisted services must not be recorded in the snapshot"
    );
}

#[test]
fn test_journal_set_service_startup_dry_run_accepts_allowlisted_case_insensitively() {
    let tmp = tempdir().unwrap();
    let dry_journal = Journal::new(Some(tmp.path().join("dry_snapshots"))).unwrap();
    dry_journal.set_dry_run(true);

    for &svc in win_tweak_core::allowlist::ALLOWED_SERVICE_NAMES {
        assert!(
            dry_journal.set_service_startup(svc, 4).is_ok(),
            "Allowlisted service '{svc}' must pass validation in dry-run mode"
        );
        assert!(
            dry_journal
                .set_service_startup(&svc.to_ascii_lowercase(), 3)
                .is_ok(),
            "Lowercase allowlisted service '{svc}' must pass validation in dry-run mode"
        );
        assert!(
            dry_journal
                .set_service_startup(&svc.to_ascii_uppercase(), 2)
                .is_ok(),
            "Uppercase allowlisted service '{svc}' must pass validation in dry-run mode"
        );
    }
}

// =========================================================================
// 5. Journal Atomicity & Double-Write Prevention
// =========================================================================

#[test]
fn test_journal_atomic_write_and_double_write_prevention() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let test_key = "HKCU:\\Software\\WinTweakTest_JournalDoubleWrite";

    // Initialize base registry value: Initial = 100
    reg_set_raw(test_key, "BaselineVal", &json!(100), "DWord").unwrap();

    // Start snapshot
    let snap_path = journal
        .start_snapshot(&["feature1".to_string(), "feature2".to_string()])
        .unwrap();

    // Ensure snapshot file is created atomically
    assert!(snap_path.exists());
    assert!(
        !snap_path.with_extension("tmp").exists(),
        "Temporary file should not linger after atomic rename"
    );

    // Feature 1 sets value to 200
    journal.set_current_key(Some("feature1".to_string()));
    journal
        .set_reg(test_key, "BaselineVal", &json!(200), "DWord")
        .unwrap();

    // Feature 2 touches the SAME setting, modifying it to 300
    journal.set_current_key(Some("feature2".to_string()));
    journal
        .set_reg(test_key, "BaselineVal", &json!(300), "DWord")
        .unwrap();

    journal.complete_snapshot("Completed", &[]).unwrap();

    // Verify disk content: original baseline must remain 100, not 200 (prevent double-write corruption!)
    let snap_content = fs::read_to_string(&snap_path).unwrap();
    let snap: win_tweak_core::models::Snapshot = serde_json::from_str(&snap_content).unwrap();

    let entry = snap
        .find_registry_entry(test_key, "BaselineVal")
        .expect("Registry entry must be present in snapshot");

    assert_eq!(
        entry.value,
        Some(json!(100)),
        "Original state must capture the baseline (100), never the intermediate double-write value (200)"
    );
    assert!(entry.owners.contains(&"feature1".to_string()));
    assert!(entry.owners.contains(&"feature2".to_string()));

    // Cleanup
    let _ = reg_remove_value(test_key, "BaselineVal");
}

#[test]
fn test_registry_case_insensitive_and_forward_slash_parsing() {
    // 1. Lowercase hkcu and hklm
    assert!(parse_registry_path("hkcu:\\software\\test").is_ok());
    assert!(parse_registry_path("hklm:\\software\\test").is_ok());
    assert!(parse_registry_path("hkey_current_user\\software\\test").is_ok());
    assert!(parse_registry_path("hkey_local_machine\\software\\test").is_ok());

    // 2. Forward slashes
    assert!(parse_registry_path("HKCU:/Software/Test").is_ok());
    assert!(parse_registry_path("HKLM:/Software/Test").is_ok());

    // 3. Case-insensitive PowerShell provider prefix
    assert!(
        parse_registry_path("microsoft.powershell.core\\registry::hkcu\\software\\test").is_ok()
    );
    assert!(parse_registry_path("registry::hklm\\software\\test").is_ok());

    // 4. Invalid paths still rejected
    assert!(parse_registry_path("hkcr:\\test").is_err());
    assert!(parse_registry_path("c:/windows/system32").is_err());
}

#[test]
fn test_registry_string_and_hex_dword_qword_parsing() {
    let base_key = "HKCU:\\Software\\WinTweakTest_NumParsing";

    // Decimal string DWord
    reg_set_raw(base_key, "StrDwordDec", &json!("123"), "DWord").unwrap();
    let (_, val_dec) = reg_get_raw(base_key, "StrDwordDec").unwrap().unwrap();
    assert_eq!(val_dec, json!(123));

    // Hex string DWord
    reg_set_raw(base_key, "StrDwordHex", &json!("0x1A"), "DWord").unwrap();
    let (_, val_hex) = reg_get_raw(base_key, "StrDwordHex").unwrap().unwrap();
    assert_eq!(val_hex, json!(26));

    // Decimal string QWord
    reg_set_raw(base_key, "StrQwordDec", &json!("987654321"), "QWord").unwrap();
    let (_, val_qdec) = reg_get_raw(base_key, "StrQwordDec").unwrap().unwrap();
    assert_eq!(val_qdec, json!(987654321u64));

    // Hex string QWord
    reg_set_raw(base_key, "StrQwordHex", &json!("0xFF"), "QWord").unwrap();
    let (_, val_qhex) = reg_get_raw(base_key, "StrQwordHex").unwrap().unwrap();
    assert_eq!(val_qhex, json!(255u64));

    // Cleanup
    let _ = reg_remove_value(base_key, "StrDwordDec");
    let _ = reg_remove_value(base_key, "StrDwordHex");
    let _ = reg_remove_value(base_key, "StrQwordDec");
    let _ = reg_remove_value(base_key, "StrQwordHex");
    let _ = win_tweak_core::registry::reg_remove_key_if_empty(base_key);
}

#[test]
fn test_reg_remove_key_if_empty_root_guard() {
    // Empty subpath must return Ok(()) without attempting to delete root hives
    assert!(win_tweak_core::registry::reg_remove_key_if_empty("HKCU:\\").is_ok());
    assert!(win_tweak_core::registry::reg_remove_key_if_empty("HKLM:\\").is_ok());
}

#[test]
fn test_journal_case_insensitive_and_slash_deduplication() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let key1 = "hkcu:/software/WinTweakTest_SlashCase";
    let key2 = "HKCU:\\Software\\wintweaktest_slashcase";

    // Initialize base registry value
    reg_set_raw(key1, "Val1", &json!(42), "DWord").unwrap();

    let snap_path = journal
        .start_snapshot(&["opt_a".to_string(), "opt_b".to_string()])
        .unwrap();

    // Feature A writes to key1
    journal.set_current_key(Some("opt_a".to_string()));
    journal.set_reg(key1, "Val1", &json!(100), "DWord").unwrap();

    // Feature B writes to key2 (different casing and forward slashes!)
    journal.set_current_key(Some("opt_b".to_string()));
    journal.set_reg(key2, "Val1", &json!(200), "DWord").unwrap();

    journal.complete_snapshot("Completed", &[]).unwrap();

    // Verify snapshot file contents:
    let content = fs::read_to_string(&snap_path).unwrap();
    let snap: win_tweak_core::models::Snapshot = serde_json::from_str(&content).unwrap();

    // Must have exactly ONE entry for Val1, not duplicated!
    assert_eq!(
        snap.registry.len(),
        1,
        "Snapshot must deduplicate case/slash variations into 1 entry"
    );

    let entry = snap
        .find_registry_entry(key1, "Val1")
        .expect("Entry must be found");
    assert_eq!(
        entry.value,
        Some(json!(42)),
        "Baseline must be preserved as 42, not overwritten by 100"
    );
    assert!(entry.owners.contains(&"opt_a".to_string()));
    assert!(entry.owners.contains(&"opt_b".to_string()));

    // Cleanup
    let _ = reg_remove_value(key1, "Val1");
    let _ = win_tweak_core::registry::reg_remove_key_if_empty(key1);
}

#[test]
fn test_journal_hive_alias_shared_baseline_and_dry_run_deduplication() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let key_ps = r"HKCU:\Software\WinTweakTest_HiveAliasBaseline";
    let key_full = r"HKEY_CURRENT_USER\Software\WinTweakTest_HiveAliasBaseline\";
    let key_short = r"HKCU\Software\WinTweakTest_HiveAliasBaseline/";

    // Initialize baseline value
    reg_set_raw(key_ps, "SharedVal", &json!(11), "DWord").unwrap();

    let snap_path = journal
        .start_snapshot(&[
            "opt_ps".to_string(),
            "opt_full".to_string(),
            "opt_short".to_string(),
        ])
        .unwrap();

    journal.set_current_key(Some("opt_ps".to_string()));
    journal
        .set_reg(key_ps, "SharedVal", &json!(22), "DWord")
        .unwrap();

    journal.set_current_key(Some("opt_full".to_string()));
    journal
        .save_registry_original_state(key_full, "SharedVal")
        .unwrap();
    reg_set_raw(key_full, "SharedVal", &json!(33), "DWord").unwrap();

    journal.set_current_key(Some("opt_short".to_string()));
    journal
        .set_reg(key_short, "SharedVal", &json!(44), "DWord")
        .unwrap();

    journal.complete_snapshot("Completed", &[]).unwrap();

    let snap = Journal::read_json_snapshot(&snap_path).unwrap();
    assert_eq!(
        snap.registry.len(),
        1,
        "Equivalent hive aliases in one transaction must share one baseline entry"
    );
    let entry = snap
        .find_registry_entry(key_full, "SharedVal")
        .expect("Shared baseline entry must be found via any hive alias");
    assert_eq!(entry.value, Some(json!(11)));
    assert_eq!(entry.owners, vec!["opt_ps", "opt_full", "opt_short"]);

    // Verify dry-run diff deduplication across hive aliases
    let dry = Journal::new_dry_run();
    dry.set_current_key(Some("opt_ps".to_string()));
    dry.set_reg(key_ps, "SharedVal", &json!(100), "DWord")
        .unwrap();
    dry.set_current_key(Some("opt_full".to_string()));
    dry.set_reg(key_full, "SharedVal", &json!(200), "DWord")
        .unwrap();
    let diffs = dry.get_recorded_diffs();
    assert_eq!(
        diffs.len(),
        1,
        "Dry-run diffs must deduplicate equivalent hive aliases into one item"
    );
    assert_eq!(diffs[0].proposed_value, json!(200));

    let _ = reg_remove_value(key_ps, "SharedVal");
    let _ = win_tweak_core::registry::reg_remove_key_if_empty(key_ps);
}

#[test]
fn test_restore_blocks_older_snapshot_when_newer_uses_different_hive_alias() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = Journal::new(Some(snap_dir.clone())).unwrap();

    let older_path = snap_dir.join("snapshot_20260101_000001.json");
    let newer_path = snap_dir.join("snapshot_20260102_000001.json");

    let mut older = win_tweak_core::models::Snapshot {
        version: 3,
        status: "Completed".to_string(),
        options: vec!["telemetry".to_string()],
        ..Default::default()
    };
    older.registry.insert(
        win_tweak_core::models::canonical_registry_id(
            r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            "AllowTelemetry",
        ),
        win_tweak_core::models::RegistrySnapshotEntry {
            path: r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection".to_string(),
            name: "AllowTelemetry".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(json!(1)),
            owners: vec!["telemetry".to_string()],
        },
    );

    let mut newer = win_tweak_core::models::Snapshot {
        version: 3,
        status: "Completed".to_string(),
        options: vec!["telemetry_strict".to_string()],
        ..Default::default()
    };
    // Simulate a legacy or differently-formatted newer snapshot using HKEY_LOCAL_MACHINE\ + trailing backslash
    newer.registry.insert(
        r"HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection\|AllowTelemetry"
            .to_string(),
        win_tweak_core::models::RegistrySnapshotEntry {
            path: r"HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection\"
                .to_string(),
            name: "AllowTelemetry".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(json!(0)),
            owners: vec!["telemetry_strict".to_string()],
        },
    );

    fs::write(&older_path, serde_json::to_string_pretty(&older).unwrap()).unwrap();
    fs::write(&newer_path, serde_json::to_string_pretty(&newer).unwrap()).unwrap();

    let err = journal
        .restore_snapshot(&older_path, &["telemetry".to_string()])
        .expect_err(
            "Restoring older snapshot must be blocked by newer snapshot with different hive alias",
        );
    let msg = err.to_string();
    assert!(
        msg.contains("Restore newer dependent options first"),
        "Expected dependency overlap error, got: {msg}"
    );
}

#[test]
fn test_registry_boolean_coercion() {
    let base_key = "HKCU:\\Software\\WinTweakTest_BoolCoercion";

    // Boolean true -> 1, false -> 0 for DWord
    reg_set_raw(base_key, "BoolTrueDword", &json!(true), "DWord").unwrap();
    let (_, val_true) = reg_get_raw(base_key, "BoolTrueDword").unwrap().unwrap();
    assert_eq!(val_true, json!(1));

    reg_set_raw(base_key, "BoolFalseDword", &json!(false), "DWord").unwrap();
    let (_, val_false) = reg_get_raw(base_key, "BoolFalseDword").unwrap().unwrap();
    assert_eq!(val_false, json!(0));

    // Boolean true -> 1, false -> 0 for QWord
    reg_set_raw(base_key, "BoolTrueQword", &json!(true), "QWord").unwrap();
    let (_, val_qtrue) = reg_get_raw(base_key, "BoolTrueQword").unwrap().unwrap();
    assert_eq!(val_qtrue, json!(1u64));

    // String coercion for number and bool
    reg_set_raw(base_key, "NumStr", &json!(12345), "String").unwrap();
    let (_, val_numstr) = reg_get_raw(base_key, "NumStr").unwrap().unwrap();
    assert_eq!(val_numstr, json!("12345"));

    reg_set_raw(base_key, "BoolStr", &json!(true), "String").unwrap();
    let (_, val_boolstr) = reg_get_raw(base_key, "BoolStr").unwrap().unwrap();
    assert_eq!(val_boolstr, json!("true"));

    // Cleanup
    let _ = reg_remove_value(base_key, "BoolTrueDword");
    let _ = reg_remove_value(base_key, "BoolFalseDword");
    let _ = reg_remove_value(base_key, "BoolTrueQword");
    let _ = reg_remove_value(base_key, "NumStr");
    let _ = reg_remove_value(base_key, "BoolStr");
    let _ = win_tweak_core::registry::reg_remove_key_if_empty(base_key);
}

#[test]
fn test_reg_remove_key_if_empty_protected_keys() {
    // Protected system keys must never be deleted
    assert!(win_tweak_core::registry::reg_remove_key_if_empty("HKCU:\\Software").is_ok());
    assert!(win_tweak_core::registry::reg_remove_key_if_empty("HKLM:\\Software").is_ok());
    assert!(win_tweak_core::registry::reg_remove_key_if_empty("HKLM:\\System").is_ok());
    assert!(win_tweak_core::registry::reg_remove_key_if_empty("HKCU:\\Control Panel").is_ok());
}

#[test]
fn test_validate_safe_cleanup_path_rejections() {
    use std::path::Path;
    use win_tweak_core::cleaner::validate_safe_cleanup_path;

    // Relative paths must be rejected
    assert!(validate_safe_cleanup_path(Path::new("relative/cache")).is_err());
    assert!(validate_safe_cleanup_path(Path::new(".\\cache")).is_err());
    assert!(validate_safe_cleanup_path(Path::new("..\\cache")).is_err());

    // Drive roots must be rejected
    assert!(validate_safe_cleanup_path(Path::new("C:\\")).is_err());
    assert!(validate_safe_cleanup_path(Path::new("D:\\")).is_err());

    // Protected directories and ancestors must be rejected
    if let Ok(sysroot) = std::env::var("SystemRoot") {
        assert!(validate_safe_cleanup_path(Path::new(&sysroot)).is_err());
        assert!(validate_safe_cleanup_path(&Path::new(&sysroot).join("System32")).is_err());
    }
    if let Ok(userprof) = std::env::var("USERPROFILE") {
        let up = Path::new(&userprof);
        assert!(validate_safe_cleanup_path(up).is_err());
        for personal_sub in [
            "Desktop",
            "Documents",
            "Downloads",
            "Pictures",
            "Music",
            "Videos",
            "OneDrive",
        ] {
            let p = up.join(personal_sub);
            assert!(
                validate_safe_cleanup_path(&p).is_err(),
                "Personal folder {:?} must be rejected",
                p
            );
            assert!(
                validate_safe_cleanup_path(&p.join("nested_sub")).is_err(),
                "Subtree inside personal folder {:?} must be rejected",
                p
            );
        }
    }
    if let Ok(progfiles) = std::env::var("ProgramFiles") {
        assert!(validate_safe_cleanup_path(Path::new(&progfiles)).is_err());
    }
    if let Ok(localapp) = std::env::var("LOCALAPPDATA") {
        assert!(validate_safe_cleanup_path(Path::new(&localapp)).is_err());
    }
}

#[test]
fn test_scoped_temp_path_validation() {
    use std::path::Path;
    use win_tweak_core::cleaner::is_scoped_temp_path;

    assert!(is_scoped_temp_path(Path::new(
        "C:\\Users\\Alice\\AppData\\Local\\Temp"
    )));
    assert!(is_scoped_temp_path(Path::new("D:\\Temp\\build_cache")));
    assert!(!is_scoped_temp_path(Path::new("C:\\Users\\Alice")));
    assert!(!is_scoped_temp_path(Path::new("C:\\Users\\Alice\\Desktop")));
    assert!(!is_scoped_temp_path(Path::new("C:\\Temp\\..\\Desktop")));
}

#[test]
fn test_safe_directory_traversal_isolated_temp() {
    use tempfile::tempdir;
    use win_tweak_core::cleaner::clear_safe_directory_with_stats;

    let tmp = tempdir().unwrap();
    let sub = tmp.path().join("cache_sub");
    std::fs::create_dir_all(&sub).unwrap();

    let f1 = sub.join("temp_file1.tmp");
    let f2 = sub.join("temp_file2.log");
    std::fs::write(&f1, b"sample data for cleanup").unwrap();
    std::fs::write(&f2, b"log data").unwrap();

    let nested_dir = sub.join("nested");
    std::fs::create_dir_all(&nested_dir).unwrap();
    let f3 = nested_dir.join("inner.tmp");
    std::fs::write(&f3, b"inner").unwrap();

    let stats = clear_safe_directory_with_stats(&sub).unwrap();
    assert_eq!(stats.files_removed, 3);
    assert_eq!(stats.dirs_removed, 1);
    assert!(stats.bytes_freed > 0);
    assert_eq!(stats.errors.len(), 0);
    assert!(!f1.exists());
    assert!(!f2.exists());
    assert!(!f3.exists());
    assert!(!nested_dir.exists());
}

#[test]
fn test_readonly_plan_creates_no_backups_or_snapshots() {
    use win_tweak_core::catalog::get_catalog;
    use win_tweak_core::plan::{get_catalog_readiness, get_tweak_plan};

    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
    let keys = vec!["cleanup".to_string(), "performance".to_string()];

    let plan = get_tweak_plan(&keys, &catalog_keys, false);
    assert!(plan.read_only);
    assert!(plan.success);

    let readiness = get_catalog_readiness(&catalog_keys);
    assert!(readiness.read_only);
    assert_eq!(readiness.items.len(), catalog.len());
}

#[test]
fn test_spool_cleanup_path_validation_allowed_and_rejected() {
    use win_tweak_core::cleaner::{
        clear_spool_queue_with_stats_with_root, validate_spool_cleanup_path_with_root,
    };

    let tmp = tempdir().unwrap();
    let mock_windir = tmp.path().join("Windows");
    let spool_printers = mock_windir.join("System32").join("spool").join("PRINTERS");
    fs::create_dir_all(&spool_printers).unwrap();

    // 1. Exactly allowed path under mock root
    assert!(
        validate_spool_cleanup_path_with_root(&spool_printers, &mock_windir).is_ok(),
        "The canonical PRINTERS queue folder must be accepted"
    );

    // 2. Ancestors and sibling system paths must be strictly rejected
    let sys32 = mock_windir.join("System32");
    assert!(validate_spool_cleanup_path_with_root(&sys32, &mock_windir).is_err());
    let spool = mock_windir.join("System32").join("spool");
    assert!(validate_spool_cleanup_path_with_root(&spool, &mock_windir).is_err());
    let drivers = mock_windir.join("System32").join("drivers");
    fs::create_dir_all(&drivers).unwrap();
    assert!(validate_spool_cleanup_path_with_root(&drivers, &mock_windir).is_err());

    // 3. Foreign paths must be rejected
    let arbitrary = tmp.path().join("ArbitraryDir");
    fs::create_dir_all(&arbitrary).unwrap();
    assert!(validate_spool_cleanup_path_with_root(&arbitrary, &mock_windir).is_err());

    // 4. Test spool queue cleaning inside PRINTERS
    let job1 = spool_printers.join("00001.SPL");
    let job2 = spool_printers.join("00001.SHD");
    fs::write(&job1, b"spool data").unwrap();
    fs::write(&job2, b"shadow header").unwrap();

    let sub_job_dir = spool_printers.join("temp_spool_sub");
    fs::create_dir_all(&sub_job_dir).unwrap();
    let job3 = sub_job_dir.join("inner.tmp");
    fs::write(&job3, b"inner job").unwrap();

    let stats = clear_spool_queue_with_stats_with_root(&spool_printers, &mock_windir)
        .expect("Clearing spool queue on allowed path must succeed");

    assert_eq!(stats.files_removed, 3);
    assert_eq!(stats.dirs_removed, 1);
    assert_eq!(stats.errors.len(), 0);
    assert!(!job1.exists());
    assert!(!job2.exists());
    assert!(!job3.exists());
    assert!(!sub_job_dir.exists());

    // The PRINTERS queue root directory itself MUST NOT be deleted
    assert!(
        spool_printers.exists(),
        "PRINTERS root directory itself must be preserved"
    );
}

#[test]
fn test_handle_based_deletion_blocks_directory_replaced_with_junction() {
    use win_tweak_core::cleaner::{clear_safe_directory_with_stats, safe_delete_dir_via_handle};

    let tmp = tempdir().unwrap();
    let outside_vault = tmp.path().join("outside_vault");
    fs::create_dir_all(&outside_vault).unwrap();
    let critical_doc = outside_vault.join("canary_document.docx");
    fs::write(&critical_doc, "CRITICAL_PAYROLL_DATA").unwrap();

    // Create a cleanup sandbox directory
    let cleanup_root = tmp.path().join("cleanup_sandbox");
    fs::create_dir_all(&cleanup_root).unwrap();

    // Create a junction inside sandbox pointing to outside_vault
    let fake_sub = cleanup_root.join("fake_sub_junction");
    assert!(
        create_junction(&fake_sub, &outside_vault),
        "Failed to create junction for TOCTOU test"
    );

    // 1. safe_delete_dir_via_handle directly on the junction must detect reparse point on the open handle and return Ok(false)
    let res = safe_delete_dir_via_handle(&fake_sub);
    assert!(
        matches!(res, Ok(false)),
        "safe_delete_dir_via_handle must return Ok(false) on reparse points without following: {:?}",
        res
    );

    // 2. Traversing cleanup_root must skip the junction and not delete outside_vault
    let stats = clear_safe_directory_with_stats(&cleanup_root)
        .expect("Traversal must safely ignore reparse points");
    assert_eq!(stats.files_removed, 0);

    // Verify outside files are 100% untouched
    assert!(
        critical_doc.exists(),
        "Outside target was compromised via junction replacement!"
    );
    assert_eq!(
        fs::read_to_string(&critical_doc).unwrap(),
        "CRITICAL_PAYROLL_DATA"
    );

    let _ = fs::remove_dir(&fake_sub);
}

#[test]
fn test_handle_based_deletion_blocks_nested_targets_and_traversal_beneath_ancestor_junction() {
    use std::path::Path;
    use win_tweak_core::cleaner::{safe_delete_dir_via_handle, safe_delete_file_via_handle};

    let tmp = tempdir().unwrap();
    let outside_vault = tmp.path().join("outside_vault");
    let outside_nested = outside_vault.join("nested");
    let outside_empty_leaf = outside_nested.join("empty_leaf_dir");
    let outside_sibling_empty = outside_vault.join("empty_sibling_dir");
    fs::create_dir_all(&outside_empty_leaf).unwrap();
    fs::create_dir_all(&outside_sibling_empty).unwrap();

    let outside_top_file = outside_vault.join("top_secret.txt");
    let outside_nested_file = outside_nested.join("nested_secret.txt");
    fs::write(&outside_top_file, "TOP_SECRET").unwrap();
    fs::write(&outside_nested_file, "NESTED_SECRET").unwrap();

    let cleanup_root = tmp.path().join("cleanup_sandbox");
    fs::create_dir_all(&cleanup_root).unwrap();

    let ancestor_junction = cleanup_root.join("ancestor_junction");
    assert!(
        create_junction(&ancestor_junction, &outside_vault),
        "Failed to create ancestor junction"
    );

    // 1. Nested file beneath an intermediate ancestor junction must be rejected with TweakError::Safety
    let nested_file_via_junction = ancestor_junction.join("nested").join("nested_secret.txt");
    let file_res = safe_delete_file_via_handle(&nested_file_via_junction);
    assert!(
        matches!(file_res, Err(TweakError::Safety(_))),
        "safe_delete_file_via_handle must reject nested file beneath ancestor junction, got: {:?}",
        file_res
    );
    assert!(
        outside_nested_file.is_file(),
        "Outside nested file must remain untouched"
    );
    assert_eq!(
        fs::read_to_string(&outside_nested_file).unwrap(),
        "NESTED_SECRET"
    );

    // 2. Nested empty directory beneath an intermediate ancestor junction must be rejected with TweakError::Safety
    let nested_dir_via_junction = ancestor_junction.join("nested").join("empty_leaf_dir");
    let dir_res = safe_delete_dir_via_handle(&nested_dir_via_junction);
    assert!(
        matches!(dir_res, Err(TweakError::Safety(_))),
        "safe_delete_dir_via_handle must reject nested empty dir beneath ancestor junction, got: {:?}",
        dir_res
    );
    assert!(
        outside_empty_leaf.is_dir(),
        "Outside nested empty directory must remain untouched"
    );

    // 3. '..' traversal beneath an ancestor junction must be rejected for both helpers
    let traversal_file = ancestor_junction
        .join("nested")
        .join("..")
        .join("top_secret.txt");
    let traversal_file_res = safe_delete_file_via_handle(&traversal_file);
    assert!(
        matches!(traversal_file_res, Err(TweakError::Safety(_))),
        "safe_delete_file_via_handle must reject '..' traversal beneath junction, got: {:?}",
        traversal_file_res
    );
    assert!(
        outside_top_file.is_file(),
        "Outside file targeted via '..' traversal must remain untouched"
    );

    let traversal_dir = ancestor_junction
        .join("nested")
        .join("..")
        .join("empty_sibling_dir");
    let traversal_dir_res = safe_delete_dir_via_handle(&traversal_dir);
    assert!(
        matches!(traversal_dir_res, Err(TweakError::Safety(_))),
        "safe_delete_dir_via_handle must reject '..' traversal beneath junction, got: {:?}",
        traversal_dir_res
    );
    assert!(
        outside_sibling_empty.is_dir(),
        "Outside directory targeted via '..' traversal must remain untouched"
    );

    // 4. Relative paths and '.' components must be rejected with TweakError::Safety
    assert!(matches!(
        safe_delete_file_via_handle(Path::new("relative_target.txt")),
        Err(TweakError::Safety(_))
    ));
    assert!(matches!(
        safe_delete_dir_via_handle(Path::new("relative_dir")),
        Err(TweakError::Safety(_))
    ));

    let real_file = cleanup_root.join("real_file.txt");
    let real_empty_dir = cleanup_root.join("real_empty_dir");
    fs::write(&real_file, b"ok").unwrap();
    fs::create_dir_all(&real_empty_dir).unwrap();

    assert!(matches!(
        safe_delete_file_via_handle(&cleanup_root.join(".").join("real_file.txt")),
        Err(TweakError::Safety(_))
    ));
    assert!(matches!(
        safe_delete_dir_via_handle(&cleanup_root.join(".").join("real_empty_dir")),
        Err(TweakError::Safety(_))
    ));
    assert!(matches!(
        safe_delete_file_via_handle(&real_file.join(".")),
        Err(TweakError::Safety(_))
    ));
    assert!(matches!(
        safe_delete_file_via_handle(Path::new(r"C:\nonexistent_volume_root_guard.tmp")),
        Err(TweakError::Safety(_))
    ));
    assert!(real_file.is_file());
    assert!(real_empty_dir.is_dir());

    // 5. Normal deletions (including dotfiles) under a real directory still succeed and return Ok(true)
    let hidden_file = cleanup_root.join(".hidden_file");
    fs::write(&hidden_file, b"ok").unwrap();
    assert!(matches!(
        safe_delete_file_via_handle(&hidden_file),
        Ok(true)
    ));
    assert!(!hidden_file.exists());
    assert!(matches!(safe_delete_file_via_handle(&real_file), Ok(true)));
    assert!(!real_file.exists());
    assert!(matches!(
        safe_delete_dir_via_handle(&real_empty_dir),
        Ok(true)
    ));
    assert!(!real_empty_dir.exists());

    let _ = fs::remove_dir(&ancestor_junction);
}

#[test]
fn test_system32_exe_resolver_found_and_not_found() {
    use win_tweak_core::get_system32_exe;

    // 1. Standard tools present on all Windows platforms
    let tools = ["cmd.exe", "powershell.exe", "netsh.exe", "bcdedit.exe"];
    for tool in tools {
        let res = get_system32_exe(tool);
        assert!(
            res.is_ok(),
            "Expected tool '{}' to resolve successfully, got: {:?}",
            tool,
            res
        );
        let path = res.unwrap();
        assert!(
            path.is_file(),
            "Resolved path '{:?}' must be an existing file",
            path
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case(tool),
            "Resolved path filename must match request: {:?}",
            path
        );
    }

    // 2. Non-existent tool must return explicit TweakError::System
    let bad_tool = "nonexistent_system_utility_99999.exe";
    let bad_res = get_system32_exe(bad_tool);
    assert!(
        bad_res.is_err(),
        "Resolving non-existent tool must fail with TweakError::System"
    );
    match bad_res.unwrap_err() {
        TweakError::System(msg) => {
            assert!(
                msg.contains(bad_tool),
                "Error message must specify missing executable name: {}",
                msg
            );
            assert!(
                msg.contains("not found in System32"),
                "Error message must clearly explain directory search: {}",
                msg
            );
        }
        other => panic!("Expected TweakError::System, got: {:?}", other),
    }
}

// =========================================================================
// 3. Ancestor Swap TOCTOU Mitigation & Handle Error Robustness Tests
// =========================================================================

#[test]
fn test_ancestor_directory_replaced_with_junction_during_traversal() {
    use win_tweak_core::cleaner::clear_safe_directory_with_stats;

    let tmp = tempdir().unwrap();
    let sandbox_root = tmp.path().join("sandbox_root");
    let layer_a = sandbox_root.join("layer_a");
    let layer_b = layer_a.join("layer_b");
    let victim_sub = layer_b.join("victim_sub");

    fs::create_dir_all(&victim_sub).unwrap();
    let inner_file = victim_sub.join("canary_inside.tmp");
    fs::write(&inner_file, b"safe to delete inside sandbox").unwrap();

    // Critical outside directory and canary file that must NEVER be touched
    let outside_vault = tmp.path().join("outside_vault");
    fs::create_dir_all(&outside_vault).unwrap();
    let critical_outside_doc = outside_vault.join("critical_payroll.docx");
    fs::write(
        &critical_outside_doc,
        b"HIGHLY_SENSITIVE_OUTSIDE_PAYROLL_DATA",
    )
    .unwrap();

    // Replace layer_b with a directory junction pointing directly to outside_vault
    let _ = fs::remove_dir_all(&layer_b);
    assert!(
        create_junction(&layer_b, &outside_vault),
        "Failed to create junction replacing layer_b"
    );

    // Run safe cleanup on sandbox_root
    let stats = clear_safe_directory_with_stats(&sandbox_root)
        .expect("Traversal must handle reparse point without crashing");

    // Outside file must remain 100% intact!
    assert!(
        critical_outside_doc.exists(),
        "Outside target was wiped via ancestor junction replacement!"
    );
    assert_eq!(
        fs::read_to_string(&critical_outside_doc).unwrap(),
        "HIGHLY_SENSITIVE_OUTSIDE_PAYROLL_DATA"
    );

    // The junction itself must not be deleted or traversed
    assert!(
        stats.files_removed == 0,
        "No files outside the sandbox should have been deleted"
    );

    let _ = fs::remove_dir(&layer_b);
}

#[test]
fn test_handle_open_failure_returns_explicit_safety_error_and_no_fallback() {
    use std::os::windows::ffi::OsStrExt;
    use win_tweak_core::cleaner::safe_delete_file_via_handle;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, OPEN_EXISTING,
    };

    let tmp = tempdir().unwrap();
    let locked_file = tmp.path().join("locked_by_another_process.tmp");
    fs::write(&locked_file, b"EXCLUSIVE_LOCKED_CONTENT").unwrap();

    // Open file without FILE_SHARE_DELETE to simulate a sharing lock
    let wide: Vec<u16> = locked_file
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let lock_handle = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x80000000,      // GENERIC_READ
            FILE_SHARE_READ, // No FILE_SHARE_DELETE or FILE_SHARE_WRITE allowed
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    assert!(
        lock_handle.is_ok(),
        "Failed to acquire exclusive read lock for test"
    );

    // safe_delete_file_via_handle MUST fail to open the handle with DELETE access and MUST return Err(TweakError::Safety)
    let res = safe_delete_file_via_handle(&locked_file);
    assert!(
        res.is_err(),
        "Must return Err when handle cannot be opened with DELETE access"
    );

    match res.unwrap_err() {
        TweakError::Safety(msg) => {
            assert!(
                msg.contains("Failed to open handle for file deletion"),
                "Expected handle open safety failure, got: {}",
                msg
            );
        }
        other => panic!("Expected TweakError::Safety, got: {:?}", other),
    }

    // Verify file still exists (proving no fallback to fs::remove_file occurred)
    assert!(
        locked_file.exists(),
        "File must still exist after handle open failure"
    );

    // Release lock
    unsafe {
        let _ = CloseHandle(lock_handle.unwrap());
    }
}

#[test]
fn test_handle_dir_deletion_failure_does_not_fallback_to_text_path() {
    use win_tweak_core::cleaner::safe_delete_dir_via_handle;

    let tmp = tempdir().unwrap();
    let non_empty_dir = tmp.path().join("non_empty_dir");
    fs::create_dir_all(&non_empty_dir).unwrap();
    let child_file = non_empty_dir.join("child.tmp");
    fs::write(&child_file, b"child content").unwrap();

    // Calling safe_delete_dir_via_handle on a non-empty directory should fail SetFileInformationByHandle
    // with STATUS_DIRECTORY_NOT_EMPTY. It must return Err(TweakError::Safety) and NOT fallback to fs::remove_dir.
    let res = safe_delete_dir_via_handle(&non_empty_dir);
    assert!(
        res.is_err(),
        "safe_delete_dir_via_handle on non-empty directory must fail via handle"
    );

    match res.unwrap_err() {
        TweakError::Safety(msg) => {
            assert!(
                msg.contains("Handle-based directory deletion"),
                "Expected handle-based directory deletion error, got: {}",
                msg
            );
        }
        other => panic!("Expected TweakError::Safety, got: {:?}", other),
    }

    assert!(
        non_empty_dir.exists(),
        "Directory must still exist after handle deletion failure"
    );
}

struct MockSpoolerServiceControl {
    is_running: bool,
    stop_calls: usize,
    start_calls: usize,
}

#[test]
fn spooler_status_failure_stops_before_cleanup() {
    struct Unavailable;
    impl win_tweak_core::SpoolerServiceController for Unavailable {
        fn is_running(&mut self) -> win_tweak_core::Result<bool> {
            Err(win_tweak_core::TweakError::System(
                "status unavailable".into(),
            ))
        }
        fn stop(&mut self) -> win_tweak_core::Result<()> {
            panic!("unexpected stop")
        }
        fn start(&mut self) -> win_tweak_core::Result<()> {
            panic!("unexpected start")
        }
    }
    let tmp = tempdir().unwrap();
    let spool = tmp.path().join("System32").join("spool").join("PRINTERS");
    fs::create_dir_all(&spool).unwrap();
    let job = spool.join("job.spl");
    fs::write(&job, b"pending").unwrap();
    assert!(win_tweak_core::repair_spooler_with_controller(
        &mut Unavailable,
        Some(&spool),
        Some(tmp.path())
    )
    .is_err());
    assert!(job.exists());
}

#[test]
fn verified_directory_handle_prevents_rename() {
    let tmp = tempdir().unwrap();
    let original = tmp.path().join("original");
    fs::create_dir(&original).unwrap();
    let guard = win_tweak_core::open_verified_dir_handle(&original).unwrap();
    assert!(fs::rename(&original, tmp.path().join("moved")).is_err());
    drop(guard);
    fs::rename(&original, tmp.path().join("moved")).unwrap();
}

#[test]
fn directory_handle_blocks_ancestor_rename() {
    let tmp = tempdir().unwrap();
    let parent = tmp.path().join("parent");
    let child = parent.join("child");
    fs::create_dir_all(&child).unwrap();
    let guard = win_tweak_core::open_verified_dir_handle(&child).unwrap();
    assert!(fs::rename(&parent, tmp.path().join("moved")).is_err());
    drop(guard);
}

#[test]
fn verified_directory_handle_succeeds_when_dir_is_in_use_without_delete_share() {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("in_use_temp");
    fs::create_dir(&dir).unwrap();

    // Simulate another process holding a handle to the directory (e.g., CWD / watcher)
    // with FILE_SHARE_READ | FILE_SHARE_WRITE and WITHOUT FILE_SHARE_DELETE.
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let other_handle = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x0001 | 0x0080, // FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
        .expect("Failed to simulate in-use directory handle")
    };

    let guard = win_tweak_core::open_verified_dir_handle(&dir).expect(
        "open_verified_dir_handle must not fail with ERROR_SHARING_VIOLATION on in-use dirs",
    );
    assert!(fs::rename(&dir, tmp.path().join("moved")).is_err());
    drop(guard);

    unsafe {
        let _ = CloseHandle(other_handle);
    }
}

impl win_tweak_core::SpoolerServiceController for MockSpoolerServiceControl {
    fn is_running(&mut self) -> win_tweak_core::Result<bool> {
        Ok(self.is_running)
    }
    fn stop(&mut self) -> win_tweak_core::Result<()> {
        self.stop_calls += 1;
        self.is_running = false;
        Ok(())
    }
    fn start(&mut self) -> win_tweak_core::Result<()> {
        self.start_calls += 1;
        self.is_running = true;
        Ok(())
    }
}

#[test]
fn test_repair_spooler_simulated_partial_and_complete_failures_and_service_restoration() {
    use std::os::windows::ffi::OsStrExt;
    use win_tweak_core::repair_spooler_with_controller;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, OPEN_EXISTING,
    };

    let tmp = tempdir().unwrap();
    let mock_windir = tmp.path().join("Windows");
    let spool_printers = mock_windir.join("System32").join("spool").join("PRINTERS");
    fs::create_dir_all(&spool_printers).unwrap();

    // 1. Partial failure scenario: 1 file is locked and cannot be deleted, 1 file is deleted
    let locked_job = spool_printers.join("FP00001.SPL");
    let normal_job = spool_printers.join("FP00001.SHD");
    fs::write(&locked_job, b"spool bytes").unwrap();
    fs::write(&normal_job, b"shadow bytes").unwrap();

    // Lock locked_job exclusively without FILE_SHARE_DELETE
    let wide: Vec<u16> = locked_job
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let lock_handle = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x80000000,
            FILE_SHARE_READ,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    assert!(lock_handle.is_ok());

    let mut mock_ctrl = MockSpoolerServiceControl {
        is_running: true,
        stop_calls: 0,
        start_calls: 0,
    };

    let res =
        repair_spooler_with_controller(&mut mock_ctrl, Some(&spool_printers), Some(&mock_windir));

    // Must be an error because files_failed > 0!
    assert!(
        res.is_err(),
        "Partial cleanup failure must be reported as error: {:?}",
        res
    );
    let err_msg = res.unwrap_err().to_string();
    assert!(
        err_msg.contains("failed") || err_msg.contains("incomplete"),
        "Error message must describe failure details: {}",
        err_msg
    );

    // CRITICAL: Verify that the Spooler service was stopped AND restored to running state!
    assert_eq!(
        mock_ctrl.stop_calls, 1,
        "Spooler service must have been stopped"
    );
    assert_eq!(
        mock_ctrl.start_calls, 1,
        "Spooler service must have been restored to running state"
    );
    assert!(
        mock_ctrl.is_running,
        "Spooler service must end up in running state"
    );

    // Release file lock
    unsafe {
        let _ = CloseHandle(lock_handle.unwrap());
    }

    // 2. Success scenario: all files unlocked
    let mut success_ctrl = MockSpoolerServiceControl {
        is_running: true,
        stop_calls: 0,
        start_calls: 0,
    };
    let success_res = repair_spooler_with_controller(
        &mut success_ctrl,
        Some(&spool_printers),
        Some(&mock_windir),
    );
    assert!(
        success_res.is_ok(),
        "Spooler repair must succeed when all files can be removed: {:?}",
        success_res
    );
    assert_eq!(success_ctrl.stop_calls, 1);
    assert_eq!(success_ctrl.start_calls, 1);
    assert!(success_ctrl.is_running);
    assert!(
        spool_printers.exists(),
        "PRINTERS root directory must be preserved"
    );
    assert!(
        !locked_job.exists(),
        "File should be cleaned on successful run"
    );

    // 3. Service initially stopped: must not start service
    let mut stopped_ctrl = MockSpoolerServiceControl {
        is_running: false,
        stop_calls: 0,
        start_calls: 0,
    };
    let stopped_res = repair_spooler_with_controller(
        &mut stopped_ctrl,
        Some(&spool_printers),
        Some(&mock_windir),
    );
    assert!(stopped_res.is_ok());
    assert_eq!(stopped_ctrl.stop_calls, 0, "No stop needed if stopped");
    assert_eq!(stopped_ctrl.start_calls, 0, "No start needed if stopped");
    assert!(!stopped_ctrl.is_running, "Must remain stopped");
}

#[test]
fn open_verified_dir_handle_rejects_dir_with_write_data_handle() {
    use std::os::windows::ffi::OsStrExt;
    use win_tweak_core::cleaner::clear_safe_directory_with_stats;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let tmp = tempdir().unwrap();
    let sandbox = tmp.path().join("sandbox");
    let writer_dir = sandbox.join("held_for_write");
    let clean_dir = sandbox.join("removable_empty");
    let sibling_file = sandbox.join("removable.tmp");
    fs::create_dir_all(&writer_dir).unwrap();
    fs::create_dir_all(&clean_dir).unwrap();
    fs::write(&sibling_file, b"cache_bytes").unwrap();

    // Hold a FILE_WRITE_DATA (0x0002) handle on the empty subdirectory, as required for FSCTL_SET_REPARSE_POINT.
    let wide: Vec<u16> = writer_dir
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let write_handle = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x0002, // FILE_WRITE_DATA
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
        .expect("Failed to open FILE_WRITE_DATA handle on test directory")
    };

    // open_verified_dir_handle (FILE_SHARE_READ only) must reject the directory with a sharing violation.
    let res = win_tweak_core::open_verified_dir_handle(&writer_dir);
    assert!(
        res.is_err(),
        "open_verified_dir_handle must reject directory held with FILE_WRITE_DATA"
    );

    // clear_safe_directory_with_stats must gracefully record dirs_failed and continue cleaning other entries.
    let stats = clear_safe_directory_with_stats(&sandbox)
        .expect("Cleanup must handle sharing violation on a subdirectory gracefully");
    assert!(
        stats.dirs_failed >= 1,
        "Expected dirs_failed >= 1 for write-locked subdirectory, got {:?}",
        stats
    );
    assert_eq!(stats.files_removed, 1);
    assert_eq!(stats.dirs_removed, 1);
    assert!(!sibling_file.exists());
    assert!(!clean_dir.exists());
    assert!(writer_dir.exists());

    unsafe {
        let _ = CloseHandle(write_handle);
    }

    // Once the writer closes its handle, open_verified_dir_handle succeeds.
    let guard = win_tweak_core::open_verified_dir_handle(&writer_dir)
        .expect("open_verified_dir_handle should succeed after FILE_WRITE_DATA handle is closed");
    drop(guard);
}

#[test]
fn locked_directory_blocks_fsctl_set_reparse_point() {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let tmp = tempdir().unwrap();
    let locked_dir = tmp.path().join("locked_empty");
    let target_dir = tmp.path().join("junction_target");
    fs::create_dir(&locked_dir).unwrap();
    fs::create_dir(&target_dir).unwrap();

    let guard = win_tweak_core::open_verified_dir_handle(&locked_dir).unwrap();

    // Attempting to open the locked directory with FILE_WRITE_DATA (needed to issue FSCTL_SET_REPARSE_POINT)
    // must fail with ERROR_SHARING_VIOLATION.
    let wide: Vec<u16> = locked_dir
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let write_open = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x0002, // FILE_WRITE_DATA (required for FSCTL_SET_REPARSE_POINT)
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };
    match write_open {
        Err(e) => assert_eq!(
            e.code(),
            ERROR_SHARING_VIOLATION.to_hresult(),
            "Expected ERROR_SHARING_VIOLATION when opening locked dir for FSCTL_SET_REPARSE_POINT, got: {e}"
        ),
        Ok(h) => {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
            panic!("Opening a locked directory with FILE_WRITE_DATA must fail");
        }
    }

    // Attempting to attach a junction via mklink /J while locked must also fail.
    assert!(
        !create_junction(&locked_dir, &target_dir),
        "Junction attachment must fail while directory is locked"
    );
    assert!(!is_reparse_point(&locked_dir));

    drop(guard);
}

#[test]
fn handle_relative_cleanup_preserves_junction_target_and_removes_regular_entries() {
    use win_tweak_core::cleaner::clear_safe_directory_with_stats;

    let tmp = tempdir().unwrap();
    let outside_target = tmp.path().join("outside_target");
    let canary = outside_target.join("protected.txt");
    fs::create_dir_all(&outside_target).unwrap();
    fs::write(&canary, "DO_NOT_DELETE").unwrap();

    let sandbox = tmp.path().join("cache_root");
    let nested = sandbox.join("nested");
    let empty_sub = sandbox.join("empty_sub");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(&empty_sub).unwrap();

    let top_file = sandbox.join("top.tmp");
    let nested_file = nested.join("inner.tmp");
    fs::write(&top_file, b"12345").unwrap();
    fs::write(&nested_file, b"67890").unwrap();

    let junction = sandbox.join("redir_junction");
    assert!(
        create_junction(&junction, &outside_target),
        "Failed to create junction for handle-relative cleanup test"
    );

    let stats = clear_safe_directory_with_stats(&sandbox)
        .expect("Handle-relative cleanup must complete without aborting on skipped junction");
    assert_eq!(stats.files_removed, 2);
    assert_eq!(stats.dirs_removed, 2);
    assert_eq!(stats.bytes_freed, 10);
    assert!(stats.files_failed >= 1, "Junction entry should be skipped");

    assert!(!top_file.exists());
    assert!(!nested_file.exists());
    assert!(!nested.exists());
    assert!(!empty_sub.exists());
    assert!(sandbox.exists(), "Sandbox root itself must remain");
    assert!(
        canary.exists(),
        "File inside junction target must NEVER be deleted"
    );
    assert_eq!(fs::read_to_string(&canary).unwrap(), "DO_NOT_DELETE");

    let _ = fs::remove_dir(&junction);
}
