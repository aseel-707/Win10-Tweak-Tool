use clap::Parser;
use tempfile::tempdir;
use win_tweak_cli::CliArgs;

#[test]
fn test_cli_parse_presets() {
    let args_safe = CliArgs::try_parse_from(["win-tweak-cli", "--safe"]).unwrap();
    assert!(args_safe.safe);
    assert!(!args_safe.gaming);

    let args_gaming = CliArgs::try_parse_from(["win-tweak-cli", "--gaming"]).unwrap();
    assert!(args_gaming.gaming);

    let args_boost = CliArgs::try_parse_from(["win-tweak-cli", "--boost"]).unwrap();
    assert!(args_boost.performance);

    let args_perf = CliArgs::try_parse_from(["win-tweak-cli", "--perf"]).unwrap();
    assert!(args_perf.performance);

    let args_max = CliArgs::try_parse_from(["win-tweak-cli", "--max"]).unwrap();
    assert!(args_max.max);

    let args_restore = CliArgs::try_parse_from(["win-tweak-cli", "--restore-defaults"]).unwrap();
    assert!(args_restore.restore_defaults);

    let args_restore_alias = CliArgs::try_parse_from(["win-tweak-cli", "--restore"]).unwrap();
    assert!(args_restore_alias.restore_defaults);
}

#[test]
fn test_cli_parse_individual_tweaks_and_positional() {
    let args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "-t",
        "telemetry",
        "--tweak",
        "gamemode",
        "cs2",
        "msimode",
    ])
    .unwrap();

    assert_eq!(args.tweaks, vec!["telemetry", "gamemode"]);
    assert_eq!(args.keys, vec!["cs2", "msimode"]);
}

#[test]
fn test_cli_parse_profile_and_flags() {
    let tmp = tempdir().unwrap();
    let profile_path = tmp.path().join("my_profile.json");
    std::fs::write(&profile_path, r#"["safe", "telemetry"]"#).unwrap();

    let args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--profile",
        profile_path.to_str().unwrap(),
        "--plan",
        "--json",
        "--silent",
    ])
    .unwrap();

    assert_eq!(args.profile, Some(profile_path));
    assert!(args.plan);
    assert!(args.json);
    assert!(args.silent);
}

#[test]
fn test_cli_parse_check() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--check"]).unwrap();
    assert!(args.check);
}

#[test]
fn test_cli_parse_explicit_cli_flag() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--cli", "--check"]).unwrap();
    assert!(args.cli);
    assert!(args.check);

    let args_short = CliArgs::try_parse_from(["win-tweak-cli", "-c", "--safe"]).unwrap();
    assert!(args_short.cli);
    assert!(args_short.safe);
}

#[test]
fn test_cli_parse_export_profile_and_run() {
    let tmp = tempdir().unwrap();
    let export_path = tmp.path().join("exported_safe.json");

    let args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--safe",
        "--export-profile",
        export_path.to_str().unwrap(),
        "--json",
    ])
    .unwrap();

    assert_eq!(args.export_profile, Some(export_path.clone()));
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 0, "Export profile must succeed with code 0");
    assert!(export_path.exists(), "Exported profile file must exist");

    // Verify file content can be imported
    let keys = win_tweak_core::presets::import_profile(&export_path).unwrap();
    assert!(!keys.is_empty(), "Exported profile must contain keys");
}

#[test]
fn test_cli_run_no_action_returns_code_2() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--json"]).unwrap();
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 2, "No-op invocation must return code 2");
}

#[test]
fn test_cli_run_check_action_returns_code_0() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--check", "--json"]).unwrap();
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 0, "Check action must succeed with code 0");
}

#[test]
fn test_cli_run_recommend_action_returns_code_0() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--recommend", "--json"]).unwrap();
    assert!(args.recommend);
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 0, "Recommend action must succeed with code 0");
}

#[test]
fn test_cli_run_dpc_action_returns_code_0() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--dpc", "--json"]).unwrap();
    assert!(args.dpc);
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 0, "DPC latency action must succeed with code 0");
}

#[test]
fn test_cli_run_dns_bench_action_returns_code_0() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--dns-bench", "--json"]).unwrap();
    assert!(args.dns_bench);
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 0, "DNS benchmark action must succeed with code 0");
}

#[test]
fn test_cli_run_debloat_list_action_returns_code_0() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--debloat-list", "--json"]).unwrap();
    assert!(args.debloat_list);
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 0, "Debloat list action must succeed with code 0");
}

#[test]
fn test_cli_run_anticheat_check_returns_code_0() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--anticheat-check", "--json"]).unwrap();
    assert!(args.anticheat_check);
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 0, "Anti-cheat check action must succeed with code 0");
}

#[test]
fn test_cli_run_diff_profile_valid_and_tampered() {
    let tmp = tempdir().unwrap();
    let profile_path = tmp.path().join("gaming_signed.json");

    // 1. Export Gaming profile with SHA-256
    let export_args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--gaming",
        "--export-profile",
        profile_path.to_str().unwrap(),
        "--json",
    ])
    .unwrap();
    assert_eq!(win_tweak_cli::run_cli_with_args(export_args), 0);

    // 2. Run --diff-profile on valid signed profile
    let diff_args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--diff-profile",
        profile_path.to_str().unwrap(),
        "--json",
    ])
    .unwrap();
    assert_eq!(diff_args.diff_profile, Some(profile_path.clone()));
    assert_eq!(win_tweak_cli::run_cli_with_args(diff_args), 0);

    // 3. Tamper with keys inside exported profile JSON while keeping old checksum
    let raw = std::fs::read_to_string(&profile_path).unwrap();
    let tampered = raw.replace("\"safe\"", "\"aggressive\"");
    assert_ne!(raw, tampered);
    std::fs::write(&profile_path, tampered).unwrap();

    // --diff-profile must fail integrity check with code 1
    let diff_tampered_args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--diff-profile",
        profile_path.to_str().unwrap(),
        "--json",
    ])
    .unwrap();
    assert_eq!(win_tweak_cli::run_cli_with_args(diff_tampered_args), 1);

    // --profile --plan must also fail integrity check with code 1
    let plan_tampered_args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--profile",
        profile_path.to_str().unwrap(),
        "--plan",
        "--json",
    ])
    .unwrap();
    assert_eq!(win_tweak_cli::run_cli_with_args(plan_tampered_args), 1);
}

#[test]
fn test_cli_run_daemon_once_returns_code_0() {
    let args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--daemon",
        "--daemon-once",
        "--daemon-interval",
        "1000",
        "--json",
    ])
    .unwrap();
    assert!(args.daemon);
    assert!(args.daemon_once);
    assert_eq!(args.daemon_interval, Some(1000));
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 0, "Daemon single cycle must succeed with code 0");
}

#[test]
fn test_cli_parse_balanced_and_privacy_presets() {
    let args_balanced = CliArgs::try_parse_from(["win-tweak-cli", "--balanced"]).unwrap();
    assert!(args_balanced.balanced);
    assert!(!args_balanced.privacy);

    let args_privacy = CliArgs::try_parse_from(["win-tweak-cli", "--privacy"]).unwrap();
    assert!(args_privacy.privacy);
    assert!(!args_privacy.balanced);
}

#[test]
fn test_cli_run_hardware_diag_and_startup_list_return_code_0() {
    let hw_args = CliArgs::try_parse_from(["win-tweak-cli", "--hardware-diag", "--json"]).unwrap();
    assert!(hw_args.hardware_diag);
    assert_eq!(win_tweak_cli::run_cli_with_args(hw_args), 0);

    let hw_alias = CliArgs::try_parse_from(["win-tweak-cli", "--hardware"]).unwrap();
    assert!(hw_alias.hardware_diag);

    let startup_args =
        CliArgs::try_parse_from(["win-tweak-cli", "--startup-list", "--json"]).unwrap();
    assert!(startup_args.startup);
    assert_eq!(win_tweak_cli::run_cli_with_args(startup_args), 0);
}

#[test]
fn test_cli_run_repair_unknown_task_and_non_elevated_rejection() {
    let args = CliArgs::try_parse_from(["win-tweak-cli", "--repair", "unknown_task_xyz", "--json"])
        .unwrap();
    let code = win_tweak_cli::run_cli_with_args(args);
    if win_tweak_core::is_elevated() {
        assert_eq!(
            code, 1,
            "Elevated --repair with unknown task must return code 1"
        );
    } else {
        assert_eq!(
            code, 5,
            "Non-elevated --repair must fail closed with code 5"
        );
    }
}

#[test]
fn test_cli_run_export_profile_without_tweaks_returns_code_2() {
    let tmp = tempdir().unwrap();
    let export_path = tmp.path().join("empty_export.json");
    let args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--export-profile",
        export_path.to_str().unwrap(),
        "--json",
    ])
    .unwrap();
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(
        code, 2,
        "Export profile without selected tweaks must return code 2"
    );
    assert!(!export_path.exists());
}

#[test]
fn test_cli_run_missing_profile_returns_code_1() {
    let tmp = tempdir().unwrap();
    let missing = tmp.path().join("does_not_exist_profile.json");
    let args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--profile",
        missing.to_str().unwrap(),
        "--plan",
        "--json",
    ])
    .unwrap();
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(code, 1, "Missing profile file must return code 1");
}

#[test]
fn test_cli_plan_success_text_and_json_and_key_deduplication() {
    use std::process::Command;

    // 1. Text output mode for valid --plan
    let text_out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
        .args(["--balanced", "--plan"])
        .output()
        .unwrap();
    assert_eq!(text_out.status.code(), Some(0));
    let stdout_text = String::from_utf8(text_out.stdout).unwrap();
    assert!(stdout_text.contains("== Execution Plan Preview =="));
    assert!(stdout_text.contains("[SUPPORTED]"));

    // 2. JSON output mode + deduplication across preset (--safe), -t, and positional keys
    // Safe preset already includes "safe" and "telemetry"; passing them again via -t and positional
    // must be deduplicated cleanly rather than failing with "Duplicate profile options."
    let json_out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
        .args([
            "--safe",
            "-t",
            "telemetry",
            "safe",
            "gamemode",
            "--plan",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(json_out.status.code(), Some(0));
    let report: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
    assert_eq!(report["Success"], true);
    assert_eq!(report["ReadOnly"], true);
    let items = report["Items"].as_array().unwrap();
    let keys: Vec<&str> = items.iter().map(|i| i["Key"].as_str().unwrap()).collect();
    let safe_count = keys.iter().filter(|&&k| k == "safe").count();
    let tel_count = keys.iter().filter(|&&k| k == "telemetry").count();
    assert_eq!(safe_count, 1, "Key 'safe' must be deduplicated");
    assert_eq!(tel_count, 1, "Key 'telemetry' must be deduplicated");
    assert!(
        keys.contains(&"gamemode"),
        "Positional key 'gamemode' must be included"
    );
}

#[test]
fn test_format_batch_result_text_groups_applied_failed_and_skipped() {
    use std::path::PathBuf;
    use win_tweak_core::operations::{BatchItemStatus, BatchResult, BatchResultItem};

    let res = BatchResult {
            partial_rollback_key: None,
        verified_count: 1,
        blocked_count: 0,
        success: false,
        results: vec![
            BatchResultItem {
                key: "safe".to_string(),
                status: BatchItemStatus::Applied,
                success: true,
                message: "Applied".to_string(),
                reversible: true,
                verified: true,
                block_cause: None,
            },
            BatchResultItem {
                key: "telemetry".to_string(),
                status: BatchItemStatus::Failed,
                success: false,
                message: "Access denied writing HKLM\\SOFTWARE\\Policies".to_string(),
                reversible: true,
                verified: false,
                block_cause: None,
            },
            BatchResultItem {
                key: "copilot".to_string(),
                status: BatchItemStatus::Skipped,
                success: false,
                message: "Skipped after earlier failure".to_string(),
                reversible: true,
                verified: false,
                block_cause: None,
            },
        ],
        snapshot_path: Some(PathBuf::from("C:\\Snapshots\\snapshot_20261211_103012.json")),
        message: "Applied 1, Failed 1, Skipped 1.\ntelemetry: Access denied writing HKLM\\SOFTWARE\\Policies".to_string(),
        title: "Apply".to_string(),
        icon: "Error".to_string(),
    };

    let output = win_tweak_cli::format_batch_result_text(&res);
    assert!(output.contains("Status: Completed with errors"));
    assert!(output.contains("Applied (1):"));
    assert!(output.contains("(safe)"));
    assert!(output.contains("Failed (1):"));
    assert!(output.contains("(telemetry): Access denied writing HKLM\\SOFTWARE\\Policies"));
    assert!(output.contains("Skipped (1):"));
    assert!(output.contains("(copilot): Skipped after earlier failure"));
    assert!(output.contains("snapshot_20261211_103012.json"));
}

#[test]
fn test_cli_parse_list_snapshots_and_snapshot_flags() {
    let list_args =
        CliArgs::try_parse_from(["win-tweak-cli", "--list-snapshots", "--json"]).unwrap();
    assert!(list_args.list_snapshots);
    assert!(list_args.json);

    let restore_snap_args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--restore-defaults",
        "--snapshot",
        "snapshot_20261210_184210.json",
        "--tweak",
        "timerres",
        "gamemode",
    ])
    .unwrap();
    assert!(restore_snap_args.restore_defaults);
    assert_eq!(
        restore_snap_args.snapshot,
        Some(std::path::PathBuf::from("snapshot_20261210_184210.json"))
    );
    assert_eq!(restore_snap_args.tweaks, vec!["timerres"]);
    assert_eq!(restore_snap_args.keys, vec!["gamemode"]);
}

#[test]
fn test_cli_snapshot_without_restore_defaults_returns_code_2() {
    let args = CliArgs::try_parse_from([
        "win-tweak-cli",
        "--snapshot",
        "snapshot_20261210_184210.json",
        "--json",
    ])
    .unwrap();
    let code = win_tweak_cli::run_cli_with_args(args);
    assert_eq!(
        code, 2,
        "--snapshot without --restore-defaults must return code 2"
    );
}

#[test]
fn test_cli_list_snapshots_json_includes_valid_and_corrupt_entries() {
    use win_tweak_core::Snapshot;

    let scratch = tempdir().unwrap();
    let backup_dir = scratch.path().join("WindowsTweakTool_Backup");
    let _journal = win_tweak_core::Journal::new(Some(backup_dir.clone())).unwrap();

    let mut v3_snap = Snapshot {
        version: 3,
        created_at: "2026-12-09T21:15:04Z".to_string(),
        status: "PartiallyRestored".to_string(),
        options: vec!["timerres".to_string(), "gamemode".to_string()],
        restored_keys: vec!["gamemode".to_string()],
        ..Default::default()
    };
    v3_snap.registry.insert(
        "hkcu\\software\\microsoft\\windows\\currentversion\\run_disabled|wintweaktest_clilistsnapshots"
            .to_string(),
        win_tweak_core::RegistrySnapshotEntry {
            path: r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled".to_string(),
            name: "WinTweakTest_CliListSnapshots".to_string(),
            key_existed: false,
            exists: false,
            kind: None,
            value: None,
            owners: vec!["timerres".to_string()],
        },
    );
    std::fs::write(
        backup_dir.join("snapshot_20261209_211504.json"),
        serde_json::to_string_pretty(&v3_snap).unwrap(),
    )
    .unwrap();
    std::fs::write(
        backup_dir.join("snapshot_20261210_184210.json"),
        "{ corrupt json",
    )
    .unwrap();

    // `--list-snapshots` reads the machine-protected `%ProgramData%\WindowsTweakTool\Backups`
    // directory (not `%USERPROFILE%`), so exercise the same listing code on an isolated
    // temporary directory instead of spawning the CLI against the real machine location.
    let snapshots = win_tweak_core::Journal::list_snapshots_in_dir(&backup_dir).unwrap();
    let snaps_value = serde_json::to_value(&snapshots).unwrap();
    let snaps = snaps_value.as_array().unwrap();
    assert_eq!(snaps.len(), 2);

    // Newest first: corrupt snapshot with Error field
    assert_eq!(snaps[0]["Filename"], "snapshot_20261210_184210.json");
    assert_eq!(snaps[0]["Status"], "Corrupt");
    assert!(snaps[0]["Error"].as_str().is_some());

    // Older: valid v3 snapshot with PendingKeys
    assert_eq!(snaps[1]["Filename"], "snapshot_20261209_211504.json");
    assert_eq!(snaps[1]["Status"], "PartiallyRestored");
    assert_eq!(snaps[1]["Version"], 3);
    assert_eq!(snaps[1]["PendingKeys"], serde_json::json!(["timerres"]));
    assert!(snaps[1].get("Error").is_none());
}

#[test]
fn test_cli_list_snapshots_when_backup_dir_missing_creates_nothing() {
    use std::process::Command;

    let scratch = tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
        .args(["--list-snapshots", "--json"])
        .env("USERPROFILE", scratch.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["Success"], true);
    assert_eq!(report["Count"], 0);
    assert!(!scratch.path().join("WindowsTweakTool_Backup").exists());
}

#[test]
fn test_cli_resolve_snapshot_path_prefers_journal_dir_for_relative_name() {
    let tmp = tempdir().unwrap();
    let snap_dir = tmp.path().join("snapshots");
    let journal = win_tweak_core::Journal::new(Some(snap_dir.clone())).unwrap();
    let snap_file = snap_dir.join("snapshot_20261210_184210.json");
    std::fs::write(&snap_file, "{}").unwrap();

    let resolved = win_tweak_cli::resolve_snapshot_path(
        &journal,
        std::path::Path::new("snapshot_20261210_184210.json"),
    );
    assert_eq!(resolved, snap_file);
}

#[test]
fn test_cli_export_profile_unknown_key_returns_code_2_without_writing_file() {
    use std::process::Command;

    let tmp = tempdir().unwrap();
    let export_path = tmp.path().join("unknown_key_profile.json");
    let out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
        .args([
            "not_a_real_tweak_key",
            "--export-profile",
            export_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "--export-profile with unknown key must return code 2"
    );
    assert!(
        !export_path.exists(),
        "--export-profile with unknown key must not create the file"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["Success"], false);
    assert!(report["Message"].as_str().is_some_and(|m| !m.is_empty()));
}

#[test]
fn test_cli_export_profile_conflicting_dns_keys_returns_code_2_without_writing_file() {
    use std::process::Command;

    let tmp = tempdir().unwrap();
    let export_path = tmp.path().join("conflicting_dns_profile.json");
    let out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
        .args([
            "dns_cf",
            "dns_gg",
            "--export-profile",
            export_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "--export-profile with conflicting DNS keys must return code 2"
    );
    assert!(
        !export_path.exists(),
        "--export-profile with conflicting keys must not create the file"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["Success"], false);
    assert!(report["Message"].as_str().is_some_and(|m| !m.is_empty()));
}

#[test]
fn test_cli_export_report_invalid_format_returns_code_2() {
    use std::process::Command;

    let out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
        .args(["--export-report", "invalid_format", "--json"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "--export-report with invalid format must return code 2"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["Success"], false);
    assert!(report["Message"].as_str().is_some_and(|m| !m.is_empty()));
}

#[test]
fn test_cli_rejects_gui_flags_standalone_and_combined_without_side_effects() {
    use std::process::Command;

    let scratch = tempdir().unwrap();
    let backup_dir = win_tweak_core::Journal::default_dir();
    let backup_existed = backup_dir.exists();

    for args in [
        vec!["--gui"],
        vec!["-g"],
        vec!["--gui", "--safe"],
        vec!["-g", "--safe"],
        vec!["--gui", "--check"],
    ] {
        // Text mode: exit code 2, message on stderr, no backup dir created
        let text_out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
            .args(&args)
            .env("USERPROFILE", scratch.path())
            .output()
            .unwrap();
        assert_eq!(
            text_out.status.code(),
            Some(2),
            "Expected exit code 2 for text {:?}",
            args
        );
        let stderr = String::from_utf8(text_out.stderr).unwrap();
        assert!(
            stderr.contains("win-tweak-tool"),
            "Expected stderr to direct GUI launch to win-tweak-tool for {:?}, got: {}",
            args,
            stderr
        );
        assert!(
            backup_dir.exists() == backup_existed,
            "Rejected {:?} must not create backup directory",
            args
        );

        // JSON mode: exit code 2, structured JSON error on stdout, no backup dir created
        let json_out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
            .args(&args)
            .arg("--json")
            .env("USERPROFILE", scratch.path())
            .output()
            .unwrap();
        assert_eq!(
            json_out.status.code(),
            Some(2),
            "Expected exit code 2 for JSON {:?}",
            args
        );
        let report: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
        assert_eq!(report["Success"], false);
        assert!(
            report["Message"]
                .as_str()
                .is_some_and(|m| m.contains("win-tweak-tool")),
            "Expected JSON Message to reference win-tweak-tool for {:?}, got: {}",
            args,
            report
        );
        assert!(
            backup_dir.exists() == backup_existed,
            "Rejected JSON {:?} must not create backup directory",
            args
        );
    }
}

#[test]
fn test_cli_rejects_conflicting_primary_actions_and_invalid_modifiers() {
    use std::process::Command;

    let scratch = tempdir().unwrap();
    let backup_dir = win_tweak_core::Journal::default_dir();
    let backup_existed = backup_dir.exists();
    let export_path = scratch.path().join("should_not_exist.json");
    let export_arg = export_path.to_str().unwrap();

    let conflict_cases: Vec<Vec<&str>> = vec![
        vec!["--list-snapshots", "--snapshot", "foo.json"],
        vec![
            "--restore-defaults",
            "--safe",
            "--export-profile",
            export_arg,
        ],
        vec!["--check", "--safe"],
        vec!["--flush-ram", "--clean-caches"],
        vec!["--restore-point", "--gaming"],
        vec!["--check", "--daemon-interval", "1000"],
        vec!["--check", "--daemon-interval", "5000"],
        vec!["--safe", "--plan", "--daemon-interval", "5000"],
    ];

    for args in conflict_cases {
        // Text mode
        let text_out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
            .args(&args)
            .env("USERPROFILE", scratch.path())
            .output()
            .unwrap();
        assert_eq!(
            text_out.status.code(),
            Some(2),
            "Expected exit code 2 for conflicting text invocation {:?}",
            args
        );
        let stderr = String::from_utf8(text_out.stderr).unwrap();
        assert!(
            !stderr.trim().is_empty(),
            "Expected non-empty stderr for conflicting invocation {:?}",
            args
        );
        assert!(
            !export_path.exists(),
            "Conflicting invocation {:?} must not create export file",
            args
        );
        assert!(
            backup_dir.exists() == backup_existed,
            "Conflicting invocation {:?} must not create backup directory",
            args
        );

        // JSON mode
        let json_out = Command::new(env!("CARGO_BIN_EXE_win-tweak-cli"))
            .args(&args)
            .arg("--json")
            .env("USERPROFILE", scratch.path())
            .output()
            .unwrap();
        assert_eq!(
            json_out.status.code(),
            Some(2),
            "Expected exit code 2 for conflicting JSON invocation {:?}",
            args
        );
        let report: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
        assert_eq!(report["Success"], false);
        assert!(
            report["Message"].as_str().is_some_and(|m| !m.is_empty()),
            "Expected non-empty JSON Message for conflicting invocation {:?}",
            args
        );
        assert!(
            !export_path.exists(),
            "Conflicting JSON invocation {:?} must not create export file",
            args
        );
        assert!(
            backup_dir.exists() == backup_existed,
            "Conflicting JSON invocation {:?} must not create backup directory",
            args
        );
    }
}

#[test]
fn test_clean_cache_dirs_best_effort_warns_without_failing_on_locked_file() {
    use std::os::windows::fs::OpenOptionsExt;

    let tmp = tempdir().unwrap();
    let cache_dir = tmp.path().join("temp_cache");
    std::fs::create_dir_all(&cache_dir).unwrap();

    let unlocked = cache_dir.join("stale.tmp");
    let locked = cache_dir.join("in_use.tmp");
    std::fs::write(&unlocked, b"unlocked_bytes").unwrap();
    std::fs::write(&locked, b"locked").unwrap();

    let _lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();

    let summary =
        win_tweak_cli::clean_cache_dirs_best_effort(std::slice::from_ref(&cache_dir), || Ok(()));
    assert!(summary.success());
    assert!(summary.recycle_bin_emptied);
    assert_eq!(summary.bytes_freed, 14);
    assert_eq!(summary.files_skipped_locked, 1);
    assert_eq!(summary.dirs_skipped_locked, 0);
    assert_eq!(summary.dirs_skipped_non_empty, 0);
    assert_eq!(summary.warnings.len(), 1);
    assert!(summary.errors.is_empty());
    assert!(!unlocked.exists());
    assert!(locked.exists());

    let json = summary.to_json_value();
    assert_eq!(json["Success"], true);
    assert_eq!(json["BytesFreed"], 14);
    assert_eq!(json["FilesSkippedLocked"], 1);
    assert_eq!(json["DirsSkippedLocked"], 0);
    assert_eq!(json["DirsSkippedNonEmpty"], 0);
    assert_eq!(json["Errors"].as_array().unwrap().len(), 0);
    assert_eq!(json["Warnings"].as_array().unwrap().len(), 1);
    assert!(json["Message"]
        .as_str()
        .unwrap()
        .contains("skipped 1 locked file(s)"));
}

#[test]
fn test_clean_cache_dirs_best_effort_fails_on_protected_path() {
    let summary = win_tweak_cli::clean_cache_dirs_best_effort(
        &[std::path::PathBuf::from(r"C:\Windows\System32")],
        || Ok(()),
    );
    assert!(!summary.success());
    assert_eq!(summary.errors.len(), 1);
    assert_eq!(summary.to_json_value()["Success"], false);
}

#[test]
fn test_format_batch_result_text_includes_applied_partial_skip_warning() {
    use win_tweak_core::operations::{BatchItemStatus, BatchResult, BatchResultItem};

    let res = BatchResult {
        success: true,
        results: vec![
            BatchResultItem {
                key: "cleanup".to_string(),
                status: BatchItemStatus::Applied,
                success: true,
                message: "Applied with warning: cleanup: skipped 2 locked file(s) still in use by running processes".to_string(),
                reversible: false,
                verified: false,
                block_cause: None,
            },
            BatchResultItem {
                key: "safe".to_string(),
                status: BatchItemStatus::Applied,
                success: true,
                message: "Applied and verified".to_string(),
                reversible: true,
                verified: true,
                block_cause: None,
            },
        ],
        snapshot_path: None,
        message: "Applied 2 option(s). Verified 1. Some changes require a restart.\nWarnings:\ncleanup: skipped 2 locked file(s) still in use by running processes".to_string(),
        title: "Apply".to_string(),
        icon: "Information".to_string(),
        verified_count: 1,
        blocked_count: 0,
        partial_rollback_key: None,
    };

    let output = win_tweak_cli::format_batch_result_text(&res);
    assert!(output.contains("Status: Success"));
    assert!(output.contains("Applied (2):"));
    assert!(output.contains("(cleanup): Applied with warning: cleanup: skipped 2 locked file(s)"));
    assert!(output.contains("Warnings:"));
}

#[test]
fn test_format_restore_outcome_json_and_text_with_skipped_keys() {
    use std::path::Path;
    use win_tweak_core::RestoreOutcome;

    let selected_keys: Vec<String> = [
        "safe",
        "telemetry",
        "cleanup",
        "extcleanup",
        "shadercache",
        "ramopt",
        "debloat",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let outcome = RestoreOutcome {
        restored_keys: vec!["safe".to_string(), "telemetry".to_string()],
        restored_count: 2,
        skipped_irreversible_keys: vec![
            "cleanup".to_string(),
            "extcleanup".to_string(),
            "shadercache".to_string(),
            "ramopt".to_string(),
            "debloat".to_string(),
        ],
        manual_appx_pending: false,
    };

    // 1. Default journal mode (no --snapshot)
    let json = win_tweak_cli::format_restore_outcome_json(None, &selected_keys, &outcome);
    assert_eq!(json["Success"], true);
    assert_eq!(json["RestoredCount"], 2);
    assert_eq!(json["SelectedKeys"], serde_json::json!(selected_keys));
    assert_eq!(
        json["SkippedKeys"],
        serde_json::json!(["cleanup", "extcleanup", "shadercache", "ramopt", "debloat"])
    );
    assert_eq!(json["ManualAppxPending"], false);
    assert_eq!(json["Message"], "Restored 2 recorded option(s).");
    assert!(json.get("Snapshot").is_none());

    let text = win_tweak_cli::format_restore_outcome_text(None, &selected_keys, &outcome);
    assert!(text.contains("Restored 2 recorded option(s) from journal."));
    assert!(text.contains(
        "Skipped irreversible/action-only key(s): cleanup, extcleanup, shadercache, ramopt, debloat"
    ));

    // 2. Explicit --snapshot mode
    let snap_path = Path::new(r"C:\ProgramData\Win10TweakTool\Snapshots\snapshot_test.json");
    let snap_json =
        win_tweak_cli::format_restore_outcome_json(Some(snap_path), &selected_keys, &outcome);
    assert_eq!(snap_json["Success"], true);
    assert_eq!(snap_json["Snapshot"], snap_path.display().to_string());
    assert_eq!(snap_json["RestoredCount"], 2);
    assert_eq!(snap_json["SelectedKeys"], serde_json::json!(selected_keys));
    assert_eq!(
        snap_json["SkippedKeys"],
        serde_json::json!(["cleanup", "extcleanup", "shadercache", "ramopt", "debloat"])
    );
    assert_eq!(snap_json["ManualAppxPending"], false);
    assert!(snap_json["Message"]
        .as_str()
        .unwrap()
        .contains("Restored 2 selected option(s) from snapshot:"));

    let snap_text =
        win_tweak_cli::format_restore_outcome_text(Some(snap_path), &selected_keys, &outcome);
    assert!(snap_text.contains("Restored 2 selected option(s) from snapshot:"));
    assert!(snap_text.contains(
        "Skipped irreversible/action-only key(s): cleanup, extcleanup, shadercache, ramopt, debloat"
    ));

    // 3. Full restore (no skipped keys) omits the skipped line in plain text
    let full_outcome = RestoreOutcome {
        restored_keys: vec!["safe".to_string()],
        restored_count: 1,
        skipped_irreversible_keys: Vec::new(),
        manual_appx_pending: false,
    };
    let full_json = win_tweak_cli::format_restore_outcome_json(Some(snap_path), &[], &full_outcome);
    assert_eq!(full_json["Success"], true);
    assert_eq!(full_json["RestoredCount"], 1);
    assert_eq!(full_json["SelectedKeys"], serde_json::json!([]));
    assert_eq!(full_json["SkippedKeys"], serde_json::json!([]));
    assert_eq!(full_json["ManualAppxPending"], false);
    assert!(full_json["Message"]
        .as_str()
        .unwrap()
        .contains("Restored full snapshot:"));

    let full_text = win_tweak_cli::format_restore_outcome_text(Some(snap_path), &[], &full_outcome);
    assert!(full_text.contains("Restored full snapshot:"));
    assert!(!full_text.contains("Skipped irreversible/action-only"));

    // 4. Partial restore with pending manual AppX work
    let manual_outcome = RestoreOutcome {
        restored_keys: vec!["safe".to_string()],
        restored_count: 1,
        skipped_irreversible_keys: Vec::new(),
        manual_appx_pending: true,
    };
    let manual_snap_json =
        win_tweak_cli::format_restore_outcome_json(Some(snap_path), &[], &manual_outcome);
    assert_eq!(manual_snap_json["Success"], false);
    assert_eq!(manual_snap_json["ManualAppxPending"], true);
    assert!(manual_snap_json["Message"]
        .as_str()
        .unwrap()
        .contains("Partial restore of"));

    let manual_journal_json =
        win_tweak_cli::format_restore_outcome_json(None, &[], &manual_outcome);
    assert_eq!(manual_journal_json["Success"], true);
    assert_eq!(manual_journal_json["ManualAppxPending"], true);
    assert!(manual_journal_json["Message"]
        .as_str()
        .unwrap()
        .contains("Restore is partial: provisioned package changes need manual review."));
}
