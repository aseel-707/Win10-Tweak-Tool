use serde_json::json;
use tempfile::tempdir;
use win_tweak_core::catalog::get_catalog;
use win_tweak_core::journal::Journal;
use win_tweak_core::operations::invoke_tweak_batch;
use win_tweak_core::presets::validate_keys;
use win_tweak_core::registry::{reg_get_raw, reg_remove_value, reg_set_raw};

#[test]
fn test_nested_snapshots_rejected() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    let snap1 = journal.start_snapshot(&["safe".to_string()]);
    assert!(snap1.is_ok());

    let snap2 = journal.start_snapshot(&["performance".to_string()]);
    assert!(snap2.is_err());

    let _ = journal.complete_snapshot("Completed", &[]);
}

#[test]
fn test_initial_journal_is_durable_before_apply() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    let snap_path = journal.start_snapshot(&["safe".to_string()]).unwrap();
    assert!(snap_path.exists());

    let content = std::fs::read_to_string(&snap_path).unwrap();
    let snap: win_tweak_core::models::Snapshot = serde_json::from_str(&content).unwrap();

    assert_eq!(snap.version, 3);
    assert_eq!(snap.status, "InProgress");
    assert_eq!(snap.options, vec!["safe"]);

    let _ = journal.complete_snapshot("Completed", &[]);
}

#[test]
fn test_unknown_key_rejected_before_snapshot() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    let res = invoke_tweak_batch(&["nonexistent_tweak".to_string()], false, &journal);
    assert!(res.is_err());
    assert!(!journal.is_active());
}

#[test]
fn test_conflicting_options_rejected() {
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    // Multiple DNS providers rejected
    let res = validate_keys(
        &["dns_cf".to_string(), "dns_gg".to_string()],
        &catalog_keys,
        false,
    );
    assert!(res.is_err());

    // Conflicting security (coreisolation + harden_dma) rejected
    let res2 = validate_keys(
        &["coreisolation".to_string(), "harden_dma".to_string()],
        &catalog_keys,
        false,
    );
    assert!(res2.is_err());
}

#[test]
fn test_gui_only_rejected_in_cli() {
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    let res = validate_keys(&["autoBooster".to_string()], &catalog_keys, false);
    assert!(res.is_err());

    let res_gui = validate_keys(&["autoBooster".to_string()], &catalog_keys, true);
    assert!(res_gui.is_ok());
}

#[test]
fn test_registry_roundtrip_all_types() {
    let test_key = "HKCU:\\Software\\WinTweakTest_IsolatedParity";

    // DWord
    reg_set_raw(test_key, "ValDword", &json!(42), "DWord").unwrap();
    let (k, v) = reg_get_raw(test_key, "ValDword").unwrap().unwrap();
    assert_eq!(k, "DWord");
    assert_eq!(v, json!(42));

    // QWord
    reg_set_raw(test_key, "ValQword", &json!(9000000000u64), "QWord").unwrap();
    let (k, v) = reg_get_raw(test_key, "ValQword").unwrap().unwrap();
    assert_eq!(k, "QWord");
    assert_eq!(v, json!(9000000000u64));

    // String
    reg_set_raw(test_key, "ValString", &json!("hello_tweak"), "String").unwrap();
    let (k, v) = reg_get_raw(test_key, "ValString").unwrap().unwrap();
    assert_eq!(k, "String");
    assert_eq!(v, json!("hello_tweak"));

    // MultiString
    reg_set_raw(
        test_key,
        "ValMulti",
        &json!(["line1", "line2"]),
        "MultiString",
    )
    .unwrap();
    let (k, v) = reg_get_raw(test_key, "ValMulti").unwrap().unwrap();
    assert_eq!(k, "MultiString");
    assert_eq!(v, json!(["line1", "line2"]));

    // Binary
    reg_set_raw(test_key, "ValBin", &json!([0, 128, 255]), "Binary").unwrap();
    let (k, v) = reg_get_raw(test_key, "ValBin").unwrap().unwrap();
    assert_eq!(k, "Binary");
    assert_eq!(v, json!([0, 128, 255]));

    // Cleanup
    let _ = reg_remove_value(test_key, "ValDword");
    let _ = reg_remove_value(test_key, "ValQword");
    let _ = reg_remove_value(test_key, "ValString");
    let _ = reg_remove_value(test_key, "ValMulti");
    let _ = reg_remove_value(test_key, "ValBin");
}

#[test]
fn test_journal_rollback_and_ownership() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
    let test_key = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
    let val_name = "WinTweakTest_ParitySharedValue";

    // Set initial state
    reg_set_raw(test_key, val_name, &json!(10), "DWord").unwrap();

    // Start snapshot A with option "optA"
    journal.start_snapshot(&["optA".to_string()]).unwrap();
    journal.set_current_key(Some("optA".to_string()));
    journal
        .set_reg(test_key, val_name, &json!(20), "DWord")
        .unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Verify it changed to 20
    let (_, val) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(val, json!(20));

    // Revert optA
    let count = journal.revert(&["optA".to_string()]).unwrap();
    assert_eq!(count, 1);

    // Verify restored back to 10
    let (_, val_after) = reg_get_raw(test_key, val_name).unwrap().unwrap();
    assert_eq!(val_after, json!(10));

    // Cleanup
    let _ = reg_remove_value(test_key, val_name);
}
