use std::process::Command;

#[test]
fn plan_rejects_mutating_actions_before_dispatch() {
    let scratch = tempfile::tempdir().unwrap();
    let export = scratch.path().join("unexpected.json");
    for args in [
        vec!["--restore-defaults"],
        vec!["--snapshot", "snapshot_test.json"],
        vec!["--restore-point"],
        vec!["--daemon"],
        vec!["--daemon-once"],
        vec!["--export-profile", export.to_str().unwrap()],
        vec!["--clean-caches"],
        vec!["--flush-ram"],
        vec!["--export-report", "txt"],
        vec!["--repair", "sfc"],
        vec!["--upgrade-apps"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
            .args(["--safe", "--plan", "--json"])
            .args(args)
            .env("USERPROFILE", scratch.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["Success"], false);
        assert!(report["Message"].as_str().unwrap().contains("--plan"));
        assert!(!export.exists());
        assert!(!scratch.path().join("WindowsTweakTool_Backup").exists());
    }
}

#[test]
fn text_plan_reports_conflicting_options() {
    let output = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
        .args(["--plan", "--tweak", "dns_cf", "--tweak", "dns_gg"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stdout).unwrap().contains("Error:"));
}

#[test]
fn plan_rejects_unsupported_tweak_and_creates_no_backup() {
    let scratch = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
        .args(["--plan", "--json", "--tweak", "msimode"])
        .env("USERPROFILE", scratch.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["Success"], false);
    assert!(!scratch.path().join("WindowsTweakTool_Backup").exists());
}

#[test]
fn non_elevated_mutating_commands_fail_without_creating_backup() {
    if win_tweak_core::is_elevated() {
        return;
    }

    let scratch = tempfile::tempdir().unwrap();
    for args in [
        vec!["--safe", "--json"],
        vec!["--restore-defaults", "--json"],
        vec!["--restore-point", "--json"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
            .args(&args)
            .env("USERPROFILE", scratch.path())
            .output()
            .unwrap();
        let code = output.status.code().unwrap_or(0);
        assert!(
            code == 2 || code == 5,
            "Expected elevation/failure exit code (2 or 5) for {:?}, got {}",
            args,
            code
        );
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["Success"], false);
        assert!(
            !scratch.path().join("WindowsTweakTool_Backup").exists(),
            "Non-elevated {:?} must not create WindowsTweakTool_Backup",
            args
        );
    }
}

#[test]
fn plan_rejects_competing_read_only_actions() {
    for flag in [
        "--list-snapshots",
        "--check",
        "--recommend",
        "--hardware-diag",
        "--startup",
        "--disk-health",
        "--dns-bench",
        "--dpc",
        "--debloat-list",
        "--anticheat-check",
        "--gui",
        "--diff-profile=unused.json",
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
            .args(["--safe", "--plan", "--json", flag])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{flag}");
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["Success"], false);
        assert!(report["Message"].as_str().unwrap().contains("--plan"));
    }
}

#[test]
fn profile_comparison_rejects_retired_keys_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("case.json");
    for key in ["msimode", "large_system_cache"] {
        std::fs::write(&profile, serde_json::json!(["startup", key]).to_string()).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
            .args(["--json", "--diff-profile"])
            .arg(&profile)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["Success"], false);
        assert!(report["Message"].as_str().unwrap().contains(key));
    }
}
