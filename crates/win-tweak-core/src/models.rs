use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct RegistrySnapshotEntry {
    pub path: String,
    pub name: String,
    pub key_existed: bool,
    pub exists: bool,
    pub kind: Option<String>,
    pub value: Option<serde_json::Value>,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct ServiceSnapshotEntry {
    pub name: String,
    pub start_mode: String,
    pub status: String,
    pub has_delayed_auto_start: bool,
    pub delayed_auto_start: u32,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct DnsSnapshotEntry {
    pub interface_alias: String,
    pub interface_guid: String,
    pub address_family: String,
    pub automatic: bool,
    pub server_addresses: Vec<String>,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct DohSnapshotEntry {
    pub server_address: String,
    pub doh_template: String,
    pub auto_upgrade: bool,
    pub allow_fallback_to_udp: bool,
    pub exists: bool,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct BcdSnapshotEntry {
    pub name: String,
    pub exists: bool,
    pub value: Option<String>,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct FileMoveSnapshotEntry {
    pub source: String,
    pub destination: String,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct PowerSettingEntry {
    pub scheme_guid: String,
    pub subgroup_guid: String,
    pub setting_guid: String,
    pub ac_value_index: Option<u32>,
    pub dc_value_index: Option<u32>,
    pub exists: bool,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct PowerSnapshot {
    pub scheme: String,
    #[serde(default)]
    pub created_schemes: Vec<String>,
    #[serde(default)]
    pub settings: IndexMap<String, PowerSettingEntry>,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum PowerSnapshotSerde {
    Snapshot(PowerSnapshot),
    LegacyScheme(String),
}

pub fn deserialize_power_opt<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<PowerSnapshot>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt: Option<PowerSnapshotSerde> = Option::deserialize(deserializer)?;
    match opt {
        Some(PowerSnapshotSerde::Snapshot(p)) => Ok(Some(p)),
        Some(PowerSnapshotSerde::LegacyScheme(s)) => Ok(Some(PowerSnapshot {
            scheme: s,
            created_schemes: Vec::new(),
            settings: IndexMap::new(),
            owners: Vec::new(),
        })),
        None => Ok(None),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct AppxSnapshotEntry {
    pub package_name: String,
    pub package_family_name: String,
    pub is_provisioned: bool,
    pub manifest_path: Option<String>,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct TcpGlobalSnapshotEntry {
    pub autotuninglevel: String,
    pub ecncapability: String,
    pub rss: String,
    pub congestionprovider: String,
    #[serde(default)]
    pub owners: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct RegistryDiffItem {
    pub tweak_key: String,
    pub path: String,
    pub name: String,
    pub kind: String,
    pub current_value: Option<serde_json::Value>,
    pub proposed_value: serde_json::Value,
    pub will_change: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct ProfileDiffReport {
    pub profile_path: Option<String>,
    pub total_options: usize,
    pub checksum_verified: Option<bool>,
    pub expected_checksum: Option<String>,
    pub calculated_checksum: Option<String>,
    pub items: Vec<RegistryDiffItem>,
    pub changes_count: usize,
    pub unchanged_count: usize,
    #[serde(default)]
    pub uncovered_operations: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum TweakLiveStatus {
    Active,
    Partial,
    Inactive,
    ActionOnly,
    Blocked,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum TweakScope {
    Hkcu,
    Hklm,
    HklmAndHkcu,
    System,
}

impl TweakScope {
    pub fn as_label(self) -> &'static str {
        match self {
            TweakScope::Hkcu => "HKCU",
            TweakScope::Hklm => "HKLM",
            TweakScope::HklmAndHkcu => "HKLM+HKCU",
            TweakScope::System => "System",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum WriteBlockCause {
    GroupPolicy,
    DefenderTamperProtection,
    InsufficientPrivileges,
    RevertedByOs,
}

impl WriteBlockCause {
    pub fn short_label_en(self) -> &'static str {
        match self {
            WriteBlockCause::GroupPolicy => "GPO",
            WriteBlockCause::DefenderTamperProtection => "Defender",
            WriteBlockCause::InsufficientPrivileges => "Admin",
            WriteBlockCause::RevertedByOs => "OS",
        }
    }

    pub fn short_label_ar(self) -> &'static str {
        match self {
            WriteBlockCause::GroupPolicy => "GPO",
            WriteBlockCause::DefenderTamperProtection => "Defender",
            WriteBlockCause::InsufficientPrivileges => "صلاحيات",
            WriteBlockCause::RevertedByOs => "النظام",
        }
    }

    pub fn description_en(self) -> &'static str {
        match self {
            WriteBlockCause::GroupPolicy => "Group Policy",
            WriteBlockCause::DefenderTamperProtection => "Defender Tamper Protection",
            WriteBlockCause::InsufficientPrivileges => "Insufficient Privileges",
            WriteBlockCause::RevertedByOs => "Windows OS Revert",
        }
    }

    pub fn description_ar(self) -> &'static str {
        match self {
            WriteBlockCause::GroupPolicy => "سياسة المجموعة (Group Policy)",
            WriteBlockCause::DefenderTamperProtection => "حماية العبث في Defender",
            WriteBlockCause::InsufficientPrivileges => "صلاحيات غير كافية",
            WriteBlockCause::RevertedByOs => "إعادة تعيين تلقائية من ويندوز",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub struct TweakProbeEntry {
    pub scope: String,
    pub target: String,
    pub current: Option<String>,
    pub expected: String,
    pub matched: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub struct TweakLiveState {
    pub key: String,
    pub status: TweakLiveStatus,
    pub scope: TweakScope,
    pub total_checks: usize,
    pub matched_checks: usize,
    pub mismatched_checks: usize,
    #[serde(default)]
    pub block_cause: Option<WriteBlockCause>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub entries: Vec<TweakProbeEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "PascalCase")]
pub struct LiveStateReport {
    pub states: IndexMap<String, TweakLiveState>,
    pub active_count: usize,
    pub partial_count: usize,
    pub inactive_count: usize,
    pub action_only_count: usize,
    pub blocked_count: usize,
    pub error_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct Snapshot {
    pub version: u32,
    pub created_at: String,
    pub status: String,
    pub options: Vec<String>,
    #[serde(default)]
    pub registry: IndexMap<String, RegistrySnapshotEntry>,
    #[serde(default)]
    pub services: IndexMap<String, ServiceSnapshotEntry>,
    #[serde(default)]
    pub dns: IndexMap<String, DnsSnapshotEntry>,
    #[serde(default)]
    pub doh: IndexMap<String, DohSnapshotEntry>,
    #[serde(default)]
    pub bcd: IndexMap<String, BcdSnapshotEntry>,
    #[serde(default)]
    pub file_moves: IndexMap<String, FileMoveSnapshotEntry>,
    #[serde(default)]
    pub appx: IndexMap<String, AppxSnapshotEntry>,
    #[serde(default, deserialize_with = "deserialize_power_opt")]
    pub power: Option<PowerSnapshot>,
    #[serde(default)]
    pub tcp: Option<TcpGlobalSnapshotEntry>,
    #[serde(default)]
    pub restored_keys: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            version: 3,
            created_at: chrono::Utc::now().to_rfc3339(),
            status: "InProgress".to_string(),
            options: Vec::new(),
            registry: IndexMap::new(),
            services: IndexMap::new(),
            dns: IndexMap::new(),
            doh: IndexMap::new(),
            bcd: IndexMap::new(),
            file_moves: IndexMap::new(),
            appx: IndexMap::new(),
            power: None,
            tcp: None,
            restored_keys: Vec::new(),
            notes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct SnapshotSummary {
    pub filename: String,
    pub path: std::path::PathBuf,
    pub created_at: Option<String>,
    pub version: Option<u32>,
    pub status: String,
    pub options: Vec<String>,
    pub restored_keys: Vec<String>,
    pub pending_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SnapshotSummary {
    pub fn is_corrupt(&self) -> bool {
        self.error.is_some()
    }

    pub fn supports_selective_restore(&self) -> bool {
        !self.is_corrupt() && self.version == Some(3)
    }
}

fn strip_prefix_ci_slashes<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() || !s.is_char_boundary(prefix.len()) {
        return None;
    }
    let matches = s.as_bytes()[..prefix.len()]
        .iter()
        .zip(prefix.as_bytes())
        .all(|(&a, &b)| {
            let norm = if a == b'/' {
                b'\\'
            } else {
                a.to_ascii_lowercase()
            };
            norm == b
        });
    if matches {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn canonical_registry_path(path: &str, extra_capacity: usize) -> String {
    let trimmed = strip_prefix_ci_slashes(path, "microsoft.powershell.core\\registry::")
        .or_else(|| strip_prefix_ci_slashes(path, "registry::"))
        .unwrap_or(path);

    let (canonical_hive, rest) = if let Some(s) = strip_prefix_ci_slashes(trimmed, "hkcu:\\")
        .or_else(|| strip_prefix_ci_slashes(trimmed, "hkcu\\"))
        .or_else(|| strip_prefix_ci_slashes(trimmed, "hkey_current_user\\"))
    {
        (Some("hkcu:"), s)
    } else if let Some(s) = strip_prefix_ci_slashes(trimmed, "hklm:\\")
        .or_else(|| strip_prefix_ci_slashes(trimmed, "hklm\\"))
        .or_else(|| strip_prefix_ci_slashes(trimmed, "hkey_local_machine\\"))
    {
        (Some("hklm:"), s)
    } else if trimmed.eq_ignore_ascii_case("hkcu:")
        || trimmed.eq_ignore_ascii_case("hkcu")
        || trimmed.eq_ignore_ascii_case("hkey_current_user")
    {
        (Some("hkcu:"), "")
    } else if trimmed.eq_ignore_ascii_case("hklm:")
        || trimmed.eq_ignore_ascii_case("hklm")
        || trimmed.eq_ignore_ascii_case("hkey_local_machine")
    {
        (Some("hklm:"), "")
    } else {
        (None, trimmed)
    };

    let clean_rest = if canonical_hive.is_some() {
        rest.trim_matches(['\\', '/'])
    } else {
        rest.trim_end_matches(['\\', '/'])
    };

    let capacity = canonical_hive.map_or(0, |h| h.len() + usize::from(!clean_rest.is_empty()))
        + clean_rest.len()
        + extra_capacity;
    let mut out = String::with_capacity(capacity);
    if let Some(hive) = canonical_hive {
        out.push_str(hive);
        if !clean_rest.is_empty() {
            out.push('\\');
        }
    }
    for ch in clean_rest.chars() {
        if ch == '/' {
            out.push('\\');
        } else {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

pub(crate) fn registry_value_identity(path: &str, name: &str) -> (String, String) {
    (canonical_registry_path(path, 0), name.to_ascii_lowercase())
}

pub fn canonical_registry_id(path: &str, name: &str) -> String {
    let mut out = canonical_registry_path(path, 1 + name.len());
    out.push('|');
    for ch in name.chars() {
        out.push(ch.to_ascii_lowercase());
    }
    out
}

impl Snapshot {
    pub fn find_registry_entry_mut(
        &mut self,
        path: &str,
        name: &str,
    ) -> Option<&mut RegistrySnapshotEntry> {
        let target_id = canonical_registry_id(path, name);
        if self.registry.contains_key(&target_id) {
            return self.registry.get_mut(&target_id);
        }
        self.registry.iter_mut().find_map(|(k, v)| {
            if let Some((p, n)) = k.split_once('|') {
                if canonical_registry_id(p, n) == target_id {
                    return Some(v);
                }
            } else if k.eq_ignore_ascii_case(&target_id) {
                return Some(v);
            }
            None
        })
    }

    pub fn find_registry_entry(&self, path: &str, name: &str) -> Option<&RegistrySnapshotEntry> {
        let target_id = canonical_registry_id(path, name);
        if let Some(entry) = self.registry.get(&target_id) {
            return Some(entry);
        }
        self.registry.iter().find_map(|(k, v)| {
            if let Some((p, n)) = k.split_once('|') {
                if canonical_registry_id(p, n) == target_id {
                    return Some(v);
                }
            } else if k.eq_ignore_ascii_case(&target_id) {
                return Some(v);
            }
            None
        })
    }

    pub fn find_service_entry_mut(&mut self, name: &str) -> Option<&mut ServiceSnapshotEntry> {
        if self.services.contains_key(name) {
            return self.services.get_mut(name);
        }
        self.services.iter_mut().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(name) {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_service_entry(&self, name: &str) -> Option<&ServiceSnapshotEntry> {
        if let Some(entry) = self.services.get(name) {
            return Some(entry);
        }
        self.services.iter().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(name) {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_bcd_entry_mut(&mut self, name: &str) -> Option<&mut BcdSnapshotEntry> {
        if self.bcd.contains_key(name) {
            return self.bcd.get_mut(name);
        }
        self.bcd.iter_mut().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(name) {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_bcd_entry(&self, name: &str) -> Option<&BcdSnapshotEntry> {
        if let Some(entry) = self.bcd.get(name) {
            return Some(entry);
        }
        self.bcd.iter().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(name) {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_dns_entry_mut(&mut self, alias_or_index: &str) -> Option<&mut DnsSnapshotEntry> {
        if self.dns.contains_key(alias_or_index) {
            return self.dns.get_mut(alias_or_index);
        }
        self.dns.iter_mut().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(alias_or_index)
                || v.interface_alias.eq_ignore_ascii_case(alias_or_index)
            {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_dns_entry(&self, alias_or_index: &str) -> Option<&DnsSnapshotEntry> {
        if let Some(entry) = self.dns.get(alias_or_index) {
            return Some(entry);
        }
        self.dns.iter().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(alias_or_index)
                || v.interface_alias.eq_ignore_ascii_case(alias_or_index)
            {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_appx_entry_mut(&mut self, name: &str) -> Option<&mut AppxSnapshotEntry> {
        if self.appx.contains_key(name) {
            return self.appx.get_mut(name);
        }
        self.appx.iter_mut().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(name)
                || v.package_name.eq_ignore_ascii_case(name)
                || v.package_family_name.eq_ignore_ascii_case(name)
            {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_appx_entry(&self, name: &str) -> Option<&AppxSnapshotEntry> {
        if let Some(entry) = self.appx.get(name) {
            return Some(entry);
        }
        self.appx.iter().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(name)
                || v.package_name.eq_ignore_ascii_case(name)
                || v.package_family_name.eq_ignore_ascii_case(name)
            {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_doh_entry(&self, server: &str) -> Option<&DohSnapshotEntry> {
        if let Some(entry) = self.doh.get(server) {
            return Some(entry);
        }
        self.doh.iter().find_map(|(k, v)| {
            if k.eq_ignore_ascii_case(server) || v.server_address.eq_ignore_ascii_case(server) {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_power_setting_entry(&self, setting_guid: &str) -> Option<&PowerSettingEntry> {
        if let Some(p) = &self.power {
            p.settings.iter().find_map(|(k, v)| {
                if k.eq_ignore_ascii_case(setting_guid)
                    || v.setting_guid.eq_ignore_ascii_case(setting_guid)
                {
                    Some(v)
                } else {
                    None
                }
            })
        } else {
            None
        }
    }

    pub fn has_captured_entries(&self) -> bool {
        !self.registry.is_empty()
            || !self.services.is_empty()
            || !self.dns.is_empty()
            || !self.doh.is_empty()
            || !self.bcd.is_empty()
            || !self.file_moves.is_empty()
            || !self.appx.is_empty()
            || self.tcp.is_some()
            || self.power.is_some()
    }

    pub(crate) fn has_ownerless_entries(&self) -> bool {
        self.registry.values().any(|e| e.owners.is_empty())
            || self.services.values().any(|e| e.owners.is_empty())
            || self.dns.values().any(|e| e.owners.is_empty())
            || self.doh.values().any(|e| e.owners.is_empty())
            || self.bcd.values().any(|e| e.owners.is_empty())
            || self.file_moves.values().any(|e| e.owners.is_empty())
            || self.appx.values().any(|e| e.owners.is_empty())
            || self.tcp.as_ref().is_some_and(|e| e.owners.is_empty())
            || self.power.as_ref().is_some_and(|p| {
                p.owners.is_empty() || p.settings.values().any(|e| e.owners.is_empty())
            })
    }

    pub fn key_has_captured_entries(&self, key: &str) -> bool {
        let owns = |owners: &[String]| owners.iter().any(|o| o == key);
        self.registry.values().any(|e| owns(&e.owners))
            || self.services.values().any(|e| owns(&e.owners))
            || self.dns.values().any(|e| owns(&e.owners))
            || self.doh.values().any(|e| owns(&e.owners))
            || self.bcd.values().any(|e| owns(&e.owners))
            || self.file_moves.values().any(|e| owns(&e.owners))
            || self.appx.values().any(|e| owns(&e.owners))
            || self.tcp.as_ref().is_some_and(|e| owns(&e.owners))
            || self
                .power
                .as_ref()
                .is_some_and(|p| owns(&p.owners) || p.settings.values().any(|e| owns(&e.owners)))
    }
}

#[cfg(test)]
mod tests {
    use super::canonical_registry_id;

    #[test]
    fn test_canonical_registry_id_normalizes_hives_and_separators() {
        let expected_hkcu = "hkcu:\\software\\testkey|myval";
        assert_eq!(
            canonical_registry_id("HKCU:\\Software\\TestKey", "MyVal"),
            expected_hkcu
        );
        assert_eq!(
            canonical_registry_id("hkcu\\SOFTWARE\\TESTKEY", "myval"),
            expected_hkcu
        );
        assert_eq!(
            canonical_registry_id("HKEY_CURRENT_USER/software/testkey/", "MYVAL"),
            expected_hkcu
        );
        assert_eq!(
            canonical_registry_id(
                "Microsoft.PowerShell.Core\\Registry::HKEY_CURRENT_USER\\Software\\TestKey\\",
                "MyVal"
            ),
            expected_hkcu
        );
        assert_eq!(
            canonical_registry_id("Registry::HKCU:/Software//TestKey/", "MyVal"),
            "hkcu:\\software\\\\testkey|myval"
        );

        let expected_hklm = "hklm:\\system\\currentcontrolset\\control|waittokill";
        assert_eq!(
            canonical_registry_id("HKLM:\\SYSTEM\\CurrentControlSet\\Control", "WaitToKill"),
            expected_hklm
        );
        assert_eq!(
            canonical_registry_id(
                "HKEY_LOCAL_MACHINE/system/currentcontrolset/control/",
                "waittokill"
            ),
            expected_hklm
        );
        assert_eq!(
            canonical_registry_id("hklm\\System\\CurrentControlSet\\Control", "WAITTOKILL"),
            expected_hklm
        );

        // Root-only hive spellings
        assert_eq!(canonical_registry_id("HKCU:", "Val"), "hkcu:|val");
        assert_eq!(canonical_registry_id("HKCU", "Val"), "hkcu:|val");
        assert_eq!(canonical_registry_id("HKCU:\\", "Val"), "hkcu:|val");
        assert_eq!(
            canonical_registry_id("HKEY_CURRENT_USER/", "Val"),
            "hkcu:|val"
        );
        assert_eq!(canonical_registry_id("HKLM:", "Val"), "hklm:|val");
        assert_eq!(
            canonical_registry_id("HKEY_LOCAL_MACHINE", "Val"),
            "hklm:|val"
        );

        // Unrecognized hive preserves lowercase backslash form
        assert_eq!(
            canonical_registry_id("HKCR:\\.exe", "Bad"),
            "hkcr:\\.exe|bad"
        );
    }
}
