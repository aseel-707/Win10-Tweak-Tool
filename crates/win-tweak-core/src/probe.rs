//! Unified read-only live state probe engine covering all 71 catalog tweaks.
//!
//! All probes are strictly read-only and never mutate Windows settings or require UAC
//! elevation for readable keys. Expensive system queries (netsh TCP globals, active power
//! scheme, active adapter DNS, BCD) are cached per scan so `probe_all_tweaks()` stays fast.

use crate::catalog::{catalog_slice, find_tweak, TweakDefinition};
use crate::error::TweakError;
use crate::journal::Journal;
use crate::models::{
    LiveStateReport, RegistryDiffItem, TweakLiveState, TweakLiveStatus, TweakProbeEntry,
    TweakScope, WriteBlockCause,
};
use crate::network::{
    query_active_adapter_dns, query_tcp_global_fields, AdapterDnsList, TcpGlobalFields,
    DNS_PROVIDERS,
};
use crate::power::{
    get_active_power_scheme, get_power_setting_value, CPMAXCORES, CPMINCORES, HETEROPOLICY,
    SCHEDPOLICY, SUB_PROCESSOR,
};
use crate::registry::RegistryReadCache;
use indexmap::IndexMap;
use std::sync::{Arc, Mutex};

const SERVICES_STANDARD: &[&str] = &[
    "DiagTrack",
    "dmwappushservice",
    "RetailDemo",
    "Fax",
    "MapsBroker",
    "RemoteRegistry",
    "RemoteAccess",
    "XblAuthManager",
    "XblGameSave",
    "XboxNetApiSvc",
    "lfsvc",
    "PhoneSvc",
    "SensorService",
];

const SERVICES_AGGRESSIVE: &[&str] = &["SysMain", "WSearch", "WerSvc", "PcaSvc"];

/// Journalability classification for a tweak key during selective rollback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackKeyKind {
    /// Standard reversible tweak (or unknown key) that must be present in a snapshot
    /// when explicitly requested for rollback.
    Journaled,
    /// Action-only, runtime/GUI-only, or retired tweak that never captures rollback
    /// baselines and is always skipped as non-restorable during selective rollback.
    AlwaysNonJournalable,
    /// Irreversible (`reversible: false`) tweak (`debloat`, `provisioned_app`) that may
    /// conditionally capture AppX baseline entries in a snapshot.
    ConditionalIrreversible,
}

/// Returns `true` if `key` is an always-non-journalable action-only, runtime/GUI-only,
/// or retired tweak that never captures rollback baselines in a snapshot.
pub fn is_always_non_journalable_tweak(key: &str) -> bool {
    matches!(
        key,
        "cleanup"
            | "extcleanup"
            | "rebuildicons"
            | "shadercache"
            | "winsxs"
            | "ramopt"
            | "autoBooster"
            | "autoRamClean"
            | "msimode"
            | "large_system_cache"
    )
}

/// Returns `true` if `key` is a conditional `reversible: false` tweak that may capture
/// AppX baseline entries in a snapshot (`debloat`, `provisioned_app`).
pub fn is_conditional_irreversible_tweak(key: &str) -> bool {
    matches!(key, "debloat" | "provisioned_app")
}

/// Classifies how `key` participates in journal snapshot capture and rollback.
pub fn classify_rollback_key(key: &str) -> RollbackKeyKind {
    if is_always_non_journalable_tweak(key) {
        RollbackKeyKind::AlwaysNonJournalable
    } else if is_conditional_irreversible_tweak(key)
        || find_tweak(key).is_some_and(|def| !def.reversible)
    {
        RollbackKeyKind::ConditionalIrreversible
    } else {
        RollbackKeyKind::Journaled
    }
}

/// Returns `true` if `key` is a one-shot action, package-removal, GUI daemon, or retired
/// tweak that does not have a persistent toggleable Windows configuration state.
pub fn is_action_only_tweak(key: &str) -> bool {
    is_always_non_journalable_tweak(key) || is_conditional_irreversible_tweak(key)
}

pub(crate) fn is_pure_registry_tweak(key: &str) -> bool {
    !is_action_only_tweak(key)
        && !matches!(
            key,
            "services"
                | "aggressive"
                | "cpu_unpark"
                | "cpu_pcores"
                | "timerres"
                | "network"
                | "tcp_latency"
                | "gaming_nic"
                | "storage_latency"
        )
        && !key.starts_with("dns_")
}

fn tweak_needs_probe_cache(key: &str) -> bool {
    matches!(
        key,
        "cpu_unpark" | "cpu_pcores" | "timerres" | "network" | "tcp_latency" | "gaming_nic"
    ) || key.starts_with("dns_")
}

fn action_only_detail(key: &str) -> &'static str {
    match key {
        "cleanup" | "extcleanup" | "rebuildicons" | "shadercache" | "winsxs" | "ramopt" => {
            "One-shot cleanup or cache maintenance action"
        }
        "debloat" | "provisioned_app" => "One-shot AppX package removal action",
        "autoBooster" | "autoRamClean" => "Background GUI daemon toggle",
        "msimode" | "large_system_cache" => "Unavailable / retired tweak",
        _ => "Action-only tweak",
    }
}

fn registry_path_scope(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.contains("hkcu") || lower.contains("hkey_current_user") {
        "HKCU"
    } else if lower.contains("hklm") || lower.contains("hkey_local_machine") {
        "HKLM"
    } else {
        "System"
    }
}

pub(crate) fn derive_scope_from_entries(
    entries: &[TweakProbeEntry],
    has_system: bool,
) -> TweakScope {
    if has_system {
        return TweakScope::System;
    }
    let mut has_hkcu = false;
    let mut has_hklm = false;
    for entry in entries {
        match entry.scope.as_str() {
            "HKCU" => has_hkcu = true,
            "HKLM" => has_hklm = true,
            _ => return TweakScope::System,
        }
    }
    match (has_hklm, has_hkcu) {
        (true, true) => TweakScope::HklmAndHkcu,
        (true, false) => TweakScope::Hklm,
        (false, true) => TweakScope::Hkcu,
        (false, false) => TweakScope::System,
    }
}

pub(crate) fn summarize_status(matched: usize, total: usize) -> TweakLiveStatus {
    if total == 0 {
        TweakLiveStatus::ActionOnly
    } else if matched == total {
        TweakLiveStatus::Active
    } else if matched == 0 {
        TweakLiveStatus::Inactive
    } else {
        TweakLiveStatus::Partial
    }
}

fn format_json_value(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => "<none>".to_string(),
        serde_json::Value::Array(arr) if arr.len() > 8 => format!("[{} bytes]", arr.len()),
        other => other.to_string(),
    }
}

fn entries_from_registry_diffs(diffs: &[RegistryDiffItem]) -> Vec<TweakProbeEntry> {
    diffs
        .iter()
        .map(|d| TweakProbeEntry {
            scope: registry_path_scope(&d.path).to_string(),
            target: if d.name.is_empty() {
                format!("{}\\(Default)", d.path)
            } else {
                format!("{}\\{}", d.path, d.name)
            },
            current: d.current_value.as_ref().map(format_json_value),
            expected: format_json_value(&d.proposed_value),
            matched: !d.will_change,
        })
        .collect()
}

fn build_state_from_entries(
    key: &str,
    entries: Vec<TweakProbeEntry>,
    has_system: bool,
    detail: Option<String>,
) -> TweakLiveState {
    let total_checks = entries.len();
    let matched_checks = entries.iter().filter(|e| e.matched).count();
    let mismatched_checks = total_checks.saturating_sub(matched_checks);
    let status = summarize_status(matched_checks, total_checks);
    let scope = derive_scope_from_entries(&entries, has_system);
    TweakLiveState {
        key: key.to_string(),
        status,
        scope,
        total_checks,
        matched_checks,
        mismatched_checks,
        block_cause: None,
        detail,
        entries,
    }
}

fn build_tcp_probe_state(
    key: &str,
    mut entries: Vec<TweakProbeEntry>,
    tcp: &TcpGlobalFields,
) -> TweakLiveState {
    let fields = [
        (
            "autotuninglevel",
            tcp.autotuninglevel.as_deref(),
            "normal",
            matches!(key, "network" | "tcp_latency"),
        ),
        ("rss", tcp.rss.as_deref(), "enabled", true),
        (
            "congestionprovider",
            tcp.congestionprovider.as_deref(),
            "cubic",
            key == "network",
        ),
    ];
    let mut missing = Vec::new();
    for (target, current, expected, required) in fields {
        if !required {
            continue;
        }
        if current.is_none() {
            missing.push(target);
        }
        entries.push(TweakProbeEntry {
            scope: "TCP".to_string(),
            target: target.to_string(),
            current: current.map(str::to_owned),
            expected: expected.to_string(),
            matched: current.is_some_and(|value| {
                value.eq_ignore_ascii_case(expected)
                    || (target == "congestionprovider" && value.eq_ignore_ascii_case("default"))
            }),
        });
    }
    if missing.is_empty() {
        return build_state_from_entries(key, entries, true, None);
    }
    let detail = format!(
        "Failed to verify required Windows TCP settings (missing or unparseable fields: {})",
        missing.join(", ")
    );
    let mut state = build_state_from_entries(key, entries, true, Some(detail));
    state.status = TweakLiveStatus::Error;
    state
}

pub(crate) struct ProbeCache {
    tcp: Option<TcpGlobalFields>,
    power_scheme: Option<std::result::Result<String, String>>,
    adapter_dns: Option<std::result::Result<AdapterDnsList, String>>,
    bcd_dynamic_tick: Option<std::result::Result<Option<String>, TweakError>>,
    reg_cache: Arc<Mutex<RegistryReadCache>>,
    dry_journal: Journal,
}

impl ProbeCache {
    pub(crate) fn new() -> Self {
        let reg_cache = Arc::new(Mutex::new(RegistryReadCache::new()));
        let dry_journal = Journal::new_dry_run_with_cache(Arc::clone(&reg_cache));
        Self {
            tcp: None,
            power_scheme: None,
            adapter_dns: None,
            bcd_dynamic_tick: None,
            reg_cache,
            dry_journal,
        }
    }

    fn reg_get_raw_with_key_status(
        &self,
        path: &str,
        name: &str,
    ) -> crate::error::Result<(bool, Option<(String, serde_json::Value)>)> {
        self.reg_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_raw_with_key_status(path, name)
    }

    fn reg_get_raw(
        &self,
        path: &str,
        name: &str,
    ) -> crate::error::Result<Option<(String, serde_json::Value)>> {
        self.reg_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_raw(path, name)
    }

    fn from_prewarmed(
        tcp: Option<TcpGlobalFields>,
        power_scheme: std::result::Result<String, String>,
        adapter_dns: std::result::Result<AdapterDnsList, String>,
        bcd_dynamic_tick: std::result::Result<Option<String>, TweakError>,
    ) -> Self {
        Self {
            tcp,
            power_scheme: Some(power_scheme),
            adapter_dns: Some(adapter_dns),
            bcd_dynamic_tick: Some(bcd_dynamic_tick),
            ..Self::new()
        }
    }

    pub(crate) fn invalidate_tcp(&mut self) {
        self.tcp = None;
    }

    pub(crate) fn invalidate_power_scheme(&mut self) {
        self.power_scheme = None;
    }

    pub(crate) fn invalidate_adapter_dns(&mut self) {
        self.adapter_dns = None;
    }

    pub(crate) fn invalidate_bcd(&mut self) {
        self.bcd_dynamic_tick = None;
    }

    /// Clears registry readback and invalidates the external slots affected by `key`.
    /// TCP verification reads fresh state even if this process made no TCP write.
    pub(crate) fn invalidate_for_tweak(&mut self, key: &str) {
        // Keep the Arc shared with the dry-run journal, but discard pre-write reads.
        *self.reg_cache.lock().unwrap_or_else(|p| p.into_inner()) = RegistryReadCache::new();
        match key {
            "network" | "tcp_latency" | "gaming_nic" => self.invalidate_tcp(),
            "timerres" => self.invalidate_bcd(),
            "cpu_unpark" | "cpu_pcores" => self.invalidate_power_scheme(),
            k if k.starts_with("dns_") => self.invalidate_adapter_dns(),
            _ => {}
        }
    }

    fn tcp(&mut self) -> &TcpGlobalFields {
        self.tcp.get_or_insert_with(query_tcp_global_fields)
    }

    fn power_scheme(&mut self) -> std::result::Result<&str, &str> {
        self.power_scheme
            .get_or_insert_with(|| get_active_power_scheme().map_err(|e| e.to_string()))
            .as_deref()
            .map_err(String::as_str)
    }

    fn adapter_dns(&mut self) -> std::result::Result<&AdapterDnsList, &str> {
        self.adapter_dns
            .get_or_insert_with(|| query_active_adapter_dns().map_err(|e| e.to_string()))
            .as_ref()
            .map_err(String::as_str)
    }

    fn bcd_dynamic_tick(&mut self) -> &std::result::Result<Option<String>, TweakError> {
        self.bcd_dynamic_tick
            .get_or_insert_with(|| crate::bcd::query_bcd_value("disabledynamictick"))
    }
}

fn probe_services(
    key: &str,
    services: &[&str],
    target_start: u32,
    accept_disabled: bool,
    cache: &ProbeCache,
) -> TweakLiveState {
    let mut entries = Vec::new();
    for &svc in services {
        let reg_path = format!("HKLM:\\SYSTEM\\CurrentControlSet\\Services\\{svc}");
        match cache.reg_get_raw_with_key_status(&reg_path, "Start") {
            Ok((false, _)) => {
                // Service not installed on this Windows SKU — skip just like apply_service_startup_batch
                continue;
            }
            Ok((true, val_opt)) => {
                let current_num = val_opt
                    .as_ref()
                    .and_then(|(_, v)| v.as_u64())
                    .map(|n| n as u32);
                let matched = match current_num {
                    Some(v) if accept_disabled => v == target_start || v == 4,
                    Some(v) => v == target_start,
                    None => false,
                };
                entries.push(TweakProbeEntry {
                    scope: "Service".to_string(),
                    target: svc.to_string(),
                    current: current_num.map(service_start_label),
                    expected: if accept_disabled {
                        "Manual/Disabled".to_string()
                    } else {
                        service_start_label(target_start)
                    },
                    matched,
                });
            }
            Err(e) => {
                return TweakLiveState {
                    key: key.to_string(),
                    status: TweakLiveStatus::Error,
                    scope: TweakScope::System,
                    total_checks: 0,
                    matched_checks: 0,
                    mismatched_checks: 0,
                    block_cause: None,
                    detail: Some(e.to_string()),
                    entries,
                };
            }
        }
    }
    build_state_from_entries(key, entries, true, None)
}

fn service_start_label(start: u32) -> String {
    match start {
        2 => "Auto (2)".to_string(),
        3 => "Manual (3)".to_string(),
        4 => "Disabled (4)".to_string(),
        other => format!("Start({other})"),
    }
}

fn build_power_probe_entry(
    label: &str,
    ac: Option<u32>,
    dc: Option<u32>,
    expected: u32,
) -> TweakProbeEntry {
    let matched = ac == Some(expected) && dc == Some(expected);
    let fmt_opt = |v: Option<u32>| v.map_or_else(|| "<none>".to_string(), |n| n.to_string());
    let current = match (ac, dc) {
        (None, None) => None,
        _ => Some(format!("AC={}, DC={}", fmt_opt(ac), fmt_opt(dc))),
    };
    TweakProbeEntry {
        scope: "Power".to_string(),
        target: label.to_string(),
        current,
        expected: format!("AC={expected}, DC={expected}"),
        matched,
    }
}

fn probe_power_tweak(
    key: &str,
    checks: &[(&str, &str, u32)],
    cache: &mut ProbeCache,
) -> TweakLiveState {
    let scheme = match cache.power_scheme() {
        Ok(s) => s.to_string(),
        Err(err) => {
            return TweakLiveState {
                key: key.to_string(),
                status: TweakLiveStatus::Error,
                scope: TweakScope::System,
                total_checks: checks.len(),
                matched_checks: 0,
                mismatched_checks: checks.len(),
                block_cause: None,
                detail: Some(err.to_string()),
                entries: Vec::new(),
            };
        }
    };

    let mut entries = Vec::with_capacity(checks.len());
    for &(label, setting_guid, expected) in checks {
        match get_power_setting_value(&scheme, SUB_PROCESSOR, setting_guid) {
            Ok((ac, dc)) => {
                entries.push(build_power_probe_entry(label, ac, dc, expected));
            }
            Err(e) => {
                return TweakLiveState {
                    key: key.to_string(),
                    status: TweakLiveStatus::Error,
                    scope: TweakScope::System,
                    total_checks: checks.len(),
                    matched_checks: 0,
                    mismatched_checks: checks.len(),
                    block_cause: None,
                    detail: Some(e.to_string()),
                    entries,
                };
            }
        }
    }

    build_state_from_entries(key, entries, true, None)
}

fn probe_bcd_timerres(cache: &mut ProbeCache) -> TweakLiveState {
    match cache.bcd_dynamic_tick() {
        Ok(val_opt) => {
            let matched = val_opt
                .as_deref()
                .and_then(crate::bcd::normalize_bcd_boolean)
                == Some("yes");
            let entries = vec![TweakProbeEntry {
                scope: "BCD".to_string(),
                target: "disabledynamictick".to_string(),
                current: val_opt.clone(),
                expected: "Yes".to_string(),
                matched,
            }];
            build_state_from_entries("timerres", entries, true, None)
        }
        Err(TweakError::WriteBlocked { cause, detail, .. }) => TweakLiveState {
            key: "timerres".to_string(),
            status: TweakLiveStatus::Blocked,
            scope: TweakScope::System,
            total_checks: 1,
            matched_checks: 0,
            mismatched_checks: 1,
            block_cause: Some(*cause),
            detail: Some(detail.clone()),
            entries: vec![TweakProbeEntry {
                scope: "BCD".to_string(),
                target: "disabledynamictick".to_string(),
                current: None,
                expected: "Yes".to_string(),
                matched: false,
            }],
        },
        Err(e) => TweakLiveState {
            key: "timerres".to_string(),
            status: TweakLiveStatus::Error,
            scope: TweakScope::System,
            total_checks: 1,
            matched_checks: 0,
            mismatched_checks: 1,
            block_cause: None,
            detail: Some(e.to_string()),
            entries: Vec::new(),
        },
    }
}

fn dns_servers_match_provider(
    servers: &[String],
    primary_ipv4: &str,
    secondary_ipv4: &str,
) -> bool {
    let primary_matches = servers.first().map(String::as_str) == Some(primary_ipv4);
    if secondary_ipv4.is_empty() {
        primary_matches
    } else {
        primary_matches && servers.get(1).map(String::as_str) == Some(secondary_ipv4)
    }
}

fn build_dns_probe_entry(
    alias: String,
    servers: &[String],
    primary_ipv4: &str,
    secondary_ipv4: &str,
) -> TweakProbeEntry {
    let expected = if secondary_ipv4.is_empty() {
        primary_ipv4.to_string()
    } else {
        format!("{primary_ipv4}, {secondary_ipv4}")
    };
    let matched = dns_servers_match_provider(servers, primary_ipv4, secondary_ipv4);
    let current = if servers.is_empty() {
        Some("DHCP (Automatic)".to_string())
    } else {
        Some(servers.join(", "))
    };
    TweakProbeEntry {
        scope: "DNS".to_string(),
        target: alias,
        current,
        expected,
        matched,
    }
}

fn probe_dns_provider(provider_id: &str, cache: &mut ProbeCache) -> TweakLiveState {
    let Some(provider) = DNS_PROVIDERS.iter().find(|p| p.id == provider_id) else {
        return TweakLiveState {
            key: provider_id.to_string(),
            status: TweakLiveStatus::Error,
            scope: TweakScope::System,
            total_checks: 0,
            matched_checks: 0,
            mismatched_checks: 0,
            block_cause: None,
            detail: Some(format!("Unknown DNS provider: {provider_id}")),
            entries: Vec::new(),
        };
    };

    let adapters = match cache.adapter_dns() {
        Ok(list) => list.to_vec(),
        Err(err) => {
            return TweakLiveState {
                key: provider_id.to_string(),
                status: TweakLiveStatus::Error,
                scope: TweakScope::System,
                total_checks: 1,
                matched_checks: 0,
                mismatched_checks: 1,
                block_cause: None,
                detail: Some(err.to_string()),
                entries: Vec::new(),
            };
        }
    };

    if adapters.is_empty() {
        return TweakLiveState {
            key: provider_id.to_string(),
            status: TweakLiveStatus::Inactive,
            scope: TweakScope::System,
            total_checks: 1,
            matched_checks: 0,
            mismatched_checks: 1,
            block_cause: None,
            detail: Some("No active physical network adapters detected".to_string()),
            entries: Vec::new(),
        };
    }

    let mut entries = Vec::with_capacity(adapters.len());
    let mut errors = Vec::new();
    for (alias, servers) in adapters {
        match servers {
            Ok(servers) => entries.push(build_dns_probe_entry(
                alias,
                &servers,
                provider.primary_ipv4,
                provider.secondary_ipv4,
            )),
            Err(error) => {
                errors.push(format!("{alias}: {error}"));
                let mut entry = build_dns_probe_entry(
                    alias,
                    &[],
                    provider.primary_ipv4,
                    provider.secondary_ipv4,
                );
                entry.current = None;
                entries.push(entry);
            }
        }
    }

    let mut state = build_state_from_entries(provider_id, entries, true, None);
    if !errors.is_empty() {
        state.status = TweakLiveStatus::Error;
        state.detail = Some(format!("Failed to read adapter DNS: {}", errors.join("; ")));
    }
    state
}

fn probe_registry_via_dry_run(
    def: &TweakDefinition,
    cache: &ProbeCache,
) -> std::result::Result<Vec<TweakProbeEntry>, TweakError> {
    cache.dry_journal.clear_recorded_diffs();
    cache.dry_journal.set_current_key(Some(def.key.to_string()));
    let apply_res = (def.apply)(&cache.dry_journal);
    cache.dry_journal.set_current_key(None);
    apply_res?;
    let diffs = cache.dry_journal.get_recorded_diffs();
    Ok(entries_from_registry_diffs(&diffs))
}

fn probe_single_tweak(def: &TweakDefinition, cache: &mut ProbeCache) -> TweakLiveState {
    if is_action_only_tweak(def.key) {
        return TweakLiveState {
            key: def.key.to_string(),
            status: TweakLiveStatus::ActionOnly,
            scope: TweakScope::System,
            total_checks: 0,
            matched_checks: 0,
            mismatched_checks: 0,
            block_cause: None,
            detail: Some(action_only_detail(def.key).to_string()),
            entries: Vec::new(),
        };
    }

    match def.key {
        "services" => probe_services(def.key, SERVICES_STANDARD, 3, true, cache),
        "aggressive" => probe_services(def.key, SERVICES_AGGRESSIVE, 4, false, cache),
        "cpu_unpark" => probe_power_tweak(
            def.key,
            &[
                ("CPMINCORES", CPMINCORES, 100),
                ("CPMAXCORES", CPMAXCORES, 100),
            ],
            cache,
        ),
        "cpu_pcores" => probe_power_tweak(
            def.key,
            &[
                ("SCHEDPOLICY", SCHEDPOLICY, 2),
                ("HETEROPOLICY", HETEROPOLICY, 0),
            ],
            cache,
        ),
        "timerres" => probe_bcd_timerres(cache),
        k if k.starts_with("dns_") => probe_dns_provider(k, cache),
        "network" | "tcp_latency" | "gaming_nic" => {
            let entries = match probe_registry_via_dry_run(def, cache) {
                Ok(e) => e,
                Err(err) => {
                    return TweakLiveState {
                        key: def.key.to_string(),
                        status: TweakLiveStatus::Error,
                        scope: TweakScope::System,
                        total_checks: 0,
                        matched_checks: 0,
                        mismatched_checks: 0,
                        block_cause: None,
                        detail: Some(err.to_string()),
                        entries: Vec::new(),
                    };
                }
            };
            build_tcp_probe_state(def.key, entries, cache.tcp())
        }
        "storage_latency" => {
            let mut entries = match probe_registry_via_dry_run(def, cache) {
                Ok(e) => e,
                Err(err) => {
                    return TweakLiveState {
                        key: def.key.to_string(),
                        status: TweakLiveStatus::Error,
                        scope: TweakScope::System,
                        total_checks: 0,
                        matched_checks: 0,
                        mismatched_checks: 0,
                        block_cause: None,
                        detail: Some(err.to_string()),
                        entries: Vec::new(),
                    };
                }
            };
            // fsutil behavior set DisableDeleteNotify 0 writes DisableDeleteNotification = 0
            let trim_path = "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem";
            let trim_val = cache
                .reg_get_raw(trim_path, "DisableDeleteNotification")
                .ok()
                .flatten();
            let current_trim = trim_val.as_ref().map(|(_, v)| format_json_value(v));
            let trim_matched = trim_val
                .as_ref()
                .map(|(k, v)| {
                    crate::registry::reg_values_equivalent(k, "DWord", v, &serde_json::json!(0))
                })
                .unwrap_or(true); // Absent defaults to TRIM enabled (0) on Windows 10/11
            entries.push(TweakProbeEntry {
                scope: "System".to_string(),
                target: "TRIM (DisableDeleteNotification)".to_string(),
                current: current_trim.or_else(|| Some("0 (Default)".to_string())),
                expected: "0".to_string(),
                matched: trim_matched,
            });
            build_state_from_entries(def.key, entries, true, None)
        }
        _ => match probe_registry_via_dry_run(def, cache) {
            Ok(entries) => build_state_from_entries(def.key, entries, false, None),
            Err(err) => TweakLiveState {
                key: def.key.to_string(),
                status: TweakLiveStatus::Error,
                scope: TweakScope::System,
                total_checks: 0,
                matched_checks: 0,
                mismatched_checks: 0,
                block_cause: None,
                detail: Some(err.to_string()),
                entries: Vec::new(),
            },
        },
    }
}

fn tally_report(states: IndexMap<String, TweakLiveState>) -> LiveStateReport {
    let mut report = LiveStateReport {
        states,
        ..Default::default()
    };
    for st in report.states.values() {
        match st.status {
            TweakLiveStatus::Active => report.active_count += 1,
            TweakLiveStatus::Partial => report.partial_count += 1,
            TweakLiveStatus::Inactive => report.inactive_count += 1,
            TweakLiveStatus::ActionOnly => report.action_only_count += 1,
            TweakLiveStatus::Blocked => report.blocked_count += 1,
            TweakLiveStatus::Error => report.error_count += 1,
        }
    }
    report
}

/// Evaluates the read-only live state of every tweak in the catalog (all 71 tweaks).
pub fn probe_all_tweaks() -> LiveStateReport {
    probe_all_tweaks_with_bcd(&crate::bcd::SharedBcdSnapshot::new())
}

/// Evaluates the read-only live state of every tweak in the catalog (all 71 tweaks),
/// pre-warming TCP globals, active power scheme, active adapter DNS, and the shared BCD
/// current entry in parallel while concurrently running registry and service probes.
pub fn probe_all_tweaks_with_bcd(bcd_snapshot: &crate::bcd::SharedBcdSnapshot) -> LiveStateReport {
    let catalog = catalog_slice();
    let mut probed: Vec<Option<TweakLiveState>> = vec![None; catalog.len()];

    let mut cache = std::thread::scope(|s| {
        let tcp_handle = s.spawn(query_tcp_global_fields);
        let power_handle = s.spawn(|| get_active_power_scheme().map_err(|e| e.to_string()));
        let dns_handle = s.spawn(|| query_active_adapter_dns().map_err(|e| e.to_string()));
        let bcd_handle = s.spawn(|| bcd_snapshot.query_value("disabledynamictick"));

        // Run all registry, service, and action-only probes concurrently with the 4 external queries.
        let mut unused_cache = ProbeCache::new();
        for (idx, def) in catalog.iter().enumerate() {
            if !tweak_needs_probe_cache(def.key) {
                probed[idx] = Some(probe_single_tweak(def, &mut unused_cache));
            }
        }

        // A failed prewarm leaves the slot empty, so the first reader can
        // retry instead of treating invented settings as observed values.
        let tcp = tcp_handle.join().ok();
        let power_scheme = power_handle
            .join()
            .unwrap_or_else(|_| Err("Active power scheme probe worker panicked".to_string()));
        let adapter_dns = dns_handle
            .join()
            .unwrap_or_else(|_| Err("Adapter DNS probe worker panicked".to_string()));
        let bcd_dynamic_tick = bcd_handle
            .join()
            .unwrap_or_else(|_| Err(TweakError::Bcd("BCD probe worker panicked".to_string())));

        ProbeCache::from_prewarmed(tcp, power_scheme, adapter_dns, bcd_dynamic_tick)
    });

    for (idx, def) in catalog.iter().enumerate() {
        if probed[idx].is_none() {
            probed[idx] = Some(probe_single_tweak(def, &mut cache));
        }
    }

    let mut states = IndexMap::with_capacity(catalog.len());
    for (def, state_opt) in catalog.iter().zip(probed) {
        if let Some(state) = state_opt {
            states.insert(def.key.to_string(), state);
        }
    }
    tally_report(states)
}

/// Evaluates the read-only live state of a specific subset of tweak keys.
pub fn probe_tweaks(keys: &[String]) -> LiveStateReport {
    let mut cache = ProbeCache::new();
    let mut states = IndexMap::with_capacity(keys.len());
    for key in keys {
        let state = match find_tweak(key) {
            Some(def) => probe_single_tweak(def, &mut cache),
            None => TweakLiveState {
                key: key.clone(),
                status: TweakLiveStatus::Error,
                scope: TweakScope::System,
                total_checks: 0,
                matched_checks: 0,
                mismatched_checks: 0,
                block_cause: None,
                detail: Some(format!("Unknown tweak: {key}")),
                entries: Vec::new(),
            },
        };
        states.insert(key.clone(), state);
    }
    tally_report(states)
}

/// Evaluates the read-only live state of a single tweak by catalog key, reusing `cache`.
pub(crate) fn probe_tweak_with_cache(key: &str, cache: &mut ProbeCache) -> TweakLiveState {
    match find_tweak(key) {
        Some(def) => probe_single_tweak(def, cache),
        None => TweakLiveState {
            key: key.to_string(),
            status: TweakLiveStatus::Error,
            scope: TweakScope::System,
            total_checks: 0,
            matched_checks: 0,
            mismatched_checks: 0,
            block_cause: None,
            detail: Some(format!("Unknown tweak: {key}")),
            entries: Vec::new(),
        },
    }
}

/// Evaluates the read-only live state of a single tweak by catalog key.
pub fn probe_tweak(key: &str) -> TweakLiveState {
    let mut cache = ProbeCache::new();
    probe_tweak_with_cache(key, &mut cache)
}

/// Classifies the first mismatched entry of a post-write probe into a `WriteBlockCause`.
pub(crate) fn classify_probe_mismatch(state: &TweakLiveState) -> (WriteBlockCause, String) {
    if let Some(entry) = state.entries.iter().find(|e| !e.matched) {
        let cause =
            crate::registry::classify_write_block(&entry.target, None, true, crate::is_elevated());
        let detail = format!(
            "{} reverted by {} (expected {}, read back {})",
            entry.target,
            cause.description_en(),
            entry.expected,
            entry.current.as_deref().unwrap_or("<missing>")
        );
        (cause, detail)
    } else {
        (
            WriteBlockCause::RevertedByOs,
            state
                .detail
                .clone()
                .unwrap_or_else(|| "Post-write read-back mismatch".to_string()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_summarize_status_all_variants() {
        assert_eq!(summarize_status(0, 0), TweakLiveStatus::ActionOnly);
        assert_eq!(summarize_status(3, 3), TweakLiveStatus::Active);
        assert_eq!(summarize_status(0, 4), TweakLiveStatus::Inactive);
        assert_eq!(summarize_status(2, 5), TweakLiveStatus::Partial);
    }

    #[test]
    fn test_derive_scope_from_entries() {
        let mk = |scope: &str| TweakProbeEntry {
            scope: scope.to_string(),
            target: "t".to_string(),
            current: None,
            expected: "1".to_string(),
            matched: false,
        };
        assert_eq!(
            derive_scope_from_entries(&[mk("HKCU")], false),
            TweakScope::Hkcu
        );
        assert_eq!(
            derive_scope_from_entries(&[mk("HKLM")], false),
            TweakScope::Hklm
        );
        assert_eq!(
            derive_scope_from_entries(&[mk("HKLM"), mk("HKCU")], false),
            TweakScope::HklmAndHkcu
        );
        assert_eq!(
            derive_scope_from_entries(&[mk("HKLM")], true),
            TweakScope::System
        );
        assert_eq!(
            derive_scope_from_entries(&[mk("Service")], false),
            TweakScope::System
        );
    }

    #[test]
    fn test_classify_write_block_gpo_defender_and_privileges() {
        assert_eq!(
            crate::registry::classify_write_block(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection",
                None,
                true,
                true
            ),
            WriteBlockCause::GroupPolicy
        );
        assert_eq!(
            crate::registry::classify_write_block(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Real-Time Protection",
                Some(5),
                false,
                true
            ),
            WriteBlockCause::DefenderTamperProtection
        );
        assert_eq!(
            crate::registry::classify_write_block(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\PriorityControl",
                Some(5),
                false,
                false
            ),
            WriteBlockCause::InsufficientPrivileges
        );
        assert_eq!(
            crate::registry::classify_write_block(
                "HKCU:\\Control Panel\\Desktop",
                None,
                true,
                false
            ),
            WriteBlockCause::RevertedByOs
        );
    }

    #[test]
    fn test_live_tcp_probe_requires_only_fields_used_by_the_tweak() {
        let mut tcp = TcpGlobalFields {
            rss: Some("enabled".to_string()),
            ..Default::default()
        };
        assert_eq!(
            build_tcp_probe_state("gaming_nic", vec![], &tcp).status,
            TweakLiveStatus::Active
        );
        assert_eq!(
            build_tcp_probe_state("tcp_latency", vec![], &tcp).status,
            TweakLiveStatus::Error
        );
        tcp.autotuninglevel = Some("normal".to_string());
        assert_eq!(
            build_tcp_probe_state("tcp_latency", vec![], &tcp).status,
            TweakLiveStatus::Active
        );
        assert_eq!(
            build_tcp_probe_state("network", vec![], &tcp).status,
            TweakLiveStatus::Error
        );
        tcp.congestionprovider = Some("default".to_string());
        assert_eq!(
            build_tcp_probe_state("network", vec![], &tcp).status,
            TweakLiveStatus::Active
        );
        tcp.rss = None;
        let state = build_tcp_probe_state("network", vec![], &tcp);
        assert_eq!(state.status, TweakLiveStatus::Error);
        assert_eq!(state.entries.iter().filter(|e| e.matched).count(), 2);
        assert!(state.detail.unwrap().contains("rss"));
    }

    #[test]
    fn test_power_probe_requires_both_ac_and_dc() {
        let both_match = build_power_probe_entry("CPMINCORES", Some(100), Some(100), 100);
        assert!(both_match.matched);
        assert_eq!(both_match.current.as_deref(), Some("AC=100, DC=100"));
        assert_eq!(both_match.expected, "AC=100, DC=100");

        let ac_matches_dc_differs = build_power_probe_entry("CPMINCORES", Some(100), Some(50), 100);
        assert!(!ac_matches_dc_differs.matched);
        assert_eq!(
            ac_matches_dc_differs.current.as_deref(),
            Some("AC=100, DC=50")
        );

        let ac_matches_dc_missing = build_power_probe_entry("CPMINCORES", Some(100), None, 100);
        assert!(!ac_matches_dc_missing.matched);
        assert_eq!(
            ac_matches_dc_missing.current.as_deref(),
            Some("AC=100, DC=<none>")
        );

        let dc_matches_ac_differs = build_power_probe_entry("CPMAXCORES", Some(50), Some(100), 100);
        assert!(!dc_matches_ac_differs.matched);
        assert_eq!(
            dc_matches_ac_differs.current.as_deref(),
            Some("AC=50, DC=100")
        );

        let dc_matches_ac_missing = build_power_probe_entry("CPMAXCORES", None, Some(100), 100);
        assert!(!dc_matches_ac_missing.matched);
        assert_eq!(
            dc_matches_ac_missing.current.as_deref(),
            Some("AC=<none>, DC=100")
        );

        let both_missing = build_power_probe_entry("CPMAXCORES", None, None, 100);
        assert!(!both_missing.matched);
        assert_eq!(both_missing.current, None);

        let partial_state = build_state_from_entries(
            "cpu_unpark",
            vec![both_match, ac_matches_dc_differs],
            true,
            None,
        );
        assert_eq!(partial_state.status, TweakLiveStatus::Partial);
        assert_eq!(partial_state.matched_checks, 1);
        assert_eq!(partial_state.total_checks, 2);
    }

    #[test]
    fn test_dns_probe_requires_secondary_server_when_specified() {
        let both_match = build_dns_probe_entry(
            "Ethernet".to_string(),
            &["1.1.1.1".to_string(), "1.0.0.1".to_string()],
            "1.1.1.1",
            "1.0.0.1",
        );
        assert!(both_match.matched);
        assert_eq!(both_match.current.as_deref(), Some("1.1.1.1, 1.0.0.1"));
        assert_eq!(both_match.expected, "1.1.1.1, 1.0.0.1");

        let missing_secondary = build_dns_probe_entry(
            "Wi-Fi".to_string(),
            &["1.1.1.1".to_string()],
            "1.1.1.1",
            "1.0.0.1",
        );
        assert!(!missing_secondary.matched);
        assert_eq!(missing_secondary.current.as_deref(), Some("1.1.1.1"));

        let wrong_secondary = build_dns_probe_entry(
            "Wi-Fi".to_string(),
            &["1.1.1.1".to_string(), "8.8.8.8".to_string()],
            "1.1.1.1",
            "1.0.0.1",
        );
        assert!(!wrong_secondary.matched);

        let wrong_primary = build_dns_probe_entry(
            "Wi-Fi".to_string(),
            &["8.8.8.8".to_string(), "1.0.0.1".to_string()],
            "1.1.1.1",
            "1.0.0.1",
        );
        assert!(!wrong_primary.matched);

        let dhcp = build_dns_probe_entry("Wi-Fi".to_string(), &[], "1.1.1.1", "1.0.0.1");
        assert!(!dhcp.matched);
        assert_eq!(dhcp.current.as_deref(), Some("DHCP (Automatic)"));

        let partial_state =
            build_state_from_entries("dns_cf", vec![both_match, missing_secondary], true, None);
        assert_eq!(partial_state.status, TweakLiveStatus::Partial);
        assert_eq!(partial_state.matched_checks, 1);
        assert_eq!(partial_state.total_checks, 2);
    }

    #[test]
    fn test_dns_probe_errors_do_not_hide_valid_adapters_or_become_dhcp() {
        let mut cache = ProbeCache::from_prewarmed(
            None,
            Ok("active scheme".to_string()),
            Ok(vec![
                (
                    "Ethernet".to_string(),
                    Ok(vec!["1.1.1.1".to_string(), "1.0.0.1".to_string()]),
                ),
                ("Wi-Fi".to_string(), Err("Invalid static DNS".to_string())),
                ("Other".to_string(), Ok(Vec::new())),
            ]),
            Ok(None),
        );
        let state = probe_dns_provider("dns_cf", &mut cache);
        assert_eq!(state.status, TweakLiveStatus::Error);
        assert_eq!(state.matched_checks, 1);
        assert_eq!(state.total_checks, 3);
        assert_eq!(state.entries.len(), 3);
        assert!(state.entries[0].matched);
        assert_eq!(state.entries[1].current, None);
        assert!(!state.entries[1].matched);
        assert_eq!(
            state.entries[2].current.as_deref(),
            Some("DHCP (Automatic)")
        );
        assert!(state.detail.unwrap().contains("Wi-Fi: Invalid static DNS"));
    }

    #[test]
    fn test_probe_all_tweaks_covers_entire_catalog() {
        let catalog = catalog_slice();
        assert_eq!(catalog.len(), 71, "Catalog must contain all 71 tweaks");
        let report = probe_all_tweaks();
        assert_eq!(report.states.len(), catalog.len());

        let total_tallied = report.active_count
            + report.partial_count
            + report.inactive_count
            + report.action_only_count
            + report.blocked_count
            + report.error_count;
        assert_eq!(total_tallied, catalog.len());

        for def in catalog {
            let st = report
                .states
                .get(def.key)
                .unwrap_or_else(|| panic!("Missing live state for tweak '{}'", def.key));
            assert_eq!(st.key, def.key);
            if is_action_only_tweak(def.key) {
                assert_eq!(st.status, TweakLiveStatus::ActionOnly);
            } else {
                assert_ne!(
                    st.status,
                    TweakLiveStatus::ActionOnly,
                    "Probed tweak '{}' must report a live state, not ActionOnly",
                    def.key
                );
            }
        }
    }

    #[test]
    fn test_missing_tcp_prewarm_does_not_insert_default_settings() {
        let cache = ProbeCache::from_prewarmed(
            None,
            Ok("active scheme".to_string()),
            Ok(Vec::new()),
            Ok(None),
        );
        assert!(cache.tcp.is_none());
        assert!(cache.power_scheme.is_some());
    }

    #[test]
    fn test_probe_cache_targeted_invalidation_preserves_unrelated_slots() {
        let make_prewarmed = || {
            ProbeCache::from_prewarmed(
                Some(TcpGlobalFields {
                    autotuninglevel: Some("normal".to_string()),
                    ecncapability: Some("disabled".to_string()),
                    rss: Some("enabled".to_string()),
                    congestionprovider: Some("cubic".to_string()),
                }),
                Ok("381b4222-f694-41f0-9685-ff5bb260df2e".to_string()),
                Ok(vec![(
                    "Ethernet".to_string(),
                    Ok(vec!["1.1.1.1".to_string()]),
                )]),
                Ok(Some("Yes".to_string())),
            )
        };

        for key in ["network", "tcp_latency", "gaming_nic"] {
            let mut cache = make_prewarmed();
            cache.invalidate_for_tweak(key);
            assert!(cache.tcp.is_none());
            assert!(cache.power_scheme.is_some());
            assert!(cache.adapter_dns.is_some());
            assert!(cache.bcd_dynamic_tick.is_some());
        }

        // BCD tweak invalidates only BCD
        let mut cache = make_prewarmed();
        cache.invalidate_for_tweak("timerres");
        assert!(cache.tcp.is_some());
        assert!(cache.power_scheme.is_some());
        assert!(cache.adapter_dns.is_some());
        assert!(cache.bcd_dynamic_tick.is_none());

        // Power tweak invalidates only power_scheme
        let mut cache = make_prewarmed();
        cache.invalidate_for_tweak("cpu_unpark");
        assert!(cache.tcp.is_some());
        assert!(cache.power_scheme.is_none());
        assert!(cache.adapter_dns.is_some());
        assert!(cache.bcd_dynamic_tick.is_some());

        // DNS tweak invalidates only adapter_dns
        let mut cache = make_prewarmed();
        cache.invalidate_for_tweak("dns_cf");
        assert!(cache.tcp.is_some());
        assert!(cache.power_scheme.is_some());
        assert!(cache.adapter_dns.is_none());
        assert!(cache.bcd_dynamic_tick.is_some());

        // Pure registry tweak invalidates no external cache slots
        let mut cache = make_prewarmed();
        cache.invalidate_for_tweak("telemetry");
        assert!(cache.tcp.is_some());
        assert!(cache.power_scheme.is_some());
        assert!(cache.adapter_dns.is_some());
        assert!(cache.bcd_dynamic_tick.is_some());
    }

    #[test]
    fn test_is_pure_registry_tweak_classification() {
        for pure in ["safe", "telemetry", "performance", "gamemode", "harden_smb"] {
            assert!(
                is_pure_registry_tweak(pure),
                "expected '{pure}' to be a pure registry tweak"
            );
        }
        for non_pure in [
            "services",
            "aggressive",
            "cpu_unpark",
            "cpu_pcores",
            "timerres",
            "dns_cf",
            "network",
            "tcp_latency",
            "gaming_nic",
            "storage_latency",
            "cleanup",
            "debloat",
        ] {
            assert!(
                !is_pure_registry_tweak(non_pure),
                "expected '{non_pure}' NOT to be classified as pure registry"
            );
        }
    }

    #[test]
    fn test_timerres_probe_uses_prewarmed_typed_value() {
        let mut cache = ProbeCache::new();
        cache.bcd_dynamic_tick = Some(Ok(Some("yes".to_string())));
        assert_eq!(
            probe_bcd_timerres(&mut cache).status,
            TweakLiveStatus::Active
        );
    }

    #[test]
    fn test_classify_rollback_key_distinguishes_always_and_conditional_non_journalable() {
        let always_keys = [
            "cleanup",
            "extcleanup",
            "rebuildicons",
            "shadercache",
            "winsxs",
            "ramopt",
            "autoBooster",
            "autoRamClean",
            "msimode",
            "large_system_cache",
        ];
        for key in always_keys {
            assert!(is_always_non_journalable_tweak(key), "{key}");
            assert!(!is_conditional_irreversible_tweak(key), "{key}");
            assert!(is_action_only_tweak(key), "{key}");
            assert_eq!(
                classify_rollback_key(key),
                RollbackKeyKind::AlwaysNonJournalable,
                "{key}"
            );
        }

        for key in ["debloat", "provisioned_app"] {
            assert!(!is_always_non_journalable_tweak(key), "{key}");
            assert!(is_conditional_irreversible_tweak(key), "{key}");
            assert!(is_action_only_tweak(key), "{key}");
            assert_eq!(
                classify_rollback_key(key),
                RollbackKeyKind::ConditionalIrreversible,
                "{key}"
            );
        }

        for key in ["safe", "telemetry", "startup", "dns_cf", "unknown_key"] {
            assert!(!is_always_non_journalable_tweak(key), "{key}");
            assert!(!is_conditional_irreversible_tweak(key), "{key}");
            assert!(!is_action_only_tweak(key), "{key}");
            assert_eq!(
                classify_rollback_key(key),
                RollbackKeyKind::Journaled,
                "{key}"
            );
        }

        // Every catalog tweak marked `reversible: false` must be classified as non-journalable
        // (either AlwaysNonJournalable or ConditionalIrreversible).
        for def in catalog_slice() {
            if !def.reversible {
                assert_ne!(
                    classify_rollback_key(def.key),
                    RollbackKeyKind::Journaled,
                    "irreversible catalog key '{}' must not be classified as Journaled",
                    def.key
                );
            }
        }
    }
}
