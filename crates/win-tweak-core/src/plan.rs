use crate::presets::validate_keys;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PlanItem {
    pub key: String,
    pub supported: bool,
    pub reasons: Vec<String>,
    pub advisories: Vec<String>,
    pub reversible: bool,
    pub requires_restart: bool,
    pub sensitive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TweakPlan {
    pub success: bool,
    pub read_only: bool,
    pub requires_administrator_for_apply: bool,
    pub items: Vec<PlanItem>,
    pub errors: Vec<String>,
    pub message: String,
    pub title: String,
    pub icon: String,
}

pub fn get_tweak_plan(keys: &[String], catalog_keys: &[&str], gui: bool) -> TweakPlan {
    build_plan(keys, catalog_keys, gui, true)
}

pub fn get_catalog_readiness(catalog_keys: &[&str]) -> TweakPlan {
    let keys: Vec<_> = catalog_keys.iter().map(|key| (*key).to_string()).collect();
    build_plan(&keys, catalog_keys, true, false)
}

fn build_plan(
    keys: &[String],
    catalog_keys: &[&str],
    gui: bool,
    validate_selection: bool,
) -> TweakPlan {
    let restart_keys = [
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
    ];

    let sensitive_keys = [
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
    ];

    let catalog_set: std::collections::HashSet<&str> = catalog_keys.iter().copied().collect();
    let mut items = Vec::with_capacity(keys.len());
    let mut errors = Vec::new();

    if validate_selection {
        if let Err(e) = validate_keys(keys, catalog_keys, gui) {
            errors.push(e.to_string());
        }
    }

    let dns_count = keys
        .iter()
        .filter(|k| k.starts_with("dns_") || *k == "doh_encrypted")
        .count();
    let has_sec_conflict =
        keys.iter().any(|k| k == "coreisolation") && keys.iter().any(|k| k == "harden_dma");

    for key in keys {
        let is_supported = catalog_set.contains(key.as_str());
        let mut reasons = Vec::new();
        let mut advisories = Vec::new();

        if !is_supported {
            reasons.push(format!("Unknown option: {}", key));
        }

        if validate_selection {
            if dns_count > 1 && (key.starts_with("dns_") || key == "doh_encrypted") {
                reasons.push("Conflicting DNS provider selection: multiple DNS choices cannot be active simultaneously.".to_string());
            }
            if has_sec_conflict && (key == "coreisolation" || key == "harden_dma") {
                reasons.push("Conflicting security option: Core Isolation and Kernel DMA cannot be applied simultaneously.".to_string());
            }
        }

        if !gui && (key == "autoBooster" || key == "autoRamClean") {
            reasons.push("Requires a running GUI session.".to_string());
        }

        if key == "msimode" {
            reasons.push("GPU MSI mode is marked unavailable: per-device PCI Interrupt Management cannot be safely verified on this machine.".to_string());
        }

        if key == "large_system_cache" {
            reasons.push("LargeSystemCache is marked unavailable: it is a server-only setting that starves application memory on desktops and causes stutter and app hangs.".to_string());
        }

        if key == "hags_boost" {
            advisories.push("HAGS depends on GPU and driver support; on some systems it causes black screens, crashes or frozen app windows. Leave it to Windows unless you need it.".to_string());
        }

        if key == "harden_ransomware" {
            advisories.push("Controlled Folder Access silently blocks unrecognized apps (games, launchers, mods) from saving to Documents, Desktop and Pictures.".to_string());
        }

        let is_reversible = crate::catalog::find_tweak(key).is_some_and(|t| t.reversible);
        if !is_reversible {
            advisories.push(
                "This action cannot be fully undone by a configuration snapshot.".to_string(),
            );
        }

        let is_sensitive = sensitive_keys.contains(&key.as_str());
        if is_sensitive {
            advisories.push(
                "Review the effect on security, services and application compatibility."
                    .to_string(),
            );
        }

        let req_restart = restart_keys.contains(&key.as_str());
        if req_restart {
            advisories.push("A restart may be required.".to_string());
        }

        items.push(PlanItem {
            key: key.clone(),
            supported: reasons.is_empty(),
            reasons,
            advisories,
            reversible: is_reversible,
            requires_restart: req_restart,
            sensitive: is_sensitive,
        });
    }

    let unsupported_count = items.iter().filter(|i| !i.supported).count();
    let success = if validate_selection {
        unsupported_count == 0 && errors.is_empty()
    } else {
        errors.is_empty()
    };

    let message = if success && validate_selection {
        format!("Plan ready for {} option(s).", items.len())
    } else if !validate_selection {
        format!(
            "Catalog readiness checked: {} option(s) evaluated.",
            items.len()
        )
    } else if !errors.is_empty() {
        errors.join("; ")
    } else {
        format!("{} unsupported option(s) detected.", unsupported_count)
    };

    TweakPlan {
        success,
        read_only: true,
        requires_administrator_for_apply: true,
        items,
        errors,
        message,
        title: "Review selected changes".to_string(),
        icon: if success {
            "Information".to_string()
        } else {
            "Warning".to_string()
        },
    }
}
