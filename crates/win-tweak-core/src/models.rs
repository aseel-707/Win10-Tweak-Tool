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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ProvisionedRemovalOutcome {
    AttemptedUnknown,
    ConfirmedRemoved,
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
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub provisioned_removal_outcomes: IndexMap<String, ProvisionedRemovalOutcome>,
    #[serde(default)]
    pub ownerless_reversible_restored: bool,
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
            provisioned_removal_outcomes: IndexMap::new(),
            ownerless_reversible_restored: false,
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
    #[serde(default)]
    pub has_pending_ownerless: bool,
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

    pub fn can_restore_full(&self) -> bool {
        !self.is_corrupt()
            && self.status != "Restored"
            && match self.version {
                Some(2) => true,
                Some(3) => self.has_pending_ownerless || !self.pending_keys.is_empty(),
                _ => false,
            }
    }
}

fn canonical_registry_path(path: &str, extra_capacity: usize) -> String {
    if let Some(normalized) = crate::registry::normalize_registry_path(path) {
        let prefix = normalized.hive.canonical_prefix_lower();
        let sub = normalized.subpath.as_ref();
        let mut out = String::with_capacity(prefix.len() + sub.len() + extra_capacity);
        out.push_str(prefix);
        for ch in sub.chars() {
            out.push(ch.to_ascii_lowercase());
        }
        return out;
    }

    // Infallible normalized fallback for unrecognized/unauthorized hives (e.g. HKCR:\.exe)
    let clean: std::borrow::Cow<'_, str> = if path.contains('/') {
        std::borrow::Cow::Owned(path.replace('/', "\\"))
    } else {
        std::borrow::Cow::Borrowed(path)
    };
    let trimmed = crate::registry::strip_registry_provider_prefix(&clean).trim_end_matches('\\');

    let mut out = String::with_capacity(trimmed.len() + extra_capacity);
    for ch in trimmed.chars() {
        out.push(ch.to_ascii_lowercase());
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

#[inline]
fn registry_entry_matches(k: &str, v: &RegistrySnapshotEntry, target_id: &str) -> bool {
    let key_matches = if let Some((p, n)) = k.split_once('|') {
        canonical_registry_id(p, n) == target_id
    } else {
        k.eq_ignore_ascii_case(target_id)
    };
    key_matches || canonical_registry_id(&v.path, &v.name) == target_id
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
            if registry_entry_matches(k, v, &target_id) {
                Some(v)
            } else {
                None
            }
        })
    }

    pub fn find_registry_entry(&self, path: &str, name: &str) -> Option<&RegistrySnapshotEntry> {
        let target_id = canonical_registry_id(path, name);
        if let Some(entry) = self.registry.get(&target_id) {
            return Some(entry);
        }
        self.registry.iter().find_map(|(k, v)| {
            if registry_entry_matches(k, v, &target_id) {
                Some(v)
            } else {
                None
            }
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

    pub(crate) fn has_ownerless_reversible_entries(&self) -> bool {
        self.registry.values().any(|e| e.owners.is_empty())
            || self.services.values().any(|e| e.owners.is_empty())
            || self.dns.values().any(|e| e.owners.is_empty())
            || self.doh.values().any(|e| e.owners.is_empty())
            || self.bcd.values().any(|e| e.owners.is_empty())
            || self.file_moves.values().any(|e| e.owners.is_empty())
            || self
                .appx
                .values()
                .any(|e| e.owners.is_empty() && !e.is_provisioned)
            || self.tcp.as_ref().is_some_and(|e| e.owners.is_empty())
            || self.power.as_ref().is_some_and(|p| {
                ((!p.scheme.is_empty() || !p.created_schemes.is_empty()) && p.owners.is_empty())
                    || p.settings.values().any(|e| e.owners.is_empty())
            })
    }

    pub(crate) fn has_pending_ownerless_reversible(&self) -> bool {
        !self.ownerless_reversible_restored
            && self.status != "Restored"
            && self.has_ownerless_reversible_entries()
    }

    pub fn key_has_captured_entries(&self, key: &str) -> bool {
        self.key_has_entries(key, true)
    }

    pub(crate) fn key_has_automatic_rollback_entries(&self, key: &str) -> bool {
        self.key_has_entries(key, false)
    }

    fn key_has_entries(&self, key: &str, include_provisioned: bool) -> bool {
        let owns = |owners: &[String]| owners.iter().any(|o| o == key);
        self.registry.values().any(|e| owns(&e.owners))
            || self.services.values().any(|e| owns(&e.owners))
            || self.dns.values().any(|e| owns(&e.owners))
            || self.doh.values().any(|e| owns(&e.owners))
            || self.bcd.values().any(|e| owns(&e.owners))
            || self.file_moves.values().any(|e| owns(&e.owners))
            || self
                .appx
                .values()
                .any(|e| (include_provisioned || !e.is_provisioned) && owns(&e.owners))
            || self.tcp.as_ref().is_some_and(|e| owns(&e.owners))
            || self.power.as_ref().is_some_and(|p| {
                ((!p.scheme.is_empty() || !p.created_schemes.is_empty()) && owns(&p.owners))
                    || p.settings.values().any(|e| owns(&e.owners))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_canonical_registry_id_hklm_aliases_and_trailing_slashes() {
        let expected = r"hklm:\path|myvalue";
        for path in [
            r"HKLM:\Path",
            r"HKLM\Path",
            r"HKEY_LOCAL_MACHINE\Path",
            r"HKLM:/Path/",
            r"Registry::HKEY_LOCAL_MACHINE\Path\",
            r"Microsoft.PowerShell.Core\Registry::HKEY_LOCAL_MACHINE\Path",
            r"microsoft.powershell.core/registry::hklm:/path///",
        ] {
            assert_eq!(
                canonical_registry_id(path, "MyValue"),
                expected,
                "Failed to canonicalize HKLM alias: {path}"
            );
        }
    }

    #[test]
    fn test_canonical_registry_id_hkcu_aliases_and_trailing_slashes() {
        let expected = r"hkcu:\software\test|val";
        for path in [
            r"HKCU:\Software\Test",
            r"HKCU\Software\Test",
            r"HKEY_CURRENT_USER\Software\Test",
            r"HKCU:/Software/Test/",
            r"Registry::HKEY_CURRENT_USER\Software\Test\",
            r"Microsoft.PowerShell.Core\Registry::HKEY_CURRENT_USER\Software\Test",
        ] {
            assert_eq!(
                canonical_registry_id(path, "VAL"),
                expected,
                "Failed to canonicalize HKCU alias: {path}"
            );
        }
    }

    #[test]
    fn test_canonical_registry_id_bare_roots_and_unrecognized_hive_fallback() {
        for root in [
            "HKCU",
            "HKCU:",
            r"HKCU:\",
            r"HKCU\",
            "HKEY_CURRENT_USER",
            r"HKEY_CURRENT_USER\",
        ] {
            assert_eq!(canonical_registry_id(root, "Val"), r"hkcu:\|val");
        }
        for root in [
            "HKLM",
            "HKLM:",
            r"HKLM:\",
            r"HKLM\",
            "HKEY_LOCAL_MACHINE",
            r"HKEY_LOCAL_MACHINE\",
        ] {
            assert_eq!(canonical_registry_id(root, "Val"), r"hklm:\|val");
        }

        // Unrecognized hives must remain infallible and normalized
        assert_eq!(
            canonical_registry_id(r"HKCR:\.exe", "Bad"),
            r"hkcr:\.exe|bad"
        );
        assert_eq!(
            canonical_registry_id(r"Registry::HKCR/.exe/", "Bad"),
            r"hkcr\.exe|bad"
        );
    }

    #[test]
    fn test_snapshot_find_registry_entry_matches_legacy_keys_and_entry_fields() {
        let mut snap = Snapshot::default();
        // Legacy map key with unnormalized hive alias + trailing backslash
        snap.registry.insert(
            r"HKEY_LOCAL_MACHINE\Software\Legacy\|ValA".to_string(),
            RegistrySnapshotEntry {
                path: r"HKEY_LOCAL_MACHINE\Software\Legacy\".to_string(),
                name: "ValA".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(1)),
                owners: vec!["opt1".to_string()],
            },
        );
        // Opaque map key whose entry path/name carry the actual target
        snap.registry.insert(
            "opaque_legacy_key_0".to_string(),
            RegistrySnapshotEntry {
                path: r"Microsoft.PowerShell.Core\Registry::HKEY_CURRENT_USER\Software\Opaque\"
                    .to_string(),
                name: "ValB".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(2)),
                owners: vec!["opt2".to_string()],
            },
        );

        assert!(snap
            .find_registry_entry(r"HKLM:\Software\Legacy", "vala")
            .is_some());
        assert!(snap
            .find_registry_entry_mut(r"HKLM\Software\Legacy\", "ValA")
            .is_some());
        assert!(snap
            .find_registry_entry(r"HKCU:\Software\Opaque", "valb")
            .is_some());
        assert!(snap
            .find_registry_entry_mut(r"HKCU:/Software/Opaque/", "ValB")
            .is_some());
    }
}
