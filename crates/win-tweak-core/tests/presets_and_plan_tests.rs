use tempfile::tempdir;

#[test]
fn selection_the_size_of_the_catalog_still_checks_conflicts() {
    let catalog = ["dns_cf", "dns_gg"];
    let keys = catalog.map(str::to_owned);
    assert!(!get_tweak_plan(&keys, &catalog, false).success);
    assert!(win_tweak_core::plan::get_catalog_readiness(&catalog).success);
}
use win_tweak_core::catalog::get_catalog;
use win_tweak_core::error::TweakError;
use win_tweak_core::plan::get_tweak_plan;
use win_tweak_core::presets::{export_profile, get_presets, import_profile, validate_keys};

#[test]
fn test_all_builtin_presets_integrity_and_catalog_validity() {
    let presets = get_presets();
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    let expected_presets = [
        "Safe",
        "Balanced",
        "Gaming",
        "Performance",
        "Privacy",
        "Max",
    ];
    for preset_name in expected_presets {
        let preset = presets.get(preset_name).unwrap_or_else(|| {
            panic!(
                "Built-in preset '{}' must exist in presets map",
                preset_name
            )
        });

        assert!(!preset.id.is_empty(), "Preset ID must not be empty");
        assert!(
            !preset.name_ar.is_empty(),
            "Preset Arabic name must not be empty"
        );
        assert!(
            !preset.name_en.is_empty(),
            "Preset English name must not be empty"
        );
        assert!(
            !preset.description_ar.is_empty(),
            "Arabic description must not be empty"
        );
        assert!(
            !preset.description_en.is_empty(),
            "English description must not be empty"
        );
        assert!(
            preset.accent_color.starts_with('#'),
            "Accent color must be hex format"
        );
        assert!(!preset.keys.is_empty(), "Preset keys must not be empty");

        // Every key in preset must exist in catalog
        for key in &preset.keys {
            assert!(
                catalog_keys.contains(&key.as_str()),
                "Preset '{}' references unknown catalog key: {}",
                preset_name,
                key
            );
        }

        // Must pass key validation without error in both CLI and GUI modes
        assert!(
            validate_keys(&preset.keys, &catalog_keys, false).is_ok(),
            "Preset '{}' must be valid in CLI mode",
            preset_name
        );
        assert!(
            validate_keys(&preset.keys, &catalog_keys, true).is_ok(),
            "Preset '{}' must be valid in GUI mode",
            preset_name
        );
    }
}

#[test]
fn test_validate_keys_dns_conflict_matrix() {
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    let dns_keys = [
        "dns_cf",
        "dns_gg",
        "dns_quad9",
        "dns_adguard",
        "doh_encrypted",
    ];

    // 1. Single DNS option must pass
    for dns in dns_keys {
        let keys = vec![dns.to_string()];
        let res = validate_keys(&keys, &catalog_keys, false);
        assert!(res.is_ok(), "Single DNS option '{}' must be valid", dns);
    }

    // 2. Conflicting pairs must be rejected
    for i in 0..dns_keys.len() {
        for j in (i + 1)..dns_keys.len() {
            let conflict_keys = vec![dns_keys[i].to_string(), dns_keys[j].to_string()];
            let res = validate_keys(&conflict_keys, &catalog_keys, false);
            assert!(
                res.is_err(),
                "DNS pair ('{}', '{}') must be rejected as conflicting",
                dns_keys[i],
                dns_keys[j]
            );
            match res.unwrap_err() {
                TweakError::Catalog(msg) => {
                    assert_eq!(msg, "Conflicting DNS providers.");
                }
                other => panic!("Expected TweakError::Catalog, got: {:?}", other),
            }
        }
    }

    // 3. All 5 together must be rejected
    let all_dns: Vec<String> = dns_keys.iter().map(|k| k.to_string()).collect();
    let res_all = validate_keys(&all_dns, &catalog_keys, false);
    assert!(res_all.is_err());
}

#[test]
fn test_validate_keys_security_conflict_coreisolation_vs_harden_dma() {
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    // Isolated each is fine
    assert!(validate_keys(&["coreisolation".to_string()], &catalog_keys, false).is_ok());
    assert!(validate_keys(&["harden_dma".to_string()], &catalog_keys, false).is_ok());

    // Both together must be rejected
    let conflict = vec!["coreisolation".to_string(), "harden_dma".to_string()];
    let res = validate_keys(&conflict, &catalog_keys, false);
    assert!(res.is_err());
    match res.unwrap_err() {
        TweakError::Catalog(msg) => {
            assert!(msg.contains("Conflicting security options: Core Isolation and Kernel DMA"));
        }
        other => panic!("Expected TweakError::Catalog, got: {:?}", other),
    }
}

#[test]
fn test_validate_keys_bounds_and_duplicates() {
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    // 1. Empty list
    let empty_res = validate_keys(&[], &catalog_keys, false);
    assert!(empty_res.is_err());
    match empty_res.unwrap_err() {
        TweakError::Catalog(msg) => {
            assert!(msg.contains("between 1 and 128 options"));
        }
        other => panic!("Expected boundary error, got: {:?}", other),
    }

    // 2. Exceeding 128 items
    let mut large_list = Vec::new();
    for i in 0..129 {
        large_list.push(format!("opt_{}", i));
    }
    let large_res = validate_keys(&large_list, &catalog_keys, false);
    assert!(large_res.is_err());
    match large_res.unwrap_err() {
        TweakError::Catalog(msg) => {
            assert!(msg.contains("between 1 and 128 options"));
        }
        other => panic!("Expected boundary error, got: {:?}", other),
    }

    // 3. Duplicate items
    let dups = vec![
        "safe".to_string(),
        "telemetry".to_string(),
        "safe".to_string(),
    ];
    let dup_res = validate_keys(&dups, &catalog_keys, false);
    assert!(dup_res.is_err());
    match dup_res.unwrap_err() {
        TweakError::Catalog(msg) => {
            assert_eq!(msg, "Duplicate profile options.");
        }
        other => panic!("Expected duplicate error, got: {:?}", other),
    }

    // 4. Unknown option
    let unknown = vec!["totally_nonexistent_key_9999".to_string()];
    let unk_res = validate_keys(&unknown, &catalog_keys, false);
    assert!(unk_res.is_err());
    match unk_res.unwrap_err() {
        TweakError::Catalog(msg) => {
            assert!(msg.contains("Unknown profile option: totally_nonexistent_key_9999"));
        }
        other => panic!("Expected unknown key error, got: {:?}", other),
    }
}

#[test]
fn test_validate_keys_gui_only_constraints() {
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    // autoBooster
    let res_cli_booster = validate_keys(&["autoBooster".to_string()], &catalog_keys, false);
    assert!(res_cli_booster.is_err());
    match res_cli_booster.unwrap_err() {
        TweakError::Catalog(msg) => {
            assert!(msg.contains("requires a running graphical session"));
        }
        other => panic!("Expected GUI-only error, got: {:?}", other),
    }
    assert!(validate_keys(&["autoBooster".to_string()], &catalog_keys, true).is_ok());

    // autoRamClean
    let res_cli_ram = validate_keys(&["autoRamClean".to_string()], &catalog_keys, false);
    assert!(res_cli_ram.is_err());
    match res_cli_ram.unwrap_err() {
        TweakError::Catalog(msg) => {
            assert!(msg.contains("requires a running graphical session"));
        }
        other => panic!("Expected GUI-only error, got: {:?}", other),
    }
    assert!(validate_keys(&["autoRamClean".to_string()], &catalog_keys, true).is_ok());
}

#[test]
fn test_plan_prevalidation_attributes_and_advisories() {
    let catalog = get_catalog();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    // 1. Restart keys detection
    let restart_test_keys = vec![
        "performance".to_string(),
        "gamemode".to_string(),
        "hags_boost".to_string(),
        "timerres".to_string(),
    ];
    let restart_plan = get_tweak_plan(&restart_test_keys, &catalog_keys, false);
    assert!(restart_plan.success);
    assert!(restart_plan.read_only);
    assert!(restart_plan.requires_administrator_for_apply);
    for item in &restart_plan.items {
        assert!(
            item.requires_restart,
            "Key '{}' must require restart",
            item.key
        );
        assert!(
            item.advisories.iter().any(|a| a.contains("restart")),
            "Key '{}' must include restart advisory",
            item.key
        );
    }

    // Explicit check for msimode (truthfully marked unsupported)
    let msi_plan = get_tweak_plan(&["msimode".to_string()], &catalog_keys, false);
    assert!(!msi_plan.success);
    assert_eq!(msi_plan.items.len(), 1);
    assert!(!msi_plan.items[0].supported);
    assert!(msi_plan.items[0]
        .reasons
        .iter()
        .any(|r| r.contains("GPU MSI")));

    // 2. Sensitive keys detection
    let sensitive_test_keys = vec![
        "coreisolation".to_string(),
        "edge_purge".to_string(),
        "asr_rules".to_string(),
    ];
    let sensitive_plan = get_tweak_plan(&sensitive_test_keys, &catalog_keys, false);
    assert!(sensitive_plan.success);
    for item in &sensitive_plan.items {
        assert!(
            item.sensitive,
            "Key '{}' must be marked sensitive",
            item.key
        );
        assert!(
            item.advisories
                .iter()
                .any(|a| a.contains("Review the effect")),
            "Key '{}' must include sensitivity advisory",
            item.key
        );
    }

    // 3. Reversibility detection
    let non_rev_keys = vec![
        "cleanup".to_string(),
        "debloat".to_string(),
        "shadercache".to_string(),
    ];
    let non_rev_plan = get_tweak_plan(&non_rev_keys, &catalog_keys, false);
    assert!(non_rev_plan.success);
    for item in &non_rev_plan.items {
        assert!(
            !item.reversible,
            "Key '{}' must be non-reversible",
            item.key
        );
        assert!(
            item.advisories
                .iter()
                .any(|a| a.contains("cannot be fully undone")),
            "Key '{}' must include non-reversible advisory",
            item.key
        );
    }

    // 4. Conflicting options plan fails
    let conflict_plan = get_tweak_plan(
        &["dns_cf".to_string(), "dns_gg".to_string()],
        &catalog_keys,
        false,
    );
    assert!(!conflict_plan.success);
    assert!(!conflict_plan.errors.is_empty());
    assert!(conflict_plan.message.contains("Conflicting DNS providers"));

    // 5. Full catalog readiness check
    let full_plan = win_tweak_core::plan::get_catalog_readiness(&catalog_keys);
    assert!(full_plan.success);
    assert_eq!(full_plan.items.len(), catalog.len());
}

#[test]
fn test_import_and_export_profile_roundtrip() {
    let tmp = tempdir().unwrap();
    let profile_path = tmp.path().join("custom_gaming_preset.json");

    let keys_to_export = vec![
        "safe".to_string(),
        "telemetry".to_string(),
        "gamemode".to_string(),
        "cs2".to_string(),
    ];

    // Export
    export_profile(&profile_path, &keys_to_export).expect("Export profile should succeed");
    assert!(profile_path.exists());

    // Import
    let imported_keys = import_profile(&profile_path).expect("Import profile should succeed");
    assert_eq!(imported_keys, keys_to_export);
}

#[test]
fn test_import_profile_formats_and_error_handling() {
    let tmp = tempdir().unwrap();

    // 1. Array format: ["safe", "telemetry"]
    let array_file = tmp.path().join("array_profile.json");
    std::fs::write(&array_file, r#"["safe", "telemetry", "performance"]"#).unwrap();
    let arr_keys = import_profile(&array_file).unwrap();
    assert_eq!(arr_keys, vec!["safe", "telemetry", "performance"]);

    // 2. Object with "keys"
    let obj_keys_file = tmp.path().join("obj_keys_profile.json");
    std::fs::write(&obj_keys_file, r#"{"keys": ["safe", "gamemode"]}"#).unwrap();
    let obj_keys = import_profile(&obj_keys_file).unwrap();
    assert_eq!(obj_keys, vec!["safe", "gamemode"]);

    // 3. Object with "Options" (case resilience)
    let obj_opts_file = tmp.path().join("obj_opts_profile.json");
    std::fs::write(&obj_opts_file, r#"{"Options": ["safe", "win11ui"]}"#).unwrap();
    let obj_opts = import_profile(&obj_opts_file).unwrap();
    assert_eq!(obj_opts, vec!["safe", "win11ui"]);

    // 4. Non-existent file
    let missing_file = tmp.path().join("non_existent_profile.json");
    let missing_res = import_profile(&missing_file);
    assert!(missing_res.is_err());
    match missing_res.unwrap_err() {
        TweakError::Profile(msg) => assert!(msg.contains("Failed to read profile")),
        other => panic!("Expected Profile error, got: {:?}", other),
    }

    // 5. Invalid JSON / Empty object
    let invalid_file = tmp.path().join("invalid_profile.json");
    std::fs::write(&invalid_file, r#"{"unknown": 123}"#).unwrap();
    let inv_res = import_profile(&invalid_file);
    assert!(inv_res.is_err());
    match inv_res.unwrap_err() {
        TweakError::Profile(msg) => assert!(msg.contains("Invalid profile format")),
        other => panic!("Expected Profile error, got: {:?}", other),
    }
}

#[test]
fn test_new_performance_tweaks_catalog_and_preset_wiring() {
    let catalog = get_catalog();
    let catalog_map: std::collections::HashMap<&str, &win_tweak_core::catalog::TweakDefinition> =
        catalog.iter().map(|t| (t.key, t)).collect();

    let new_keys = ["ntfs_perf", "visual_effects_perf"];
    // Opt-in only / retired: must stay in the catalog (old profiles) but never ship in presets.
    let opt_in_keys = ["large_system_cache", "hags_boost", "harden_ransomware"];

    // 1. Verify existence, reversibility, and localized names
    for key in new_keys.iter().chain(opt_in_keys.iter()).copied() {
        let def = catalog_map
            .get(key)
            .unwrap_or_else(|| panic!("Key '{}' must exist in catalog", key));
        assert!(def.reversible, "Key '{}' must be marked reversible", key);
        assert!(
            !def.name_ar.is_empty(),
            "Key '{}' must have Arabic name",
            key
        );
        assert!(
            !def.name_en.is_empty(),
            "Key '{}' must have English name",
            key
        );
        assert!(
            !def.gui_only,
            "Key '{}' must be supported in CLI as well",
            key
        );
    }

    // 2. Verify wiring into presets: Gaming, Performance, Max
    let presets = get_presets();
    for preset_id in ["Gaming", "Performance", "Max"] {
        let p = presets.get(preset_id).unwrap();
        for key in new_keys {
            assert!(
                p.keys.contains(&key.to_string()),
                "Preset '{}' must contain new performance tweak '{}'",
                preset_id,
                key
            );
        }
    }
    for (preset_id, p) in presets.iter() {
        for key in opt_in_keys {
            assert!(
                !p.keys.contains(&key.to_string()),
                "Preset '{}' must not include risky opt-in tweak '{}'",
                preset_id,
                key
            );
        }
    }

    // large_system_cache is retired: the plan must flag it unsupported.
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
    let lsc_plan = get_tweak_plan(&["large_system_cache".to_string()], &catalog_keys, false);
    assert!(!lsc_plan.success);
    assert!(!lsc_plan.items[0].supported);

    // 3. Verify plan generation and restart attributes
    let plan_keys: Vec<String> = new_keys.iter().map(|k| k.to_string()).collect();
    let plan = get_tweak_plan(&plan_keys, &catalog_keys, false);
    assert!(plan.success);
    assert_eq!(plan.items.len(), 2);
    for item in &plan.items {
        assert!(
            item.requires_restart,
            "Key '{}' must have requires_restart = true",
            item.key
        );
        assert!(
            item.reversible,
            "Key '{}' must be marked reversible in plan",
            item.key
        );
    }

    let keys = ["visual_effects_perf".to_string()];
    let report = win_tweak_core::presets::diff_keys(&keys, false).unwrap();
    let mask = report
        .items
        .iter()
        .find(|item| item.name == "UserPreferencesMask")
        .unwrap();
    assert_eq!(mask.kind, "Binary");
    assert_eq!(
        mask.proposed_value,
        serde_json::json!([144, 18, 3, 128, 16, 0, 0, 0])
    );
    let animate = report
        .items
        .iter()
        .find(|item| item.name == "MinAnimate")
        .unwrap();
    assert_eq!(animate.kind, "String");
    assert_eq!(animate.proposed_value, serde_json::json!("0"));
}

#[test]
fn test_catalog_metadata_completeness_and_plan_parity() {
    use std::collections::HashSet;
    use win_tweak_core::catalog::RiskTier;

    let catalog = get_catalog();
    assert_eq!(catalog.len(), 71, "Catalog must contain all 71 tweaks");

    let expected_restart: HashSet<&str> = [
        "performance",
        "gamemode",
        "gfx_pipeline",
        "msimode",
        "timerres",
        "startup",
        "coreisolation",
        "harden_lsa",
        "harden_dma",
        "gaming_nic",
        "cpu_unpark",
        "cpu_pcores",
        "disk_io",
        "memory_mgmt",
        "fast_startup",
        "ntfs_perf",
        "hags_boost",
        "visual_effects_perf",
        "gpu_priority",
        "tcp_latency",
    ]
    .into_iter()
    .collect();

    let expected_sensitive: HashSet<&str> = [
        "coreisolation",
        "edge_purge",
        "harden_scripthost",
        "harden_rdp",
        "harden_ransomware",
        "hags_boost",
        "asr_rules",
        "exploit_guard",
        "services",
        "aggressive",
    ]
    .into_iter()
    .collect();

    for def in &catalog {
        assert!(
            !def.description_en.trim().is_empty(),
            "Key '{}' must have non-empty description_en",
            def.key
        );
        assert!(
            !def.description_ar.trim().is_empty(),
            "Key '{}' must have non-empty description_ar",
            def.key
        );
        assert!(
            def.description_en.chars().count() < 140,
            "Key '{}' description_en exceeds 140 chars ({})",
            def.key,
            def.description_en.chars().count()
        );
        assert!(
            def.description_ar.chars().count() < 140,
            "Key '{}' description_ar exceeds 140 chars ({})",
            def.key,
            def.description_ar.chars().count()
        );
        assert_eq!(
            def.advisory_en.is_some(),
            def.advisory_ar.is_some(),
            "Key '{}' must pair advisory_en and advisory_ar",
            def.key
        );
        if let (Some(a_en), Some(a_ar)) = (def.advisory_en, def.advisory_ar) {
            assert!(!a_en.trim().is_empty());
            assert!(!a_ar.trim().is_empty());
        }
        assert_eq!(
            def.requires_restart,
            expected_restart.contains(def.key),
            "Key '{}' requires_restart mismatch",
            def.key
        );
        assert_eq!(
            def.risk_tier == RiskTier::Advanced,
            expected_sensitive.contains(def.key),
            "Key '{}' RiskTier::Advanced sensitivity mismatch",
            def.key
        );
    }

    // Verify build_plan derives restart, sensitivity, and targeted advisories from TweakDefinition
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
    let full_plan = win_tweak_core::plan::get_catalog_readiness(&catalog_keys);
    for item in &full_plan.items {
        assert_eq!(
            item.requires_restart,
            expected_restart.contains(item.key.as_str()),
            "PlanItem requires_restart mismatch for '{}'",
            item.key
        );
        assert_eq!(
            item.sensitive,
            expected_sensitive.contains(item.key.as_str()),
            "PlanItem sensitive mismatch for '{}'",
            item.key
        );
    }

    let targeted_plan = get_tweak_plan(
        &["hags_boost".to_string(), "harden_ransomware".to_string()],
        &catalog_keys,
        true,
    );
    assert!(targeted_plan.success);
    let hags = targeted_plan
        .items
        .iter()
        .find(|i| i.key == "hags_boost")
        .unwrap();
    assert!(hags.advisories.iter().any(|a| a.contains("black screens")));
    let ransom = targeted_plan
        .items
        .iter()
        .find(|i| i.key == "harden_ransomware")
        .unwrap();
    assert!(ransom
        .advisories
        .iter()
        .any(|a| a.contains("Controlled Folder Access")));
}
