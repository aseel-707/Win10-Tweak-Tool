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
#[serde(rename_all = "PascalCase", try_from = "SnapshotInput")]
pub struct Snapshot {
    pub version: u32,
    pub created_at: String,
    pub status: String,
    pub options: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_registry_map")]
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

// DNS entries predating v3 are readable for listing and rollback ordering,
// but their missing mode/GUID cannot be used to restore DNS.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DnsSnapshotEntryInput {
    interface_alias: String,
    #[serde(default, deserialize_with = "deserialize_present")]
    interface_guid: Option<String>,
    address_family: String,
    #[serde(default, deserialize_with = "deserialize_present")]
    automatic: Option<bool>,
    server_addresses: Vec<String>,
    #[serde(default)]
    owners: Vec<String>,
}

fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn deserialize_dns_input_map<'de, D>(
    deserializer: D,
) -> Result<IndexMap<String, DnsSnapshotEntryInput>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct DnsVisitor;

    impl<'de> serde::de::Visitor<'de> for DnsVisitor {
        type Value = IndexMap<String, DnsSnapshotEntryInput>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a map of original DNS values")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            let mut entries = IndexMap::new();
            while let Some((key, entry)) = map.next_entry::<String, DnsSnapshotEntryInput>()? {
                if entries.insert(key, entry).is_some() {
                    return Err(serde::de::Error::custom("Duplicate DNS snapshot key"));
                }
            }
            Ok(entries)
        }
    }

    deserializer.deserialize_map(DnsVisitor)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SnapshotInput {
    version: u32,
    created_at: String,
    status: String,
    options: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_registry_map")]
    registry: IndexMap<String, RegistrySnapshotEntry>,
    #[serde(default)]
    services: IndexMap<String, ServiceSnapshotEntry>,
    #[serde(default, deserialize_with = "deserialize_dns_input_map")]
    dns: IndexMap<String, DnsSnapshotEntryInput>,
    #[serde(default)]
    doh: IndexMap<String, DohSnapshotEntry>,
    #[serde(default)]
    bcd: IndexMap<String, BcdSnapshotEntry>,
    #[serde(default)]
    file_moves: IndexMap<String, FileMoveSnapshotEntry>,
    #[serde(default)]
    appx: IndexMap<String, AppxSnapshotEntry>,
    #[serde(default)]
    provisioned_removal_outcomes: IndexMap<String, ProvisionedRemovalOutcome>,
    #[serde(default)]
    ownerless_reversible_restored: bool,
    #[serde(default, deserialize_with = "deserialize_power_opt")]
    power: Option<PowerSnapshot>,
    #[serde(default)]
    tcp: Option<TcpGlobalSnapshotEntry>,
    #[serde(default)]
    restored_keys: Vec<String>,
    #[serde(default)]
    notes: Vec<String>,
}

impl TryFrom<SnapshotInput> for Snapshot {
    type Error = &'static str;

    fn try_from(input: SnapshotInput) -> Result<Self, Self::Error> {
        let legacy = input.version == 2;
        let mut dns = IndexMap::with_capacity(input.dns.len());
        for (key, entry) in input.dns {
            let interface_guid = match entry.interface_guid {
                Some(guid) => guid,
                None if legacy => String::new(),
                None => return Err("Missing DNS snapshot field InterfaceGuid"),
            };
            let automatic = match entry.automatic {
                Some(automatic) => automatic,
                None if legacy => false,
                None => return Err("Missing DNS snapshot field Automatic"),
            };
            dns.insert(
                key,
                DnsSnapshotEntry {
                    interface_alias: entry.interface_alias,
                    interface_guid,
                    address_family: entry.address_family,
                    automatic,
                    server_addresses: entry.server_addresses,
                    owners: entry.owners,
                },
            );
        }

        Ok(Self {
            version: input.version,
            created_at: input.created_at,
            status: input.status,
            options: input.options,
            registry: input.registry,
            services: input.services,
            dns,
            doh: input.doh,
            bcd: input.bcd,
            file_moves: input.file_moves,
            appx: input.appx,
            provisioned_removal_outcomes: input.provisioned_removal_outcomes,
            ownerless_reversible_restored: input.ownerless_reversible_restored,
            power: input.power,
            tcp: input.tcp,
            restored_keys: input.restored_keys,
            notes: input.notes,
        })
    }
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

pub(crate) fn merge_registry_baseline(
    registry: &mut IndexMap<String, RegistrySnapshotEntry>,
    incoming: RegistrySnapshotEntry,
) -> Result<(), String> {
    let id = canonical_registry_id(&incoming.path, &incoming.name);
    if let Some(existing) = registry.get_mut(&id) {
        if existing.key_existed != incoming.key_existed
            || existing.exists != incoming.exists
            || existing.kind != incoming.kind
            || existing.value != incoming.value
        {
            return Err(format!("Conflicting registry baselines for {id}"));
        }
        if existing.owners.is_empty() != incoming.owners.is_empty() {
            return Err(format!("Conflicting registry rollback scope for {id}"));
        }
        for owner in incoming.owners {
            if !existing.owners.contains(&owner) {
                existing.owners.push(owner);
            }
        }
    } else {
        registry.insert(id, incoming);
    }
    Ok(())
}

fn deserialize_registry_map<'de, D>(
    deserializer: D,
) -> Result<IndexMap<String, RegistrySnapshotEntry>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct RegistryVisitor;

    impl<'de> serde::de::Visitor<'de> for RegistryVisitor {
        type Value = IndexMap<String, RegistrySnapshotEntry>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a map of original registry values")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            let mut normalized = IndexMap::new();
            while let Some((_, entry)) = map.next_entry::<String, RegistrySnapshotEntry>()? {
                merge_registry_baseline(&mut normalized, entry)
                    .map_err(serde::de::Error::custom)?;
            }
            Ok(normalized)
        }
    }

    deserializer.deserialize_map(RegistryVisitor)
}

impl Snapshot {
    pub fn find_registry_entry_mut(
        &mut self,
        path: &str,
        name: &str,
    ) -> Option<&mut RegistrySnapshotEntry> {
        let target_id = canonical_registry_id(path, name);
        self.registry.get_mut(&target_id)
    }

    pub fn find_registry_entry(&self, path: &str, name: &str) -> Option<&RegistrySnapshotEntry> {
        let target_id = canonical_registry_id(path, name);
        self.registry.get(&target_id)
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
    fn duplicate_snapshot_registry_aliases_preserve_owners_and_reject_conflicts() {
        let first = RegistrySnapshotEntry {
            path: r"HKCU:\Software\Demo".to_string(),
            name: "Example".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(serde_json::json!(1)),
            owners: vec!["first".to_string()],
        };
        let mut second = first.clone();
        second.path = r"Registry::HKCU:/software/demo".to_string();
        second.name = "EXAMPLE".to_string();
        second.owners = vec!["second".to_string()];
        let fixture = |duplicate: &RegistrySnapshotEntry| {
            let base = serde_json::to_string(&Snapshot::default()).unwrap();
            let first = serde_json::to_string(&first).unwrap();
            let second = serde_json::to_string(duplicate).unwrap();
            let records = format!(r#""Registry":{{"same":{first},"same":{second}}}"#);
            assert!(base.contains(r#""Registry":{}"#));
            serde_json::from_str::<Snapshot>(&base.replacen(r#""Registry":{}"#, &records, 1))
        };

        let loaded = fixture(&second).unwrap();
        assert_eq!(loaded.registry.len(), 1);
        let entry = loaded.registry.values().next().unwrap();
        assert_eq!(entry.path, first.path);
        assert_eq!(entry.owners, vec!["first", "second"]);

        let mut ambiguous = second.clone();
        ambiguous.owners.clear();
        assert!(fixture(&ambiguous)
            .unwrap_err()
            .to_string()
            .contains("Conflicting registry rollback scope"));
        second.value = Some(serde_json::json!(2));
        assert!(fixture(&second)
            .unwrap_err()
            .to_string()
            .contains("Conflicting registry baselines"));
    }

    use serde_json::json;

    #[test]
    fn test_deserialize_snapshot_normalizes_legacy_registry_keys() {
        let raw = json!({
            "Version": 3,
            "CreatedAt": "2026-01-01T00:00:00Z",
            "Status": "Completed",
            "Options": ["safe"],
            "Registry": {
                "HKCU:/Software/WinTweakLegacy/SubKey|LegacyVal": {
                    "Path": "HKCU:\\Software\\WinTweakLegacy\\SubKey",
                    "Name": "LegacyVal",
                    "KeyExisted": true,
                    "Exists": true,
                    "Kind": "DWord",
                    "Value": 1,
                    "Owners": ["safe"]
                },
                "Microsoft.PowerShell.Core\\Registry::HKLM\\SOFTWARE\\Policies\\Test|PrefixedVal": {
                    "Path": "HKLM:\\SOFTWARE\\Policies\\Test",
                    "Name": "PrefixedVal",
                    "KeyExisted": true,
                    "Exists": false,
                    "Kind": null,
                    "Value": null,
                    "Owners": ["safe"]
                }
            }
        });

        let mut snap: Snapshot = serde_json::from_value(raw).unwrap();
        assert!(snap
            .registry
            .contains_key("hkcu:\\software\\wintweaklegacy\\subkey|legacyval"));
        assert!(snap
            .registry
            .contains_key("hklm:\\software\\policies\\test|prefixedval"));

        assert!(snap
            .find_registry_entry("HKCU:\\Software\\WinTweakLegacy\\SubKey", "LegacyVal")
            .is_some());
        assert!(snap
            .find_registry_entry_mut("Registry::HKLM/SOFTWARE/Policies/Test", "PREFIXEDVAL")
            .is_some());
        assert!(snap
            .find_registry_entry("HKCU:\\Software\\WinTweakLegacy\\SubKey", "MissingVal")
            .is_none());
        assert!(snap
            .find_registry_entry_mut("HKCU:\\Software\\WinTweakLegacy\\SubKey", "MissingVal")
            .is_none());
    }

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
        let mut raw_snap = Snapshot::default();
        // Legacy map key with unnormalized hive alias + trailing backslash
        raw_snap.registry.insert(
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
        raw_snap.registry.insert(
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
        let mut snap: Snapshot =
            serde_json::from_str(&serde_json::to_string(&raw_snap).unwrap()).unwrap();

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
