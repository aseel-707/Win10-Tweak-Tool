use crate::error::{Result, TweakError};
use crate::models::{
    canonical_registry_id, merge_registry_baseline, BcdSnapshotEntry, RegistrySnapshotEntry,
    ServiceSnapshotEntry, Snapshot, SnapshotSummary,
};
use crate::registry::{
    reg_get_raw_with_key_status, reg_remove_key_if_empty, reg_remove_value, reg_set_raw,
    OwnedRegKey, RegistryReadCache,
};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const MAX_SNAPSHOT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op")]
enum WalRecord {
    Registry {
        id: String,
        entry: RegistrySnapshotEntry,
    },
    AddRegistryOwner {
        path: String,
        name: String,
        owner: String,
    },
    FileMove {
        key: String,
        entry: crate::models::FileMoveSnapshotEntry,
    },
    AddFileMoveOwner {
        source: String,
        owner: String,
    },
    Service {
        key: String,
        entry: ServiceSnapshotEntry,
    },
    AddServiceOwner {
        name: String,
        owner: String,
    },
    PowerInit {
        scheme: String,
    },
    AddPowerOwner {
        owner: String,
    },
    PowerSetting {
        key: String,
        entry: crate::models::PowerSettingEntry,
    },
    AddPowerSettingOwner {
        key: String,
        owner: String,
    },
    Bcd {
        key: String,
        entry: BcdSnapshotEntry,
    },
    AddBcdOwner {
        name: String,
        owner: String,
    },
    Tcp {
        entry: crate::models::TcpGlobalSnapshotEntry,
    },
    AddTcpOwner {
        owner: String,
    },
    Dns {
        key: String,
        entry: crate::models::DnsSnapshotEntry,
    },
    AddDnsOwner {
        interface_alias: String,
        owner: String,
    },
    Appx {
        key: String,
        entry: crate::models::AppxSnapshotEntry,
    },
    AddAppxOwner {
        package_name: String,
        owner: String,
    },
    ProvisionedRemoval {
        key: String,
        entry: crate::models::AppxSnapshotEntry,
        outcome: crate::models::ProvisionedRemovalOutcome,
    },
}

fn apply_batch_in_order<T>(entries: &[T], mut apply: impl FnMut(&T) -> Result<()>) -> Result<()> {
    for entry in entries {
        apply(entry)?;
    }
    Ok(())
}

impl WalRecord {
    fn apply(&self, snapshot: &mut Snapshot) -> Result<()> {
        match self {
            Self::Registry { entry, .. } => {
                merge_registry_baseline(&mut snapshot.registry, entry.clone())
                    .map_err(TweakError::Journal)?;
            }
            Self::AddRegistryOwner { path, name, owner } => {
                if let Some(entry) = snapshot.find_registry_entry_mut(path, name) {
                    if !entry.owners.contains(owner) {
                        entry.owners.push(owner.clone());
                    }
                }
            }
            Self::FileMove { key, entry } => {
                snapshot.file_moves.insert(key.clone(), entry.clone());
            }
            Self::AddFileMoveOwner { source, owner } => {
                if let Some(entry) = find_file_move_entry_mut(snapshot, source) {
                    if !entry.owners.contains(owner) {
                        entry.owners.push(owner.clone());
                    }
                }
            }
            Self::Service { key, entry } => {
                snapshot.services.insert(key.clone(), entry.clone());
            }
            Self::AddServiceOwner { name, owner } => {
                if let Some(entry) = snapshot.find_service_entry_mut(name) {
                    if !entry.owners.contains(owner) {
                        entry.owners.push(owner.clone());
                    }
                }
            }
            Self::PowerInit { scheme } => {
                snapshot
                    .power
                    .get_or_insert_with(|| crate::models::PowerSnapshot {
                        scheme: scheme.clone(),
                        owners: Vec::new(),
                        created_schemes: Vec::new(),
                        settings: IndexMap::new(),
                    });
            }
            Self::AddPowerOwner { owner } => {
                if let Some(power) = snapshot.power.as_mut() {
                    if !power.owners.contains(owner) {
                        power.owners.push(owner.clone());
                    }
                }
            }
            Self::PowerSetting { key, entry } => {
                if let Some(power) = snapshot.power.as_mut() {
                    power.settings.insert(key.clone(), entry.clone());
                }
            }
            Self::AddPowerSettingOwner { key, owner } => {
                if let Some(power) = snapshot.power.as_mut() {
                    if let Some(entry) = power.settings.get_mut(key) {
                        if !entry.owners.contains(owner) {
                            entry.owners.push(owner.clone());
                        }
                    }
                }
            }
            Self::Bcd { key, entry } => {
                snapshot.bcd.insert(key.clone(), entry.clone());
            }
            Self::AddBcdOwner { name, owner } => {
                if let Some(entry) = snapshot.find_bcd_entry_mut(name) {
                    if !entry.owners.contains(owner) {
                        entry.owners.push(owner.clone());
                    }
                }
            }
            Self::Tcp { entry } => {
                snapshot.tcp = Some(entry.clone());
            }
            Self::AddTcpOwner { owner } => {
                if let Some(entry) = snapshot.tcp.as_mut() {
                    if !entry.owners.contains(owner) {
                        entry.owners.push(owner.clone());
                    }
                }
            }
            Self::Dns { key, entry } => {
                snapshot.dns.insert(key.clone(), entry.clone());
            }
            Self::AddDnsOwner {
                interface_alias,
                owner,
            } => {
                if let Some(entry) = snapshot.find_dns_entry_mut(interface_alias) {
                    if !entry.owners.contains(owner) {
                        entry.owners.push(owner.clone());
                    }
                }
            }
            Self::Appx { key, entry } => {
                snapshot.appx.insert(key.clone(), entry.clone());
            }
            Self::ProvisionedRemoval {
                key,
                entry,
                outcome,
            } => {
                snapshot.appx.insert(key.clone(), entry.clone());
                snapshot
                    .provisioned_removal_outcomes
                    .insert(entry.package_name.to_ascii_lowercase(), *outcome);
            }
            Self::AddAppxOwner {
                package_name,
                owner,
            } => {
                if let Some(entry) = snapshot.find_appx_entry_mut(package_name) {
                    if !entry.owners.contains(owner) {
                        entry.owners.push(owner.clone());
                    }
                }
            }
        }
        Ok(())
    }
}

struct ActiveSnapshot {
    path: PathBuf,
    snapshot: Snapshot,
    wal_path: PathBuf,
    wal_file: fs::File,
    wal_synced_len: u64,
    wal_failed: bool,
    provisioned_journal_failed: bool,
    pending_wal_records: Vec<WalRecord>,
    wal_encode_buf: Vec<u8>,
    base_snapshot_bytes: u64,
}

fn deserialize_non_empty_seq<'de, D>(deserializer: D) -> std::result::Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct NonEmptySeqVisitor;

    impl<'de> serde::de::Visitor<'de> for NonEmptySeqVisitor {
        type Value = bool;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a sequence")
        }

        fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            let mut non_empty = false;
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                non_empty = true;
            }
            Ok(non_empty)
        }
    }

    deserializer.deserialize_seq(NonEmptySeqVisitor)
}

#[derive(Debug, Default)]
struct HeaderSectionOwners {
    has_ownerless: bool,
    owners: HashSet<String>,
}

#[derive(Deserialize)]
struct HeaderOwnedEntry {
    #[serde(rename = "Owners", default)]
    owners: Vec<String>,
}

#[derive(Deserialize)]
struct HeaderAppxEntry {
    #[serde(rename = "IsProvisioned", default)]
    is_provisioned: bool,
    #[serde(rename = "Owners", default)]
    owners: Vec<String>,
}

fn deserialize_map_section_owners<'de, D>(
    deserializer: D,
) -> std::result::Result<HeaderSectionOwners, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct MapSectionOwnersVisitor;

    impl<'de> serde::de::Visitor<'de> for MapSectionOwnersVisitor {
        type Value = HeaderSectionOwners;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a map of snapshot entries")
        }

        fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            let mut summary = HeaderSectionOwners::default();
            while let Some((_, entry)) =
                map.next_entry::<serde::de::IgnoredAny, HeaderOwnedEntry>()?
            {
                if entry.owners.is_empty() {
                    summary.has_ownerless = true;
                } else {
                    summary.owners.extend(entry.owners);
                }
            }
            Ok(summary)
        }
    }

    deserializer.deserialize_map(MapSectionOwnersVisitor)
}

fn deserialize_appx_section_owners<'de, D>(
    deserializer: D,
) -> std::result::Result<HeaderSectionOwners, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct AppxSectionOwnersVisitor;

    impl<'de> serde::de::Visitor<'de> for AppxSectionOwnersVisitor {
        type Value = HeaderSectionOwners;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a map of AppX snapshot entries")
        }

        fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            let mut summary = HeaderSectionOwners::default();
            while let Some((_, entry)) =
                map.next_entry::<serde::de::IgnoredAny, HeaderAppxEntry>()?
            {
                if entry.owners.is_empty() {
                    if !entry.is_provisioned {
                        summary.has_ownerless = true;
                    }
                } else {
                    summary.owners.extend(entry.owners);
                }
            }
            Ok(summary)
        }
    }

    deserializer.deserialize_map(AppxSectionOwnersVisitor)
}

fn deserialize_opt_section_owners<'de, D>(
    deserializer: D,
) -> std::result::Result<HeaderSectionOwners, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let entry: Option<HeaderOwnedEntry> = Option::deserialize(deserializer)?;
    let mut summary = HeaderSectionOwners::default();
    if let Some(entry) = entry {
        if entry.owners.is_empty() {
            summary.has_ownerless = true;
        } else {
            summary.owners.extend(entry.owners);
        }
    }
    Ok(summary)
}

fn deserialize_power_section_owners<'de, D>(
    deserializer: D,
) -> std::result::Result<HeaderSectionOwners, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct PowerSectionOwnersVisitor;

    impl<'de> serde::de::Visitor<'de> for PowerSectionOwnersVisitor {
        type Value = HeaderSectionOwners;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("null, legacy power scheme string, or PowerSnapshot object")
        }

        fn visit_none<E>(self) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(HeaderSectionOwners::default())
        }

        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(HeaderSectionOwners::default())
        }

        fn visit_str<E>(self, v: &str) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(HeaderSectionOwners {
                has_ownerless: !v.is_empty(),
                owners: HashSet::new(),
            })
        }

        fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            struct NonEmptyStr(bool);
            impl<'de> Deserialize<'de> for NonEmptyStr {
                fn deserialize<D2>(deserializer: D2) -> std::result::Result<Self, D2::Error>
                where
                    D2: serde::Deserializer<'de>,
                {
                    struct StrVisitor;
                    impl<'de> serde::de::Visitor<'de> for StrVisitor {
                        type Value = NonEmptyStr;
                        fn expecting(
                            &self,
                            formatter: &mut std::fmt::Formatter<'_>,
                        ) -> std::fmt::Result {
                            formatter.write_str("a string")
                        }
                        fn visit_str<E2>(self, v: &str) -> std::result::Result<Self::Value, E2>
                        where
                            E2: serde::de::Error,
                        {
                            Ok(NonEmptyStr(!v.is_empty()))
                        }
                    }
                    deserializer.deserialize_str(StrVisitor)
                }
            }

            struct NonEmptySeqFlag(bool);
            impl<'de> Deserialize<'de> for NonEmptySeqFlag {
                fn deserialize<D2>(deserializer: D2) -> std::result::Result<Self, D2::Error>
                where
                    D2: serde::Deserializer<'de>,
                {
                    deserialize_non_empty_seq(deserializer).map(NonEmptySeqFlag)
                }
            }

            struct SettingsSectionOwners(HeaderSectionOwners);
            impl<'de> Deserialize<'de> for SettingsSectionOwners {
                fn deserialize<D2>(deserializer: D2) -> std::result::Result<Self, D2::Error>
                where
                    D2: serde::Deserializer<'de>,
                {
                    deserialize_map_section_owners(deserializer).map(SettingsSectionOwners)
                }
            }

            let mut has_scheme = false;
            let mut has_created_schemes = false;
            let mut scheme_owners: Vec<String> = Vec::new();
            let mut settings = HeaderSectionOwners::default();

            while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                match key.as_ref() {
                    "Scheme" => {
                        has_scheme = map.next_value::<NonEmptyStr>()?.0;
                    }
                    "CreatedSchemes" => {
                        has_created_schemes = map.next_value::<NonEmptySeqFlag>()?.0;
                    }
                    "Owners" => {
                        scheme_owners = map.next_value::<Vec<String>>()?;
                    }
                    "Settings" => {
                        settings = map.next_value::<SettingsSectionOwners>()?.0;
                    }
                    _ => {
                        let _ = map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
            }

            let has_scheme_baseline = has_scheme || has_created_schemes;
            let has_ownerless =
                (has_scheme_baseline && scheme_owners.is_empty()) || settings.has_ownerless;
            let mut owners = settings.owners;
            if has_scheme_baseline {
                owners.extend(scheme_owners);
            }

            Ok(HeaderSectionOwners {
                has_ownerless,
                owners,
            })
        }
    }

    deserializer.deserialize_any(PowerSectionOwnersVisitor)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SnapshotHeader {
    version: u32,
    created_at: String,
    status: String,
    options: Vec<String>,
    #[serde(default)]
    restored_keys: Vec<String>,
    #[serde(default)]
    ownerless_reversible_restored: bool,
    #[serde(
        rename = "Registry",
        default,
        deserialize_with = "deserialize_map_section_owners"
    )]
    registry_owners: HeaderSectionOwners,
    #[serde(
        rename = "Services",
        default,
        deserialize_with = "deserialize_map_section_owners"
    )]
    services_owners: HeaderSectionOwners,
    #[serde(
        rename = "Dns",
        default,
        deserialize_with = "deserialize_map_section_owners"
    )]
    dns_owners: HeaderSectionOwners,
    #[serde(
        rename = "Doh",
        default,
        deserialize_with = "deserialize_map_section_owners"
    )]
    doh_owners: HeaderSectionOwners,
    #[serde(
        rename = "Bcd",
        default,
        deserialize_with = "deserialize_map_section_owners"
    )]
    bcd_owners: HeaderSectionOwners,
    #[serde(
        rename = "FileMoves",
        default,
        deserialize_with = "deserialize_map_section_owners"
    )]
    file_moves_owners: HeaderSectionOwners,
    #[serde(
        rename = "Appx",
        default,
        deserialize_with = "deserialize_appx_section_owners"
    )]
    appx_owners: HeaderSectionOwners,
    #[serde(
        rename = "Tcp",
        default,
        deserialize_with = "deserialize_opt_section_owners"
    )]
    tcp_owners: HeaderSectionOwners,
    #[serde(
        rename = "Power",
        default,
        deserialize_with = "deserialize_power_section_owners"
    )]
    power_owners: HeaderSectionOwners,
    #[serde(skip)]
    pending_keys: Vec<String>,
    #[serde(skip)]
    has_pending_ownerless: bool,
}

impl SnapshotHeader {
    fn has_captured_owner(&self, key: &str) -> bool {
        self.registry_owners.owners.contains(key)
            || self.services_owners.owners.contains(key)
            || self.dns_owners.owners.contains(key)
            || self.doh_owners.owners.contains(key)
            || self.bcd_owners.owners.contains(key)
            || self.file_moves_owners.owners.contains(key)
            || self.appx_owners.owners.contains(key)
            || self.tcp_owners.owners.contains(key)
            || self.power_owners.owners.contains(key)
    }

    fn compute_has_pending_ownerless(&self) -> bool {
        self.version == 3
            && !self.ownerless_reversible_restored
            && self.status != "Restored"
            && (self.registry_owners.has_ownerless
                || self.services_owners.has_ownerless
                || self.dns_owners.has_ownerless
                || self.doh_owners.has_ownerless
                || self.bcd_owners.has_ownerless
                || self.file_moves_owners.has_ownerless
                || self.appx_owners.has_ownerless
                || self.tcp_owners.has_ownerless
                || self.power_owners.has_ownerless)
    }
}

fn registry_entry_identity(entry: &RegistrySnapshotEntry) -> (String, String) {
    (
        canonical_registry_id(&entry.path, ""),
        entry.name.to_ascii_lowercase(),
    )
}

/// Compact representation of a newer snapshot's unrestored targets and flags needed by
/// `check_newer_snapshot_overlap`, avoiding retaining full `Snapshot` bodies in memory.
struct NewerSnapshotOverlapIndex {
    version: u32,
    is_restored: bool,
    has_unrestored_baseline: bool,
    has_only_irreversible_provisioned_pending: bool,
    unrestored_registry: HashSet<(String, String)>,
    unrestored_services: HashSet<String>,
    unrestored_bcd: HashSet<String>,
    unrestored_dns_guids: HashSet<Uuid>,
    unrestored_dns_aliases_without_guid: HashSet<String>,
    unrestored_dns_all_aliases: HashSet<String>,
    unrestored_appx: HashSet<String>,
    unrestored_doh: HashSet<String>,
    unrestored_file_move_paths: HashSet<String>,
    has_unrestored_tcp: bool,
    has_unrestored_power: bool,
}

impl NewerSnapshotOverlapIndex {
    fn from_snapshot(snap: &Snapshot) -> Self {
        let is_restored = snap.status == "Restored";
        let has_unrestored_baseline = snapshot_has_unrestored_baseline(snap);
        let has_only_irreversible_provisioned_pending =
            has_only_irreversible_provisioned_pending(snap);

        if is_restored || snap.version != 3 || !has_unrestored_baseline {
            return Self {
                version: snap.version,
                is_restored,
                has_unrestored_baseline,
                has_only_irreversible_provisioned_pending,
                unrestored_registry: HashSet::new(),
                unrestored_services: HashSet::new(),
                unrestored_bcd: HashSet::new(),
                unrestored_dns_guids: HashSet::new(),
                unrestored_dns_aliases_without_guid: HashSet::new(),
                unrestored_dns_all_aliases: HashSet::new(),
                unrestored_appx: HashSet::new(),
                unrestored_doh: HashSet::new(),
                unrestored_file_move_paths: HashSet::new(),
                has_unrestored_tcp: false,
                has_unrestored_power: false,
            };
        }

        let newer_restored_keys: HashSet<&str> =
            snap.restored_keys.iter().map(String::as_str).collect();
        // An ownerless baseline is pending until its full restore is durably
        // recorded, even when the snapshot still has other unfinished work.
        let pending = |owners: &[String]| {
            if owners.is_empty() {
                !snap.ownerless_reversible_restored
            } else {
                has_unrestored_owner(owners, &newer_restored_keys)
            }
        };

        // A legacy snapshot can contain multiple stored aliases for one target.
        // Index all pending records by normalized (path, name) identity instead of letting
        // one restored alias or opaque map key hide another pending entry.
        let mut unrestored_registry = HashSet::new();
        for entry in snap.registry.values() {
            if pending(&entry.owners) {
                unrestored_registry.insert(registry_entry_identity(entry));
            }
        }

        let mut unrestored_services = HashSet::new();
        for (k, entry) in &snap.services {
            if pending(&entry.owners) {
                unrestored_services.insert(k.to_ascii_lowercase());
                unrestored_services.insert(entry.name.to_ascii_lowercase());
            }
        }

        let mut unrestored_bcd = HashSet::new();
        for (k, entry) in &snap.bcd {
            if pending(&entry.owners) {
                unrestored_bcd.insert(k.to_ascii_lowercase());
                unrestored_bcd.insert(entry.name.to_ascii_lowercase());
            }
        }

        let mut unrestored_dns_guids = HashSet::new();
        let mut unrestored_dns_aliases_without_guid = HashSet::new();
        let mut unrestored_dns_all_aliases = HashSet::new();
        for entry in snap.dns.values() {
            if pending(&entry.owners) {
                let alias_lower = entry.interface_alias.to_ascii_lowercase();
                if let Ok(guid) = Uuid::parse_str(entry.interface_guid.trim()) {
                    unrestored_dns_guids.insert(guid);
                } else {
                    unrestored_dns_aliases_without_guid.insert(alias_lower.clone());
                }
                unrestored_dns_all_aliases.insert(alias_lower);
            }
        }

        let mut unrestored_appx = HashSet::new();
        for (k, entry) in &snap.appx {
            if !entry.is_provisioned && pending(&entry.owners) {
                unrestored_appx.insert(k.to_ascii_lowercase());
                unrestored_appx.insert(entry.package_name.to_ascii_lowercase());
                if !entry.package_family_name.is_empty() {
                    unrestored_appx.insert(entry.package_family_name.to_ascii_lowercase());
                }
            }
        }

        let mut unrestored_doh = HashSet::new();
        for (k, entry) in &snap.doh {
            if pending(&entry.owners) {
                unrestored_doh.insert(k.to_ascii_lowercase());
                unrestored_doh.insert(entry.server_address.to_ascii_lowercase());
            }
        }

        let mut unrestored_file_move_paths = HashSet::new();
        for entry in snap.file_moves.values() {
            if pending(&entry.owners) {
                let src = normalize_windows_path(&entry.source);
                if !src.is_empty() {
                    unrestored_file_move_paths.insert(src);
                }
                let dst = normalize_windows_path(&entry.destination);
                if !dst.is_empty() {
                    unrestored_file_move_paths.insert(dst);
                }
            }
        }

        let has_unrestored_tcp = snap.tcp.as_ref().is_some_and(|t| pending(&t.owners));

        let has_unrestored_power = snap.power.as_ref().is_some_and(|p| {
            ((!p.scheme.is_empty() || !p.created_schemes.is_empty()) && pending(&p.owners))
                || p.settings.values().any(|s| pending(&s.owners))
        });

        Self {
            version: snap.version,
            is_restored,
            has_unrestored_baseline,
            has_only_irreversible_provisioned_pending,
            unrestored_registry,
            unrestored_services,
            unrestored_bcd,
            unrestored_dns_guids,
            unrestored_dns_aliases_without_guid,
            unrestored_dns_all_aliases,
            unrestored_appx,
            unrestored_doh,
            unrestored_file_move_paths,
            has_unrestored_tcp,
            has_unrestored_power,
        }
    }
}

enum TrackedNewerSnapshot {
    Indexed {
        filename: String,
        overlaps: Box<NewerSnapshotOverlapIndex>,
    },
    Corrupt {
        filename: String,
        error: String,
    },
}

struct RestoreSnapshotOutcome {
    snapshot: Snapshot,
    newly_restored_keys: Vec<String>,
    errors: Vec<String>,
}

struct RestoreFlagGuard<'a>(&'a AtomicBool);

fn add_owner(owners: &mut Vec<String>, current_key: Option<&str>) -> bool {
    let Some(key) = current_key else {
        return false;
    };
    if owners.iter().any(|owner| owner == key) {
        return false;
    }
    owners.push(key.to_string());
    true
}

fn initial_owners(current_key: Option<&str>) -> Vec<String> {
    current_key
        .map(|key| vec![key.to_string()])
        .unwrap_or_default()
}

fn normalize_windows_path(path: &str) -> String {
    // Whitespace can be part of a filename; do not collapse distinct journal entries.
    let stripped = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix("//?/"))
        .unwrap_or(path);
    stripped
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[cfg(test)]
fn file_move_paths_overlap(a_src: &str, a_dst: &str, b_src: &str, b_dst: &str) -> bool {
    let matches = |x: &str, y: &str| !x.is_empty() && x == y;
    matches(a_src, b_src) || matches(a_src, b_dst) || matches(a_dst, b_src) || matches(a_dst, b_dst)
}

fn find_file_move_entry_mut<'a>(
    snapshot: &'a mut Snapshot,
    source: &str,
) -> Option<&'a mut crate::models::FileMoveSnapshotEntry> {
    if snapshot.file_moves.contains_key(source) {
        return snapshot.file_moves.get_mut(source);
    }
    let target = normalize_windows_path(source);
    snapshot.file_moves.iter_mut().find_map(|(k, v)| {
        if normalize_windows_path(k) == target || normalize_windows_path(&v.source) == target {
            Some(v)
        } else {
            None
        }
    })
}

fn record_file_move_in_snapshot(
    snapshot: &mut Snapshot,
    source: &str,
    destination: &str,
    current_key: Option<&str>,
) -> Option<WalRecord> {
    if let Some(entry) = find_file_move_entry_mut(snapshot, source) {
        if add_owner(&mut entry.owners, current_key) {
            Some(WalRecord::AddFileMoveOwner {
                source: source.to_string(),
                owner: current_key.unwrap().to_string(),
            })
        } else {
            None
        }
    } else {
        let entry = crate::models::FileMoveSnapshotEntry {
            source: source.to_string(),
            destination: destination.to_string(),
            owners: initial_owners(current_key),
        };
        let key = source.to_string();
        snapshot.file_moves.insert(key.clone(), entry.clone());
        Some(WalRecord::FileMove { key, entry })
    }
}

fn has_selected_owner(owners: &[String], selected_keys: &HashSet<&str>) -> bool {
    owners.iter().any(|o| selected_keys.contains(o.as_str()))
}

fn has_unrestored_owner(owners: &[String], restored_keys: &HashSet<&str>) -> bool {
    owners.is_empty() || owners.iter().any(|o| !restored_keys.contains(o.as_str()))
}

fn is_entry_pending(owners: &[String], restored_keys: &HashSet<&str>) -> bool {
    if owners.is_empty() {
        true
    } else {
        has_unrestored_owner(owners, restored_keys)
    }
}

// Pending owners that are all selected for restore and share a captured baseline
// must pass overlap filtering as a single unit so blocking one co-owner never
// marks another co-owner restored without restoring their shared baseline.
// Unselected pending co-owners are intentionally left out so explicit selective
// rollback of one owner still succeeds while `should_restore` preserves the
// shared baseline until the final pending owner is reverted.
fn pending_restore_owner_groups<'a>(
    snapshot: &'a Snapshot,
    selected: &'a [String],
) -> Vec<Vec<&'a str>> {
    let eligible: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let restored: HashSet<&str> = snapshot.restored_keys.iter().map(String::as_str).collect();
    let owner_slices: Vec<&[String]> = snapshot
        .registry
        .values()
        .map(|e| e.owners.as_slice())
        .chain(snapshot.services.values().map(|e| e.owners.as_slice()))
        .chain(snapshot.dns.values().map(|e| e.owners.as_slice()))
        .chain(snapshot.doh.values().map(|e| e.owners.as_slice()))
        .chain(snapshot.bcd.values().map(|e| e.owners.as_slice()))
        .chain(snapshot.file_moves.values().map(|e| e.owners.as_slice()))
        .chain(snapshot.appx.values().map(|e| e.owners.as_slice()))
        .chain(snapshot.tcp.iter().map(|e| e.owners.as_slice()))
        .chain(snapshot.power.iter().flat_map(|power| {
            std::iter::once(power.owners.as_slice())
                .chain(power.settings.values().map(|e| e.owners.as_slice()))
        }))
        .filter(|owners| {
            let mut pending = owners
                .iter()
                .map(String::as_str)
                .filter(|owner| !restored.contains(owner));
            pending.clone().next().is_some() && pending.all(|owner| eligible.contains(owner))
        })
        .collect();
    let mut seen = HashSet::new();
    let mut groups = Vec::new();
    for seed in selected.iter().map(String::as_str) {
        if seen.contains(seed) || restored.contains(seed) {
            continue;
        }
        let mut group = vec![seed];
        let mut members = HashSet::from([seed]);
        loop {
            let old_len = group.len();
            for owners in &owner_slices {
                if owners.iter().any(|owner| members.contains(owner.as_str())) {
                    for owner in owners.iter().map(String::as_str) {
                        if !restored.contains(owner) && members.insert(owner) {
                            group.push(owner);
                        }
                    }
                }
            }
            if old_len == group.len() {
                break;
            }
        }
        group.sort_unstable();
        seen.extend(group.iter().copied());
        groups.push(group);
    }
    groups
}

fn snapshot_has_unrestored_baseline(snapshot: &Snapshot) -> bool {
    if snapshot.status == "Restored" {
        return false;
    }
    let restored: HashSet<&str> = snapshot.restored_keys.iter().map(String::as_str).collect();
    let reversible_pending = |owners: &[String]| {
        if owners.is_empty() {
            !snapshot.ownerless_reversible_restored
        } else {
            has_unrestored_owner(owners, &restored)
        }
    };
    snapshot
        .registry
        .values()
        .any(|e| reversible_pending(&e.owners))
        || snapshot
            .services
            .values()
            .any(|e| reversible_pending(&e.owners))
        || snapshot.dns.values().any(|e| reversible_pending(&e.owners))
        || snapshot.doh.values().any(|e| reversible_pending(&e.owners))
        || snapshot.bcd.values().any(|e| reversible_pending(&e.owners))
        || snapshot
            .file_moves
            .values()
            .any(|e| reversible_pending(&e.owners))
        || snapshot.appx.values().any(|e| {
            if e.is_provisioned {
                is_entry_pending(&e.owners, &restored)
            } else {
                reversible_pending(&e.owners)
            }
        })
        || snapshot
            .tcp
            .as_ref()
            .is_some_and(|e| reversible_pending(&e.owners))
        || snapshot.power.as_ref().is_some_and(|p| {
            let scheme_unrestored = (!p.scheme.is_empty() || !p.created_schemes.is_empty())
                && reversible_pending(&p.owners);
            scheme_unrestored || p.settings.values().any(|e| reversible_pending(&e.owners))
        })
}

fn pending_keys_for_snapshot(snap: &Snapshot) -> Vec<String> {
    snap.options
        .iter()
        .filter(|o| {
            !snap.restored_keys.contains(o)
                && (snap.version != 3 || snap.key_has_captured_entries(o))
        })
        .cloned()
        .collect()
}

fn pending_provisioned_owner_keys(snapshot: &Snapshot) -> HashSet<&str> {
    let restored: HashSet<&str> = snapshot.restored_keys.iter().map(String::as_str).collect();
    let mut keys = HashSet::new();
    let mut has_unowned_provisioned = false;

    for entry in snapshot.appx.values() {
        if entry.is_provisioned && is_entry_pending(&entry.owners, &restored) {
            if entry.owners.is_empty() {
                has_unowned_provisioned = true;
            } else {
                for owner in &entry.owners {
                    if !restored.contains(owner.as_str()) {
                        keys.insert(owner.as_str());
                    }
                }
            }
        }
    }

    if has_unowned_provisioned
        && snapshot.options.iter().any(|o| o == "provisioned_app")
        && !restored.contains("provisioned_app")
    {
        keys.insert("provisioned_app");
    }

    keys
}

fn has_only_irreversible_provisioned_pending(snapshot: &Snapshot) -> bool {
    if snapshot.status == "Restored" {
        return false;
    }

    let restored: HashSet<&str> = snapshot.restored_keys.iter().map(String::as_str).collect();
    let reversible_pending = |owners: &[String]| {
        if owners.is_empty() {
            !snapshot.ownerless_reversible_restored
        } else {
            is_entry_pending(owners, &restored)
        }
    };
    let mut has_pending_provisioned = false;
    let mut has_unowned_provisioned = false;
    let mut provisioned_owners: HashSet<&str> = HashSet::new();

    for entry in snapshot.appx.values() {
        if !is_entry_pending(&entry.owners, &restored) {
            continue;
        }
        if entry.is_provisioned {
            has_pending_provisioned = true;
            if entry.owners.is_empty() {
                has_unowned_provisioned = true;
            } else {
                for owner in &entry.owners {
                    if !restored.contains(owner.as_str()) {
                        provisioned_owners.insert(owner.as_str());
                    }
                }
            }
        } else if reversible_pending(&entry.owners) {
            return false;
        }
    }

    if !has_pending_provisioned {
        return false;
    }

    let has_pending_reversible = snapshot
        .registry
        .values()
        .any(|e| reversible_pending(&e.owners))
        || snapshot
            .services
            .values()
            .any(|e| reversible_pending(&e.owners))
        || snapshot.dns.values().any(|e| reversible_pending(&e.owners))
        || snapshot.doh.values().any(|e| reversible_pending(&e.owners))
        || snapshot.bcd.values().any(|e| reversible_pending(&e.owners))
        || snapshot
            .file_moves
            .values()
            .any(|e| reversible_pending(&e.owners))
        || snapshot
            .tcp
            .as_ref()
            .is_some_and(|e| reversible_pending(&e.owners))
        || snapshot.power.as_ref().is_some_and(|p| {
            ((!p.scheme.is_empty() || !p.created_schemes.is_empty())
                && reversible_pending(&p.owners))
                || p.settings.values().any(|s| reversible_pending(&s.owners))
        });

    if has_pending_reversible {
        return false;
    }

    snapshot
        .options
        .iter()
        .filter(|o| {
            !restored.contains(o.as_str())
                && (snapshot.version != 3 || snapshot.key_has_captured_entries(o))
        })
        .all(|o| {
            provisioned_owners.contains(o.as_str())
                || (has_unowned_provisioned && o == "provisioned_app")
        })
}

fn check_collection_overlaps<'a, T, I, FOwners, FMatch, FLabel>(
    entries: I,
    selected_keys: &HashSet<&str>,
    newer_filename: &str,
    owners: FOwners,
    pending_match: FMatch,
    label: FLabel,
) -> Result<()>
where
    T: 'a,
    I: IntoIterator<Item = &'a T>,
    FOwners: Fn(&T) -> &[String],
    FMatch: Fn(&T) -> bool,
    FLabel: Fn(&T) -> String,
{
    for entry in entries {
        if has_selected_owner(owners(entry), selected_keys) && pending_match(entry) {
            return Err(TweakError::Journal(format!(
                "Restore newer dependent options first: {} ({}).",
                newer_filename,
                label(entry)
            )));
        }
    }
    Ok(())
}

fn check_newer_snapshot_overlaps(
    snapshot: &Snapshot,
    newer_overlaps: &NewerSnapshotOverlapIndex,
    selected_keys: &HashSet<&str>,
    newer_filename: &str,
) -> Result<()> {
    // 1. Check registry overlaps
    check_collection_overlaps(
        snapshot.registry.values(),
        selected_keys,
        newer_filename,
        |entry| &entry.owners,
        |entry| {
            newer_overlaps
                .unrestored_registry
                .contains(&registry_entry_identity(entry))
        },
        |_| "Registry".to_string(),
    )?;

    // 2. Check service overlaps
    check_collection_overlaps(
        snapshot.services.values(),
        selected_keys,
        newer_filename,
        |entry| &entry.owners,
        |entry| {
            newer_overlaps
                .unrestored_services
                .contains(&entry.name.to_ascii_lowercase())
        },
        |entry| format!("Service {}", entry.name),
    )?;

    // 3. Check BCD overlaps
    check_collection_overlaps(
        snapshot.bcd.values(),
        selected_keys,
        newer_filename,
        |entry| &entry.owners,
        |entry| {
            newer_overlaps
                .unrestored_bcd
                .contains(&entry.name.to_ascii_lowercase())
        },
        |entry| format!("BCD {}", entry.name),
    )?;

    // 4. Check DNS overlaps
    // Check every pending record. Compare parsed GUIDs so equivalent GUID
    // spellings agree and distinct adapters never collide by alias alone.
    check_collection_overlaps(
        snapshot.dns.values(),
        selected_keys,
        newer_filename,
        |entry| &entry.owners,
        |entry| {
            if let Ok(guid) = Uuid::parse_str(entry.interface_guid.trim()) {
                newer_overlaps.unrestored_dns_guids.contains(&guid)
                    || newer_overlaps
                        .unrestored_dns_aliases_without_guid
                        .contains(&entry.interface_alias.to_ascii_lowercase())
            } else {
                newer_overlaps
                    .unrestored_dns_all_aliases
                    .contains(&entry.interface_alias.to_ascii_lowercase())
            }
        },
        |entry| format!("DNS {}", entry.interface_alias),
    )?;

    // 5. Check AppX overlaps
    check_collection_overlaps(
        snapshot.appx.values(),
        selected_keys,
        newer_filename,
        |entry| &entry.owners,
        |entry| {
            !entry.is_provisioned
                && newer_overlaps
                    .unrestored_appx
                    .contains(&entry.package_name.to_ascii_lowercase())
        },
        |entry| format!("AppX {}", entry.package_name),
    )?;

    // 6. Check TCP global settings overlaps
    if newer_overlaps.has_unrestored_tcp {
        if let Some(tcp_entry) = &snapshot.tcp {
            if has_selected_owner(&tcp_entry.owners, selected_keys) {
                return Err(TweakError::Journal(format!(
                    "Restore newer dependent options first: {} (TCP Global Settings).",
                    newer_filename
                )));
            }
        }
    }

    // 7. Check Power overlaps
    if newer_overlaps.has_unrestored_power {
        if let Some(power_snap) = &snapshot.power {
            let has_selected = ((!power_snap.scheme.is_empty()
                || !power_snap.created_schemes.is_empty())
                && has_selected_owner(&power_snap.owners, selected_keys))
                || power_snap
                    .settings
                    .values()
                    .any(|s| has_selected_owner(&s.owners, selected_keys));
            if has_selected {
                return Err(TweakError::Journal(format!(
                    "Restore newer dependent options first: {} (Power policy changes).",
                    newer_filename
                )));
            }
        }
    }

    // 8. Check DoH overlaps
    check_collection_overlaps(
        snapshot.doh.values(),
        selected_keys,
        newer_filename,
        |entry| &entry.owners,
        |entry| {
            newer_overlaps
                .unrestored_doh
                .contains(&entry.server_address.to_ascii_lowercase())
        },
        |entry| format!("DoH {}", entry.server_address),
    )?;

    // 9. Check FileMove overlaps
    check_collection_overlaps(
        snapshot.file_moves.values(),
        selected_keys,
        newer_filename,
        |entry| &entry.owners,
        |entry| {
            let entry_src = normalize_windows_path(&entry.source);
            let entry_dst = normalize_windows_path(&entry.destination);
            (!entry_src.is_empty()
                && newer_overlaps
                    .unrestored_file_move_paths
                    .contains(&entry_src))
                || (!entry_dst.is_empty()
                    && newer_overlaps
                        .unrestored_file_move_paths
                        .contains(&entry_dst))
        },
        |entry| format!("FileMove {}", entry.source),
    )?;

    Ok(())
}

impl<'a> Drop for RestoreFlagGuard<'a> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct JournalLock {
    #[allow(dead_code)]
    file: Option<fs::File>,
}

impl JournalLock {
    pub fn acquire(dir: &Path) -> Result<Self> {
        let lock_path = dir.join(".journal.lock");
        if lock_path.ancestors().any(crate::cleaner::is_reparse_point) {
            return Err(TweakError::Safety(format!(
                "Journal path contains a reparse point: {lock_path:?}"
            )));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(&lock_path)
                .map_err(|e| {
                    TweakError::Journal(format!(
                        "Another tweak tool process is currently modifying settings (lock error on {}: {}). Please wait for it to finish.",
                        lock_path.display(),
                        e
                    ))
                })?;
            Ok(Self { file: Some(file) })
        }
        #[cfg(not(windows))]
        {
            Ok(Self { file: None })
        }
    }
}

pub(crate) struct ServiceRegistryBaseline {
    pub(crate) start: Option<(String, Value)>,
    pub(crate) delayed_auto_start: Option<(String, Value)>,
}

/// Drop guard that aborts an active journal snapshot transaction unless
/// disarmed after `Journal::complete_snapshot` succeeds.
#[must_use]
pub struct SnapshotAbortGuard<'a> {
    journal: &'a Journal,
    armed: bool,
}

impl<'a> SnapshotAbortGuard<'a> {
    pub fn new(journal: &'a Journal) -> Self {
        Self {
            journal,
            armed: true,
        }
    }

    pub fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SnapshotAbortGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.journal.abort_snapshot();
        }
    }
}

pub struct Journal {
    snapshot_dir: PathBuf,
    active_snapshot: Mutex<Option<ActiveSnapshot>>,
    baseline_pending: AtomicBool,
    snapshot_rewrite_count: AtomicUsize,
    wal_flush_count: AtomicUsize,
    active_lock: Mutex<Option<JournalLock>>,
    current_key: Mutex<Option<String>>,
    is_restoring: AtomicBool,
    dry_run: AtomicBool,
    dry_run_read_cache: Mutex<Option<Arc<Mutex<RegistryReadCache>>>>,
    recorded_diffs: Mutex<IndexMap<(String, String), crate::models::RegistryDiffItem>>,
    applied_tcp_params: Mutex<HashMap<String, String>>,
    tweak_verified_reg_writes: std::sync::atomic::AtomicUsize,
    tweak_other_writes: std::sync::atomic::AtomicUsize,
}

impl Default for Journal {
    fn default() -> Self {
        Self::new(None).unwrap_or_else(|_| Self::at_directory(Self::default_dir(), false))
    }
}

impl Journal {
    pub fn default_dir() -> PathBuf {
        crate::snapshot_security::default_backup_dir()
    }

    pub fn new(custom_dir: Option<PathBuf>) -> Result<Self> {
        let dir = match custom_dir {
            Some(d) => d,
            None => Self::default_dir(),
        };

        if fs::symlink_metadata(&dir).is_ok() {
            let _guards = crate::snapshot_security::verify_directory_for_journal(&dir)?;
        } else {
            crate::snapshot_security::create_protected_dir_all(&dir)?;
            let _guards = crate::snapshot_security::verify_directory_for_journal(&dir)?;
        }
        Ok(Self::at_directory(dir, false))
    }

    fn at_directory(dir: PathBuf, dry_run: bool) -> Self {
        let dry_run_read_cache = if dry_run {
            Some(Arc::new(Mutex::new(RegistryReadCache::new())))
        } else {
            None
        };
        Self {
            snapshot_dir: dir,
            active_snapshot: Mutex::new(None),
            active_lock: Mutex::new(None),
            baseline_pending: AtomicBool::new(false),
            snapshot_rewrite_count: AtomicUsize::new(0),
            wal_flush_count: AtomicUsize::new(0),
            current_key: Mutex::new(None),
            is_restoring: AtomicBool::new(false),
            dry_run: AtomicBool::new(dry_run),
            dry_run_read_cache: Mutex::new(dry_run_read_cache),
            recorded_diffs: Mutex::new(IndexMap::new()),
            applied_tcp_params: Mutex::new(HashMap::new()),
            tweak_verified_reg_writes: std::sync::atomic::AtomicUsize::new(0),
            tweak_other_writes: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub(crate) fn reset_tweak_write_tracking(&self) {
        self.tweak_verified_reg_writes
            .store(0, std::sync::atomic::Ordering::Relaxed);
        self.tweak_other_writes
            .store(0, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn completed_only_verified_reg_writes(&self) -> bool {
        self.tweak_verified_reg_writes
            .load(std::sync::atomic::Ordering::Relaxed)
            > 0
            && self
                .tweak_other_writes
                .load(std::sync::atomic::Ordering::Relaxed)
                == 0
    }

    #[doc(hidden)]
    pub fn snapshot_rewrite_count(&self) -> usize {
        self.snapshot_rewrite_count.load(Ordering::Relaxed)
    }

    #[doc(hidden)]
    pub fn wal_flush_count(&self) -> usize {
        self.wal_flush_count.load(Ordering::Relaxed)
    }

    pub(crate) fn wal_path_for(snapshot_path: &Path) -> PathBuf {
        let mut os = snapshot_path.as_os_str().to_os_string();
        os.push(".wal");
        PathBuf::from(os)
    }

    fn ensure_not_reparse_point(path: &Path, action: &str) -> Result<()> {
        if crate::cleaner::is_reparse_point(path) {
            return Err(TweakError::Safety(format!(
                "Refusing to {action} WAL reparse point or symlink: {:?}",
                path
            )));
        }
        Ok(())
    }

    fn remove_wal_if_exists(wal_path: &Path) -> Result<()> {
        Self::ensure_not_reparse_point(wal_path, "delete")?;
        match fs::remove_file(wal_path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(TweakError::Io(e)),
        }
    }

    /// Creates a journal for previews without creating a backup directory.
    pub fn new_dry_run() -> Self {
        Self::at_directory(std::env::temp_dir().join("WindowsTweakTool_DryRun"), true)
    }

    /// Creates a dry-run journal sharing an existing scan-scoped `RegistryReadCache`
    /// without invoking `std::env::temp_dir()`.
    pub(crate) fn new_dry_run_with_cache(cache: Arc<Mutex<RegistryReadCache>>) -> Self {
        Self {
            snapshot_dir: PathBuf::new(),
            active_snapshot: Mutex::new(None),
            active_lock: Mutex::new(None),
            baseline_pending: AtomicBool::new(false),
            snapshot_rewrite_count: AtomicUsize::new(0),
            wal_flush_count: AtomicUsize::new(0),
            current_key: Mutex::new(None),
            is_restoring: AtomicBool::new(false),
            dry_run: AtomicBool::new(true),
            dry_run_read_cache: Mutex::new(Some(cache)),
            recorded_diffs: Mutex::new(IndexMap::new()),
            applied_tcp_params: Mutex::new(HashMap::new()),
            tweak_verified_reg_writes: std::sync::atomic::AtomicUsize::new(0),
            tweak_other_writes: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub fn set_dry_run(&self, dry_run: bool) {
        self.dry_run.store(dry_run, Ordering::Release);
        if !dry_run {
            *self
                .dry_run_read_cache
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = None;
        }
    }

    fn dry_run_get_raw(&self, path: &str, name: &str) -> Result<Option<(String, Value)>> {
        let cache = {
            let mut slot = self
                .dry_run_read_cache
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            Arc::clone(slot.get_or_insert_with(|| Arc::new(Mutex::new(RegistryReadCache::new()))))
        };
        let mut guard = cache.lock().unwrap_or_else(|p| p.into_inner());
        guard.get_raw(path, name)
    }

    pub fn is_dry_run(&self) -> bool {
        self.dry_run.load(Ordering::Acquire)
    }

    pub fn clear_recorded_diffs(&self) {
        self.recorded_diffs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    pub fn get_recorded_diffs(&self) -> Vec<crate::models::RegistryDiffItem> {
        self.recorded_diffs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect()
    }

    pub fn snapshot_dir(&self) -> &Path {
        &self.snapshot_dir
    }

    /// Scans `snapshot_*.json` files in this journal's directory in descending filename order
    /// (newest first). Corrupt or unreadable files are returned with `error: Some(...)` rather
    /// than aborting the scan.
    pub fn list_snapshots(&self) -> Result<Vec<SnapshotSummary>> {
        Self::list_snapshots_in_dir(&self.snapshot_dir)
    }

    /// Scans `snapshot_*.json` files in `dir` in descending filename order (newest first)
    /// without creating `dir` if it does not exist. Verifies and pins `dir` once per scan,
    /// opens each snapshot through that verified session, validates full JSON syntax within
    /// the 16 MiB cap, and parses only header fields when there is no WAL to verify.
    pub fn list_snapshots_in_dir(dir: &Path) -> Result<Vec<SnapshotSummary>> {
        if crate::cleaner::is_reparse_point(dir) {
            return Err(TweakError::Safety(format!(
                "Refusing to scan snapshot directory through reparse point or symlink: {:?}",
                dir
            )));
        }
        if !dir.exists() {
            return Ok(Vec::new());
        }

        let verified_dir = crate::snapshot_security::VerifiedJournalDir::open(dir)?;

        let mut files = Self::collect_rollback_snapshot_paths(
            fs::read_dir(dir)?.map(|entry| entry.map(|item| item.path())),
        )?;

        files.sort_by(|a, b| b.0.cmp(&a.0)); // Descending order (newest first)

        let mut summaries = Vec::with_capacity(files.len());
        for (filename, path) in files {
            match Self::read_snapshot_header_in_dir(&verified_dir, &path) {
                Ok(header) => {
                    summaries.push(SnapshotSummary {
                        filename,
                        path,
                        created_at: Some(header.created_at),
                        version: Some(header.version),
                        status: header.status,
                        options: header.options,
                        restored_keys: header.restored_keys,
                        pending_keys: header.pending_keys,
                        has_pending_ownerless: header.has_pending_ownerless,
                        error: None,
                    });
                }
                Err(e) => {
                    summaries.push(SnapshotSummary {
                        filename,
                        path,
                        created_at: None,
                        version: None,
                        status: "Corrupt".to_string(),
                        options: Vec::new(),
                        restored_keys: Vec::new(),
                        pending_keys: Vec::new(),
                        has_pending_ownerless: false,
                        error: Some(e.to_string()),
                    });
                }
            }
        }

        Ok(summaries)
    }

    pub fn set_current_key(&self, key: Option<String>) {
        let mut cur = self.current_key.lock().unwrap_or_else(|p| p.into_inner());
        *cur = key;
    }

    pub fn is_active(&self) -> bool {
        self.active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }

    pub fn active_snapshot_path(&self) -> Option<PathBuf> {
        self.active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|state| state.path.clone())
    }

    pub fn start_snapshot(&self, options: &[String]) -> Result<PathBuf> {
        if self.is_dry_run() {
            return Ok(self.snapshot_dir.join("dry_run_preview.json"));
        }

        let mut active = self
            .active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if active.is_some() {
            return Err(TweakError::Journal(
                "A configuration transaction is already active.".to_string(),
            ));
        }

        let _dir_guards =
            crate::snapshot_security::verify_directory_for_journal(&self.snapshot_dir)?;
        let lock = JournalLock::acquire(&self.snapshot_dir)?;

        let now = chrono::Local::now();
        let stamp = format!(
            "{}_{}",
            now.format("%Y%m%d_%H%M%S_%3f"),
            Uuid::new_v4().simple()
        );
        let path = self.snapshot_dir.join(format!("snapshot_{}.json", stamp));
        let wal_path = Self::wal_path_for(&path);
        Self::ensure_not_reparse_point(&wal_path, "create")?;

        let snapshot = Snapshot {
            options: options.to_vec(),
            ..Default::default()
        };

        // Write initial InProgress snapshot to disk atomically while `_dir_guards` pins `snapshot_dir`.
        let base_snapshot_bytes = self.write_snapshot_to_disk_verified(&path, &snapshot)?;

        let wal_file = match crate::snapshot_security::create_protected_wal_file(&wal_path) {
            Ok(file) => file,
            Err(e) => {
                let _ = fs::remove_file(&path);
                return Err(e);
            }
        };

        self.baseline_pending.store(false, Ordering::Relaxed);
        self.applied_tcp_params
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        *self.active_lock.lock().unwrap_or_else(|p| p.into_inner()) = Some(lock);
        *active = Some(ActiveSnapshot {
            path: path.clone(),
            snapshot,
            wal_path,
            wal_file,
            wal_synced_len: 0,
            wal_failed: false,
            provisioned_journal_failed: false,
            pending_wal_records: Vec::new(),
            wal_encode_buf: Vec::new(),
            base_snapshot_bytes,
        });
        Ok(path)
    }

    // Trim any skipped suffix on failure and keep only option keys that actually own
    // at least one captured baseline entry. Returns `(failed_automatic, zero_baseline_applied)`.
    pub(crate) fn finish_batch_selection(
        &self,
        applied: usize,
        failed: Option<&str>,
    ) -> (bool, Vec<String>) {
        let mut active = self
            .active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let Some(state) = active.as_mut() else {
            return (false, Vec::new());
        };
        let s = &mut state.snapshot;
        let failed_captured = failed.is_some_and(|key| s.key_has_captured_entries(key));
        let failed_automatic = failed.is_some_and(|key| s.key_has_automatic_rollback_entries(key));
        if failed.is_some() {
            s.options.truncate(applied + usize::from(failed_captured));
        }
        let applied_end = applied.min(s.options.len());
        let zero_baseline_applied: Vec<String> = s.options[..applied_end]
            .iter()
            .filter(|k| !s.key_has_captured_entries(k))
            .cloned()
            .collect();
        let retained: Vec<String> = s
            .options
            .iter()
            .filter(|k| s.key_has_captured_entries(k))
            .cloned()
            .collect();
        s.options = retained;
        (failed_automatic, zero_baseline_applied)
    }

    pub fn complete_snapshot(&self, status: &str, notes: &[String]) -> Result<()> {
        if self.is_dry_run() {
            return Ok(());
        }
        let mut active = self
            .active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(state) = active.as_mut() {
            if state.provisioned_journal_failed {
                return Err(TweakError::Journal(
                    "Cannot complete a snapshot after provisioned-package journal persistence failed."
                        .to_string(),
                ));
            }
            if state.wal_failed {
                return Err(TweakError::Journal(
                    "Cannot complete a snapshot after a WAL error; the durable log remains available for recovery."
                        .to_string(),
                ));
            }
            let prev_status = std::mem::replace(&mut state.snapshot.status, status.to_string());
            let prev_notes_len = state.snapshot.notes.len();
            state.snapshot.notes.extend_from_slice(notes);
            if let Err(e) = self.write_snapshot_to_disk(&state.path, &state.snapshot) {
                state.snapshot.status = prev_status;
                state.snapshot.notes.truncate(prev_notes_len);
                return Err(e);
            }

            let finished = active.take().unwrap();
            let wal_path = finished.wal_path;
            drop(finished.wal_file);
            self.baseline_pending.store(false, Ordering::Relaxed);
            self.applied_tcp_params
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
            let remove_res = Self::remove_wal_if_exists(&wal_path);
            self.active_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            remove_res?;
        }
        Ok(())
    }

    pub fn abort_snapshot(&self) {
        if self.is_dry_run() {
            self.set_current_key(None);
            return;
        }
        let mut active = self
            .active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(finished) = active.take() {
            drop(finished.wal_file);
            *self.current_key.lock().unwrap_or_else(|p| p.into_inner()) = None;
            self.baseline_pending
                .store(false, std::sync::atomic::Ordering::Relaxed);
            self.applied_tcp_params
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
            self.active_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
        }
    }

    fn should_skip_capture(&self) -> bool {
        self.is_restoring.load(Ordering::Acquire) || self.is_dry_run()
    }

    fn with_active_snapshot_mut<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Snapshot, Option<&str>) -> Result<(Vec<WalRecord>, T)>,
    {
        let mut active_lock = self
            .active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let active_state = active_lock.as_mut().ok_or_else(|| {
            TweakError::Journal(
                "A saved configuration transaction is required before changing settings."
                    .to_string(),
            )
        })?;

        let current_key_val = self
            .current_key
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();

        let (records, result) = f(&mut active_state.snapshot, current_key_val.as_deref())?;
        self.persist_wal_records(active_state, records)?;
        Ok(result)
    }

    fn record_dry_run_set_reg(
        &self,
        path: &str,
        name: &str,
        value: &Value,
        kind: &str,
    ) -> Result<()> {
        let cur_opt = self.dry_run_get_raw(path, name)?;
        let (current_value, will_change) = match cur_opt {
            Some((cur_kind, cur_val)) => {
                let equiv = Self::values_equivalent(&cur_kind, kind, &cur_val, value);
                (Some(cur_val), !equiv)
            }
            None => (None, true),
        };

        let tweak_key = self
            .current_key
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .unwrap_or_default();

        let diff = crate::models::RegistryDiffItem {
            tweak_key,
            path: path.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            current_value,
            proposed_value: value.clone(),
            will_change,
        };

        let target_id = crate::models::registry_value_identity(path, name);
        let mut diffs = self
            .recorded_diffs
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(existing) = diffs.get_mut(&target_id) {
            existing.path = diff.path;
            existing.name = diff.name;
            existing.kind = diff.kind;
            existing.proposed_value = diff.proposed_value;
            existing.will_change = diff.will_change;
            existing.tweak_key = diff.tweak_key;
        } else {
            diffs.insert(target_id, diff);
        }
        Ok(())
    }

    pub fn save_registry_original_state(&self, path: &str, name: &str) -> Result<()> {
        self.save_registry_original_state_with(path, name, reg_get_raw_with_key_status)
    }

    fn save_registry_original_state_with<F>(
        &self,
        path: &str,
        name: &str,
        read_baseline: F,
    ) -> Result<()>
    where
        F: FnOnce(&str, &str) -> Result<(bool, Option<(crate::registry::RegValueKind, Value)>)>,
    {
        if self.should_skip_capture() {
            return Ok(());
        }

        let id = canonical_registry_id(path, name);

        {
            let mut active_lock = self
                .active_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let active_state = active_lock.as_mut().ok_or_else(|| {
                TweakError::Journal(
                    "A saved configuration transaction is required before changing settings."
                        .to_string(),
                )
            })?;

            if let Some(entry) = active_state.snapshot.registry.get_mut(&id) {
                let current_key_val = self
                    .current_key
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let record = if add_owner(&mut entry.owners, current_key_val.as_deref()) {
                    vec![WalRecord::AddRegistryOwner {
                        path: entry.path.clone(),
                        name: entry.name.clone(),
                        owner: current_key_val.unwrap(),
                    }]
                } else {
                    Vec::new()
                };
                return self.persist_wal_records(active_state, record);
            }
        }

        // Probe Windows Registry without holding `active_snapshot`.
        let (key_existed, raw_opt) = read_baseline(path, name)?;
        let (exists, kind, value) = match raw_opt {
            Some((k, v)) => {
                crate::registry::encode_reg_value(path, name, &v, &k)?;
                (true, Some(k), Some(v))
            }
            None => (false, None, None),
        };

        self.with_active_snapshot_mut(|snapshot, current_key| {
            let record = if let Some(entry) = snapshot.registry.get_mut(&id) {
                if add_owner(&mut entry.owners, current_key) {
                    Some(WalRecord::AddRegistryOwner {
                        path: entry.path.clone(),
                        name: entry.name.clone(),
                        owner: current_key.unwrap().to_string(),
                    })
                } else {
                    None
                }
            } else {
                let entry = RegistrySnapshotEntry {
                    path: path.to_string(),
                    name: name.to_string(),
                    key_existed,
                    exists,
                    kind,
                    value,
                    owners: initial_owners(current_key),
                };
                snapshot.registry.insert(id.clone(), entry.clone());
                Some(WalRecord::Registry { id, entry })
            };

            Ok((record.into_iter().collect(), ()))
        })
    }

    /// Applies writes in order, capturing each target immediately before attempting its write.
    pub fn set_reg_batch(&self, entries: &[(&str, &str, Value, &str)]) -> Result<()> {
        apply_batch_in_order(entries, |(path, name, value, kind)| {
            self.set_reg(path, name, value, kind)
        })
    }

    pub fn record_file_move(&self, source: &str, destination: &str) -> Result<()> {
        if self.should_skip_capture() {
            return Ok(());
        }
        self.tweak_other_writes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        self.with_active_snapshot_mut(|snapshot, current_key| {
            let record = record_file_move_in_snapshot(snapshot, source, destination, current_key);
            Ok((record.into_iter().collect(), ()))
        })
    }

    pub fn set_reg(&self, path: &str, name: &str, value: &Value, kind: &str) -> Result<()> {
        if self.is_dry_run() {
            self.record_dry_run_set_reg(path, name, value, kind)?;
            return Ok(());
        }

        self.save_registry_original_state(path, name)?;
        reg_set_raw(path, name, value, kind)?;
        self.tweak_verified_reg_writes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    pub fn remove_reg_value(&self, path: &str, name: &str) -> Result<()> {
        if self.is_dry_run() {
            let target_id = crate::models::registry_value_identity(path, name);
            let existing_current = self
                .recorded_diffs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&target_id)
                .map(|existing| existing.current_value.clone());
            let current_value = match existing_current {
                Some(cached_val) => cached_val,
                None => self.dry_run_get_raw(path, name)?.map(|(_, v)| v),
            };
            let will_change = current_value.is_some();
            let tweak_key = self
                .current_key
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
                .unwrap_or_default();

            let diff = crate::models::RegistryDiffItem {
                tweak_key,
                path: path.to_string(),
                name: name.to_string(),
                kind: "DeleteValue".to_string(),
                current_value,
                proposed_value: Value::Null,
                will_change,
            };

            let mut diffs = self
                .recorded_diffs
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if let Some(existing) = diffs.get_mut(&target_id) {
                existing.path = diff.path;
                existing.name = diff.name;
                existing.kind = diff.kind;
                existing.proposed_value = diff.proposed_value;
                existing.will_change = diff.will_change;
                existing.tweak_key = diff.tweak_key;
            } else {
                diffs.insert(target_id, diff);
            }
            return Ok(());
        }

        self.save_registry_original_state(path, name)?;
        self.tweak_other_writes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        reg_remove_value(path, name)
    }

    fn values_equivalent(cur_kind: &str, prop_kind: &str, cur: &Value, prop: &Value) -> bool {
        crate::registry::reg_values_equivalent(cur_kind, prop_kind, cur, prop)
    }

    fn probe_service_baseline(
        name: &str,
        baseline: Option<ServiceRegistryBaseline>,
        scm: Option<&crate::services::ServiceManager>,
        svc_handle: Option<&crate::services::ScHandle>,
    ) -> Result<ServiceSnapshotEntry> {
        let reg_path = format!("HKLM:\\SYSTEM\\CurrentControlSet\\Services\\{}", name);
        let (exists, start_value, delayed) = match baseline {
            Some(b) => (true, b.start, b.delayed_auto_start),
            None => match OwnedRegKey::open_read(&reg_path)? {
                None => (false, None, None),
                Some(reg_key) => (
                    true,
                    reg_key.query_value(&reg_path, "Start")?,
                    reg_key.query_value(&reg_path, "DelayedAutoStart")?,
                ),
            },
        };
        if !exists {
            return Ok(ServiceSnapshotEntry {
                name: name.to_string(),
                start_mode: "Unknown".to_string(),
                status: "NotFound".to_string(),
                has_delayed_auto_start: false,
                delayed_auto_start: 0,
                owners: Vec::new(),
            });
        }
        let dword = |field: &str, value: Option<(String, Value)>| -> Result<u32> {
            value
                .filter(|(kind, _)| kind == "DWord")
                .and_then(|(_, val)| val.as_u64())
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| {
                    TweakError::Service(format!("Missing or invalid {name} {field} baseline"))
                })
        };
        let start_mode = dword("Start", start_value)?.to_string();
        if Self::parse_allowed_service_startup_mode(&start_mode, "").is_none() {
            return Err(TweakError::Service(format!(
                "Unsupported startup mode {start_mode} for {name}"
            )));
        }
        let has_delayed = delayed.is_some();
        let delayed_val = if has_delayed {
            dword("DelayedAutoStart", delayed)?
        } else {
            0
        };
        let runtime_status = if let Some(handle) = svc_handle {
            crate::services::query_service_status_handle(handle.raw(), name)?
        } else if let Some(mgr) = scm {
            mgr.query_status(name)?
        } else {
            crate::services::query_service_status(name)?
        };
        crate::services::service_was_running(name, &runtime_status)?;

        Ok(ServiceSnapshotEntry {
            name: name.to_string(),
            start_mode,
            status: runtime_status,
            has_delayed_auto_start: has_delayed,
            delayed_auto_start: delayed_val,
            owners: Vec::new(),
        })
    }

    pub(crate) fn save_service_original_state_with_context(
        &self,
        name: &str,
        baseline: Option<ServiceRegistryBaseline>,
        scm: Option<&crate::services::ServiceManager>,
        svc_handle: Option<&crate::services::ScHandle>,
    ) -> Result<()> {
        crate::services::validate_service_write_target(name)?;
        if self.should_skip_capture() {
            return Ok(());
        }

        {
            let mut active_lock = self
                .active_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let active_state = active_lock.as_mut().ok_or_else(|| {
                TweakError::Journal(
                    "A saved configuration transaction is required before changing settings."
                        .to_string(),
                )
            })?;

            if let Some(entry) = active_state.snapshot.find_service_entry_mut(name) {
                let current_key_val = self
                    .current_key
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let record = if add_owner(&mut entry.owners, current_key_val.as_deref()) {
                    vec![WalRecord::AddServiceOwner {
                        name: name.to_string(),
                        owner: current_key_val.unwrap(),
                    }]
                } else {
                    Vec::new()
                };
                return self.persist_wal_records(active_state, record);
            }
        }

        // Probe service registry and SCM outside `active_snapshot`.
        let mut probed = Self::probe_service_baseline(name, baseline, scm, svc_handle)?;

        self.with_active_snapshot_mut(|snapshot, current_key| {
            let record = if let Some(entry) = snapshot.find_service_entry_mut(name) {
                if add_owner(&mut entry.owners, current_key) {
                    Some(WalRecord::AddServiceOwner {
                        name: name.to_string(),
                        owner: current_key.unwrap().to_string(),
                    })
                } else {
                    None
                }
            } else {
                probed.owners = initial_owners(current_key);
                let key = name.to_string();
                snapshot.services.insert(key.clone(), probed.clone());
                Some(WalRecord::Service { key, entry: probed })
            };

            Ok((record.into_iter().collect(), ()))
        })
    }

    pub fn save_service_original_state(&self, name: &str) -> Result<()> {
        self.save_service_original_state_with_context(name, None, None, None)
    }

    pub(crate) fn set_service_startup_with_scm(
        &self,
        name: &str,
        startup_type: u32,
        scm: &crate::services::ServiceManager,
        baseline: Option<ServiceRegistryBaseline>,
    ) -> Result<()> {
        crate::services::validate_service_write_target(name)?;
        if !matches!(startup_type, 2..=4) {
            return Err(TweakError::Safety(format!(
                "Invalid service startup type {} for '{}' (expected 2=Auto, 3=Manual, or 4=Disabled)",
                startup_type, name
            )));
        }
        if self.is_dry_run() {
            return Ok(());
        }
        self.save_service_original_state_with_context(name, baseline, Some(scm), None)?;
        scm.set_startup(name, startup_type)?;
        self.tweak_other_writes.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    pub fn set_service_startup(&self, name: &str, startup_type: u32) -> Result<()> {
        crate::services::validate_service_write_target(name)?;
        if !matches!(startup_type, 2..=4) {
            return Err(TweakError::Safety(format!(
                "Invalid service startup type {} for '{}' (expected 2=Auto, 3=Manual, or 4=Disabled)",
                startup_type, name
            )));
        }
        if self.is_dry_run() {
            return Ok(());
        }
        let scm = crate::services::ServiceManager::open_connect()
            .map_err(|error| crate::services::classify_service_open_error(name, error))?;
        self.set_service_startup_with_scm(name, startup_type, &scm, None)
    }

    fn capture_power_settings_batch(&self, pairs: &[(&str, &str)]) -> Result<String> {
        let key_ids: Vec<String> = pairs
            .iter()
            .map(|(subgroup, setting)| format!("{}/{}", subgroup, setting).to_ascii_lowercase())
            .collect();

        let (existing_scheme, missing): (Option<String>, Vec<(usize, &str, &str)>) = {
            let mut active_lock = self
                .active_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let active_state = active_lock.as_mut().ok_or_else(|| {
                TweakError::Journal(
                    "A saved configuration transaction is required before changing settings."
                        .to_string(),
                )
            })?;

            let mut missing = Vec::new();
            let mut seen_missing: HashSet<&str> = HashSet::new();
            for (idx, (subgroup, setting)) in pairs.iter().enumerate() {
                let key_id = key_ids[idx].as_str();
                let present = active_state
                    .snapshot
                    .power
                    .as_ref()
                    .is_some_and(|p| p.settings.contains_key(key_id));
                if !present && seen_missing.insert(key_id) {
                    missing.push((idx, *subgroup, *setting));
                }
            }

            if let Some(power_snap) = active_state.snapshot.power.as_mut() {
                if missing.is_empty() {
                    let current_key_val = self
                        .current_key
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone();
                    let current_key = current_key_val.as_deref();
                    let mut records = Vec::new();
                    if add_owner(&mut power_snap.owners, current_key) {
                        records.push(WalRecord::AddPowerOwner {
                            owner: current_key.unwrap().to_string(),
                        });
                    }
                    for key_id in &key_ids {
                        if let Some(entry) = power_snap.settings.get_mut(key_id) {
                            if add_owner(&mut entry.owners, current_key) {
                                records.push(WalRecord::AddPowerSettingOwner {
                                    key: key_id.clone(),
                                    owner: current_key.unwrap().to_string(),
                                });
                            }
                        }
                    }
                    let scheme = power_snap.scheme.clone();
                    self.persist_wal_records(active_state, records)?;
                    return Ok(scheme);
                }
                let scheme = (!power_snap.scheme.is_empty()).then(|| power_snap.scheme.clone());
                (scheme, missing)
            } else {
                (None, missing)
            }
        };

        // Probe active power scheme and missing settings outside `active_snapshot`.
        let active_scheme = match existing_scheme {
            Some(s) => s,
            None => crate::power::get_active_power_scheme()?,
        };

        let mut probed: HashMap<usize, crate::models::PowerSettingEntry> =
            HashMap::with_capacity(missing.len());
        for (idx, subgroup, setting) in missing {
            let (ac, dc) =
                crate::power::get_power_setting_value(&active_scheme, subgroup, setting)?;
            if ac.is_none() {
                return Err(TweakError::Power(format!(
                    "Cannot change {setting} without its original AC value"
                )));
            }
            probed.insert(
                idx,
                crate::models::PowerSettingEntry {
                    scheme_guid: active_scheme.clone(),
                    subgroup_guid: subgroup.to_string(),
                    setting_guid: setting.to_string(),
                    ac_value_index: ac,
                    dc_value_index: dc,
                    exists: ac.is_some() || dc.is_some(),
                    owners: Vec::new(),
                },
            );
        }

        // Commit power init, owner updates, and all probed settings in one WAL flush.
        self.with_active_snapshot_mut(|snapshot, current_key| {
            let mut records = Vec::new();
            let power_snap = match snapshot.power {
                Some(ref mut power) => power,
                None => {
                    records.push(WalRecord::PowerInit {
                        scheme: active_scheme.clone(),
                    });
                    snapshot.power.insert(crate::models::PowerSnapshot {
                        scheme: active_scheme.clone(),
                        owners: vec![],
                        created_schemes: vec![],
                        settings: IndexMap::new(),
                    })
                }
            };

            if add_owner(&mut power_snap.owners, current_key) {
                records.push(WalRecord::AddPowerOwner {
                    owner: current_key.unwrap().to_string(),
                });
            }

            for (idx, key_id) in key_ids.iter().enumerate() {
                if let Some(entry) = power_snap.settings.get_mut(key_id) {
                    if add_owner(&mut entry.owners, current_key) {
                        records.push(WalRecord::AddPowerSettingOwner {
                            key: key_id.clone(),
                            owner: current_key.unwrap().to_string(),
                        });
                    }
                } else if let Some(mut entry) = probed.remove(&idx) {
                    entry.owners = initial_owners(current_key);
                    power_snap.settings.insert(key_id.clone(), entry.clone());
                    records.push(WalRecord::PowerSetting {
                        key: key_id.clone(),
                        entry,
                    });
                }
            }

            let scheme = power_snap.scheme.clone();
            Ok((records, scheme))
        })
    }

    fn capture_power_setting(&self, subgroup: &str, setting: &str) -> Result<String> {
        self.capture_power_settings_batch(&[(subgroup, setting)])
    }

    pub fn set_power_setting(&self, subgroup: &str, setting: &str, value: u32) -> Result<()> {
        if self.is_dry_run() {
            return Ok(());
        }
        self.tweak_other_writes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let scheme = self.capture_power_setting(subgroup, setting)?;
        crate::power::set_scheme_values(&scheme, &[(subgroup, setting, value)])
    }

    /// Applies power values in order, capturing each target before the corresponding write.
    pub fn set_power_settings_batch(&self, settings: &[(&str, &str, u32)]) -> Result<()> {
        apply_batch_in_order(settings, |&(subgroup, setting, value)| {
            self.set_power_setting(subgroup, setting, value)
        })
    }

    pub fn save_bcd_original_state(&self, name: &str) -> Result<()> {
        if self.should_skip_capture() {
            return Ok(());
        }
        if !crate::is_valid_bcd_element(name) {
            return Err(TweakError::Safety(format!(
                "Invalid or disallowed BCD element name: {:?}",
                name
            )));
        }

        {
            let mut active_lock = self
                .active_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let active_state = active_lock.as_mut().ok_or_else(|| {
                TweakError::Journal(
                    "A saved configuration transaction is required before changing settings."
                        .to_string(),
                )
            })?;

            if let Some(entry) = active_state.snapshot.find_bcd_entry_mut(name) {
                let current_key_val = self
                    .current_key
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let record = if add_owner(&mut entry.owners, current_key_val.as_deref()) {
                    vec![WalRecord::AddBcdOwner {
                        name: name.to_string(),
                        owner: current_key_val.unwrap(),
                    }]
                } else {
                    Vec::new()
                };
                return self.persist_wal_records(active_state, record);
            }
        }

        // Query BCD state outside `active_snapshot`.
        let parsed = crate::bcd::query_bcd_value(name)?;
        let exists = parsed.is_some();
        let value = match parsed.filter(|v| !v.is_empty()) {
            None => None,
            Some(raw) => match crate::bcd::normalize_bcd_boolean(&raw) {
                Some(canonical) => Some(canonical.to_string()),
                None => {
                    // Refuse to record any non-canonical value that could not be passed
                    // back to `bcdedit /set` on rollback.
                    return Err(TweakError::Bcd(format!(
                        "Cannot record the current value of BCD element {name} ('{raw}'); \
                         refusing to change it because it could not be restored"
                    )));
                }
            },
        };

        self.with_active_snapshot_mut(|snapshot, current_key| {
            let record = if let Some(entry) = snapshot.find_bcd_entry_mut(name) {
                if add_owner(&mut entry.owners, current_key) {
                    Some(WalRecord::AddBcdOwner {
                        name: name.to_string(),
                        owner: current_key.unwrap().to_string(),
                    })
                } else {
                    None
                }
            } else {
                let entry = BcdSnapshotEntry {
                    name: name.to_string(),
                    exists,
                    value,
                    owners: initial_owners(current_key),
                };

                let key = name.to_string();
                snapshot.bcd.insert(key.clone(), entry.clone());
                Some(WalRecord::Bcd { key, entry })
            };

            Ok((record.into_iter().collect(), ()))
        })
    }

    pub fn set_bcd(&self, name: &str, value: &str) -> Result<()> {
        if self.is_dry_run() {
            return Ok(());
        }
        if !crate::is_valid_bcd_element(name) {
            return Err(TweakError::Safety(format!(
                "Invalid or disallowed BCD element name: {:?}",
                name
            )));
        }
        if !crate::is_valid_bcd_setting(name, value) {
            return Err(TweakError::Safety(format!(
                "Invalid BCD element value for '{}': '{}'",
                name, value
            )));
        }
        self.tweak_other_writes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.save_bcd_original_state(name)?;
        crate::bcd::set_bcd_value(name, value)
    }

    pub fn save_tcp_global_original_state(&self) -> Result<()> {
        if self.should_skip_capture() {
            return Ok(());
        }

        {
            let mut active_lock = self
                .active_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let active_state = active_lock.as_mut().ok_or_else(|| {
                TweakError::Journal(
                    "A saved configuration transaction is required before changing settings."
                        .to_string(),
                )
            })?;

            if let Some(entry) = active_state.snapshot.tcp.as_mut() {
                let current_key_val = self
                    .current_key
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let record = if add_owner(&mut entry.owners, current_key_val.as_deref()) {
                    vec![WalRecord::AddTcpOwner {
                        owner: current_key_val.unwrap(),
                    }]
                } else {
                    Vec::new()
                };
                return self.persist_wal_records(active_state, record);
            }
        }

        // Query TCP global settings (netsh subprocess) outside `active_snapshot`.
        let settings = crate::network::query_tcp_global_settings();

        self.with_active_snapshot_mut(|snapshot, current_key| {
            let record = if let Some(entry) = snapshot.tcp.as_mut() {
                if add_owner(&mut entry.owners, current_key) {
                    Some(WalRecord::AddTcpOwner {
                        owner: current_key.unwrap().to_string(),
                    })
                } else {
                    None
                }
            } else {
                let entry = crate::models::TcpGlobalSnapshotEntry {
                    autotuninglevel: settings.autotuninglevel,
                    ecncapability: settings.ecncapability,
                    rss: settings.rss,
                    congestionprovider: settings.congestionprovider,
                    owners: initial_owners(current_key),
                };

                snapshot.tcp = Some(entry.clone());
                Some(WalRecord::Tcp { entry })
            };

            Ok((record.into_iter().collect(), ()))
        })
    }

    /// Returns only the `(param, value)` pairs not yet applied with the same value in the active transaction.
    pub(crate) fn filter_pending_tcp_params<'a>(
        &self,
        params: &[(&'a str, &'a str)],
    ) -> Vec<(&'a str, &'a str)> {
        let applied = self
            .applied_tcp_params
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        params
            .iter()
            .copied()
            .filter(|(k, v)| applied.get(*k).map(String::as_str) != Some(*v))
            .collect()
    }

    /// Records TCP parameters as applied within the active transaction.
    pub(crate) fn record_applied_tcp_params(&self, params: &[(&str, &str)]) {
        if !params.is_empty() {
            self.tweak_other_writes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let mut applied = self
            .applied_tcp_params
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        for (k, v) in params {
            applied.insert((*k).to_string(), (*v).to_string());
        }
    }

    pub fn save_dns_original_state(&self, interface_alias: &str) -> Result<()> {
        if self.should_skip_capture() {
            return Ok(());
        }
        self.capture_dns_state(
            interface_alias,
            crate::network::adapter_guid(interface_alias)?,
        )
    }

    pub(crate) fn capture_dns_state(&self, interface_alias: &str, guid: uuid::Uuid) -> Result<()> {
        {
            let mut active_lock = self
                .active_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let active_state = active_lock.as_mut().ok_or_else(|| {
                TweakError::Journal(
                    "A saved configuration transaction is required before changing settings."
                        .to_string(),
                )
            })?;

            if let Some(entry) = active_state.snapshot.find_dns_entry_mut(interface_alias) {
                if entry.interface_guid != guid.to_string() {
                    return Err(TweakError::Network(format!(
                        "Adapter identity changed for {interface_alias}"
                    )));
                }
                let current_key_val = self
                    .current_key
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let record = if add_owner(&mut entry.owners, current_key_val.as_deref()) {
                    vec![WalRecord::AddDnsOwner {
                        interface_alias: interface_alias.to_string(),
                        owner: current_key_val.unwrap(),
                    }]
                } else {
                    Vec::new()
                };
                return self.persist_wal_records(active_state, record);
            }
        }

        // Probe DNS registry configuration outside `active_snapshot`.
        let reg_path = crate::network::ipv4_interface_reg_path(guid);
        let (exists, configured) = reg_get_raw_with_key_status(&reg_path, "NameServer")?;
        if !exists {
            return Err(TweakError::Network(format!(
                "No IPv4 configuration for adapter {guid}"
            )));
        }
        let server_addresses = crate::network::configured_ipv4_servers(configured)?;

        self.with_active_snapshot_mut(|snapshot, current_key| {
            let record = if let Some(entry) = snapshot.find_dns_entry_mut(interface_alias) {
                if entry.interface_guid != guid.to_string() {
                    return Err(TweakError::Network(format!(
                        "Adapter identity changed for {interface_alias}"
                    )));
                }
                if add_owner(&mut entry.owners, current_key) {
                    Some(WalRecord::AddDnsOwner {
                        interface_alias: interface_alias.to_string(),
                        owner: current_key.unwrap().to_string(),
                    })
                } else {
                    None
                }
            } else {
                let entry = crate::models::DnsSnapshotEntry {
                    interface_alias: interface_alias.to_string(),
                    interface_guid: guid.to_string(),
                    address_family: "IPv4".into(),
                    automatic: server_addresses.is_empty(),
                    server_addresses,
                    owners: initial_owners(current_key),
                };

                let key = interface_alias.to_string();
                snapshot.dns.insert(key.clone(), entry.clone());
                Some(WalRecord::Dns { key, entry })
            };

            Ok((record.into_iter().collect(), ()))
        })
    }

    pub fn save_appx_original_state(
        &self,
        package_name: &str,
        package_family: &str,
        is_provisioned: bool,
        manifest_path: Option<String>,
    ) -> Result<()> {
        if self.should_skip_capture() {
            return Ok(());
        }

        self.with_active_snapshot_mut(|snapshot, current_key| {
            let record = if let Some(entry) = snapshot.find_appx_entry_mut(package_name) {
                if add_owner(&mut entry.owners, current_key) {
                    Some(WalRecord::AddAppxOwner {
                        package_name: package_name.to_string(),
                        owner: current_key.unwrap().to_string(),
                    })
                } else {
                    None
                }
            } else {
                let entry = crate::models::AppxSnapshotEntry {
                    package_name: package_name.to_string(),
                    package_family_name: package_family.to_string(),
                    is_provisioned,
                    manifest_path,
                    owners: initial_owners(current_key),
                };

                let key = package_name.to_string();
                snapshot.appx.insert(key.clone(), entry.clone());
                Some(WalRecord::Appx { key, entry })
            };

            Ok((record.into_iter().collect(), ()))
        })
    }

    pub(crate) fn record_provisioned_removal(
        &self,
        package_name: &str,
        package_family: &str,
        outcome: crate::models::ProvisionedRemovalOutcome,
    ) -> Result<()> {
        use crate::models::ProvisionedRemovalOutcome;

        if self.should_skip_capture() {
            return Err(TweakError::Journal(
                "Provisioned package changes require an active recovery journal.".to_string(),
            ));
        }
        let mut active = self
            .active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let state = active.as_mut().ok_or_else(|| {
            TweakError::Journal(
                "Provisioned package changes require an active recovery journal.".to_string(),
            )
        })?;
        if state.wal_failed
            || state.provisioned_journal_failed
            || !state.pending_wal_records.is_empty()
        {
            return Err(TweakError::Journal(
                "Cannot record a provisioned package while a WAL write is unresolved.".to_string(),
            ));
        }
        let owner = self
            .current_key
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let normalized = package_name.to_ascii_lowercase();
        let previous = state
            .snapshot
            .provisioned_removal_outcomes
            .get(&normalized)
            .copied();
        if outcome == ProvisionedRemovalOutcome::ConfirmedRemoved && previous.is_none() {
            return Err(TweakError::Journal(
                "Cannot confirm a provisioned removal without a durable attempt.".to_string(),
            ));
        }
        let (key, entry) = match state
            .snapshot
            .appx
            .iter()
            .find(|(_, entry)| entry.package_name.eq_ignore_ascii_case(package_name))
        {
            Some((_, entry)) if !entry.is_provisioned => {
                return Err(TweakError::Journal(format!(
                    "Cannot replace the installed-package baseline for {package_name}."
                )));
            }
            Some((key, entry)) => {
                let mut entry = entry.clone();
                add_owner(&mut entry.owners, owner.as_deref());
                (key.clone(), entry)
            }
            None => (
                package_name.to_string(),
                crate::models::AppxSnapshotEntry {
                    package_name: package_name.to_string(),
                    package_family_name: package_family.to_string(),
                    is_provisioned: true,
                    manifest_path: None,
                    owners: initial_owners(owner.as_deref()),
                },
            ),
        };
        let outcome = if previous == Some(ProvisionedRemovalOutcome::ConfirmedRemoved) {
            ProvisionedRemovalOutcome::ConfirmedRemoved
        } else {
            outcome
        };
        let record = WalRecord::ProvisionedRemoval {
            key,
            entry,
            outcome,
        };
        if let Err(error) = self.persist_wal_records(state, vec![record.clone()]) {
            state.provisioned_journal_failed = true;
            return Err(error);
        }
        record.apply(&mut state.snapshot)?;
        Ok(())
    }

    // Callers hold active_snapshot while editing and persisting the same baseline.
    fn persist_wal_records(
        &self,
        active: &mut ActiveSnapshot,
        new_records: Vec<WalRecord>,
    ) -> Result<()> {
        if active.wal_failed {
            return Err(TweakError::Journal(
                "The active snapshot WAL previously failed".to_string(),
            ));
        }
        let result = self.persist_wal_records_inner(active, new_records);
        if result.is_err() {
            active.wal_failed = true;
        }
        result
    }

    fn persist_wal_records_inner(
        &self,
        active: &mut ActiveSnapshot,
        new_records: Vec<WalRecord>,
    ) -> Result<()> {
        if !new_records.is_empty() {
            active.pending_wal_records.extend(new_records);
            self.baseline_pending.store(true, Ordering::Relaxed);
        }
        if active.pending_wal_records.is_empty() && !self.baseline_pending.load(Ordering::Relaxed) {
            return Ok(());
        }
        self.baseline_pending.store(true, Ordering::Relaxed);

        Self::ensure_not_reparse_point(&active.wal_path, "append to")?;

        active.wal_encode_buf.clear();
        for record in &active.pending_wal_records {
            serde_json::to_writer(&mut active.wal_encode_buf, record)?;
            active.wal_encode_buf.push(b'\n');
        }

        let buf_len = active.wal_encode_buf.len() as u64;
        let projected_size = active
            .base_snapshot_bytes
            .saturating_add(active.wal_synced_len)
            .saturating_add(buf_len);
        if projected_size > MAX_SNAPSHOT_BYTES {
            return Err(TweakError::Journal(format!(
                "Snapshot and WAL {:?} would exceed maximum allowed size ({} bytes).",
                active.wal_path, MAX_SNAPSHOT_BYTES
            )));
        }

        let write_res = (|| -> std::io::Result<()> {
            active
                .wal_file
                .seek(SeekFrom::Start(active.wal_synced_len))?;
            active.wal_file.write_all(&active.wal_encode_buf)?;
            active.wal_file.flush()?;
            active.wal_file.sync_data()?;
            Ok(())
        })();

        if let Err(e) = write_res {
            let _ = active.wal_file.set_len(active.wal_synced_len);
            let _ = active.wal_file.seek(SeekFrom::Start(active.wal_synced_len));
            return Err(TweakError::Io(e));
        }

        active.wal_synced_len = active.wal_synced_len.saturating_add(buf_len);
        active.pending_wal_records.clear();
        self.baseline_pending.store(false, Ordering::Relaxed);
        self.wal_flush_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn write_snapshot_to_disk(&self, path: &Path, snapshot: &Snapshot) -> Result<u64> {
        self.write_snapshot_to_disk_in_dir(path, snapshot, None)
    }

    fn write_snapshot_to_disk_in_dir(
        &self,
        path: &Path,
        snapshot: &Snapshot,
        verified_dir: Option<&crate::snapshot_security::VerifiedJournalDir>,
    ) -> Result<u64> {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let _parent_guards = if verified_dir.is_some_and(|vd| vd.contains_direct_child(path)) {
            None
        } else {
            Some(crate::snapshot_security::verify_directory_for_journal(
                parent,
            )?)
        };
        self.write_snapshot_to_disk_verified(path, snapshot)
    }

    /// Writes `snapshot` atomically to `path`. Callers must already hold pinned directory
    /// security guards from `verify_directory_for_journal` for `path`'s parent directory.
    fn write_snapshot_to_disk_verified(&self, path: &Path, snapshot: &Snapshot) -> Result<u64> {
        if crate::cleaner::is_reparse_point(path) {
            return Err(TweakError::Safety(format!(
                "Refusing to overwrite snapshot reparse point: {:?}",
                path
            )));
        }

        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let temp_name = format!(".snapshot_{}.tmp", Uuid::new_v4().simple());
        let temp_path = parent.join(temp_name);

        let write_result = (|| -> Result<u64> {
            let file = crate::snapshot_security::create_protected_snapshot_temp_file(&temp_path)?;
            let mut writer = BufWriter::new(file);
            serde_json::to_writer_pretty(&mut writer, snapshot)?;
            writer.flush()?;
            let mut inner_file = writer
                .into_inner()
                .map_err(|e| TweakError::Io(e.into_error()))?;
            let written_bytes = inner_file.stream_position()?;
            inner_file.sync_all()?;
            crate::snapshot_security::rename_open_snapshot_file(&inner_file, path)?;
            Ok(written_bytes)
        })();

        let written_bytes = match write_result {
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_file(&temp_path);
                return Err(e);
            }
        };

        self.snapshot_rewrite_count.fetch_add(1, Ordering::Relaxed);
        Ok(written_bytes)
    }

    fn replay_wal_bytes(snapshot: &mut Snapshot, wal_bytes: &[u8]) -> Result<()> {
        let data = wal_bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(wal_bytes);
        // Only complete newline-terminated lines are committed; ignore any trailing
        // partial line left by an abrupt crash or power loss.
        let Some(last_nl) = data.iter().rposition(|&b| b == b'\n') else {
            return Ok(());
        };
        let complete_region = &data[..=last_nl];

        for raw_line in complete_region.split(|&b| b == b'\n') {
            let trimmed = raw_line.trim_ascii();
            if trimmed.is_empty() {
                continue;
            }
            let record: WalRecord = serde_json::from_slice(trimmed)?;
            record.apply(snapshot)?;
        }
        Ok(())
    }

    fn read_bounded_snapshot_bytes(file: fs::File, path: &Path) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        file.take(MAX_SNAPSHOT_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SNAPSHOT_BYTES {
            return Err(TweakError::Journal(format!(
                "Snapshot {:?} exceeds maximum allowed size ({} bytes).",
                path, MAX_SNAPSHOT_BYTES
            )));
        }
        Ok(bytes)
    }

    fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
    }

    fn read_optional_wal_bytes_in_dir(
        verified_dir: &crate::snapshot_security::VerifiedJournalDir,
        path: &Path,
        json_len: usize,
    ) -> Result<Option<Vec<u8>>> {
        let wal_path = Self::wal_path_for(path);
        let Some(wal_file) = verified_dir.open_verified_optional_wal_file(&wal_path)? else {
            return Ok(None);
        };
        let remaining_budget = MAX_SNAPSHOT_BYTES.saturating_sub(json_len as u64);
        let mut wal_bytes = Vec::new();
        wal_file
            .take(remaining_budget + 1)
            .read_to_end(&mut wal_bytes)?;
        if wal_bytes.len() as u64 > remaining_budget {
            return Err(TweakError::Journal(format!(
                "Combined snapshot and WAL {:?} exceeds maximum allowed size ({} bytes).",
                wal_path, MAX_SNAPSHOT_BYTES
            )));
        }
        Ok(Some(wal_bytes))
    }

    fn read_snapshot_header_in_dir(
        verified_dir: &crate::snapshot_security::VerifiedJournalDir,
        path: &Path,
    ) -> Result<SnapshotHeader> {
        let file = verified_dir.open_verified_snapshot_file(path)?;
        let bytes = Self::read_bounded_snapshot_bytes(file, path)?;
        let mut header: SnapshotHeader = serde_json::from_slice(Self::strip_utf8_bom(&bytes))?;
        let wal_bytes = Self::read_optional_wal_bytes_in_dir(verified_dir, path, bytes.len())?;
        if let Some(wal_bytes) = wal_bytes {
            let mut snapshot: Snapshot = serde_json::from_slice(Self::strip_utf8_bom(&bytes))?;
            Self::replay_wal_bytes(&mut snapshot, &wal_bytes)?;
            let pending_keys = pending_keys_for_snapshot(&snapshot);
            let has_pending_ownerless =
                snapshot.version == 3 && snapshot.has_pending_ownerless_reversible();
            return Ok(SnapshotHeader {
                version: snapshot.version,
                created_at: snapshot.created_at,
                status: snapshot.status,
                options: snapshot.options,
                restored_keys: snapshot.restored_keys,
                ownerless_reversible_restored: snapshot.ownerless_reversible_restored,
                registry_owners: HeaderSectionOwners::default(),
                services_owners: HeaderSectionOwners::default(),
                dns_owners: HeaderSectionOwners::default(),
                doh_owners: HeaderSectionOwners::default(),
                bcd_owners: HeaderSectionOwners::default(),
                file_moves_owners: HeaderSectionOwners::default(),
                appx_owners: HeaderSectionOwners::default(),
                tcp_owners: HeaderSectionOwners::default(),
                power_owners: HeaderSectionOwners::default(),
                pending_keys,
                has_pending_ownerless,
            });
        }
        header.pending_keys = header
            .options
            .iter()
            .filter(|o| {
                !header.restored_keys.contains(o)
                    && (header.version != 3 || header.has_captured_owner(o))
            })
            .cloned()
            .collect();
        header.has_pending_ownerless = header.compute_has_pending_ownerless();
        Ok(header)
    }

    fn read_json_snapshot_in_dir(
        verified_dir: &crate::snapshot_security::VerifiedJournalDir,
        path: &Path,
    ) -> Result<Snapshot> {
        let file = verified_dir.open_verified_snapshot_file(path)?;
        let bytes = Self::read_bounded_snapshot_bytes(file, path)?;
        let mut snapshot: Snapshot = serde_json::from_slice(Self::strip_utf8_bom(&bytes))?;
        if let Some(wal_bytes) =
            Self::read_optional_wal_bytes_in_dir(verified_dir, path, bytes.len())?
        {
            Self::replay_wal_bytes(&mut snapshot, &wal_bytes)?;
        }
        Ok(snapshot)
    }

    pub fn read_json_snapshot(path: &Path) -> Result<Snapshot> {
        let verified_dir = crate::snapshot_security::VerifiedJournalDir::open_parent_of(path)?;
        Self::read_json_snapshot_in_dir(&verified_dir, path)
    }

    fn parse_allowed_service_startup_mode(start_mode: &str, status: &str) -> Option<Option<u32>> {
        if status.eq_ignore_ascii_case("NotFound") && start_mode.eq_ignore_ascii_case("Unknown") {
            return Some(None);
        }
        match start_mode {
            "2" | "Auto" | "Automatic" => Some(Some(2)),
            "3" | "Manual" | "Demand" => Some(Some(3)),
            "4" | "Disabled" => Some(Some(4)),
            _ => None,
        }
    }

    pub fn validate_snapshot_for_restore(snapshot: &Snapshot, keys: &[String]) -> Result<()> {
        Self::validate_snapshot_for_restore_with_startup_dir(snapshot, keys, None)
    }

    pub fn validate_snapshot_for_restore_with_startup_dir(
        snapshot: &Snapshot,
        keys: &[String],
        startup_dir_override: Option<&Path>,
    ) -> Result<()> {
        if snapshot.version < 2 || snapshot.version > 3 {
            return Err(TweakError::Journal(
                "Invalid configuration snapshot version.".to_string(),
            ));
        }

        if !keys.is_empty() && snapshot.version != 3 {
            return Err(TweakError::Journal(
                "Legacy snapshots support full restoration only. Selective restoration requires a v3 snapshot.".to_string(),
            ));
        }

        for key in keys {
            if !snapshot.options.contains(key)
                || snapshot.restored_keys.contains(key)
                || (snapshot.version == 3
                    && snapshot.status == "InProgress"
                    && !snapshot.key_has_captured_entries(key))
            {
                return Err(TweakError::Journal(format!(
                    "Option is not pending in this snapshot: {key}"
                )));
            }
        }

        if snapshot.version < 3 && !snapshot.dns.is_empty() {
            return Err(TweakError::Journal(
                "Legacy snapshot did not record DNS automatic/static mode; DNS was preserved."
                    .to_string(),
            ));
        }

        // 1. Validate Registry entries (allowed hives + mutable subpath + catalog allowlist)
        for reg_entry in snapshot.registry.values() {
            let (_root, subpath) = crate::registry::parse_registry_path(&reg_entry.path)?;
            crate::registry::validate_mutable_registry_subpath(&reg_entry.path, &subpath)?;
            if reg_entry.name.contains('\0') {
                return Err(TweakError::Journal("Invalid registry value name".into()));
            }
            if !crate::allowlist::is_allowed_registry_target(&reg_entry.path, &reg_entry.name) {
                return Err(TweakError::Safety(format!(
                    "Snapshot references unauthorized registry target outside tweak catalog: {}|{}",
                    reg_entry.path, reg_entry.name
                )));
            }
            if reg_entry.exists {
                let (Some(kind), Some(value)) = (&reg_entry.kind, &reg_entry.value) else {
                    return Err(TweakError::Journal("Missing registry baseline data".into()));
                };
                crate::registry::encode_reg_value(&reg_entry.path, &reg_entry.name, value, kind)?;
            }
        }

        // 2. Validate Service entries (valid service name + catalog allowlist + startup_type in {2, 3, 4} + status in {Running, Stopped})
        for svc_entry in snapshot.services.values() {
            if !crate::is_valid_service_name(&svc_entry.name) {
                return Err(TweakError::Journal(format!(
                    "Invalid service name in snapshot: {:?}",
                    svc_entry.name
                )));
            }
            if !crate::allowlist::is_allowed_service_name(&svc_entry.name) {
                return Err(TweakError::Safety(format!(
                    "Snapshot references unauthorized Windows service outside tweak catalog: {:?}",
                    svc_entry.name
                )));
            }
            let Some(parsed_mode) =
                Self::parse_allowed_service_startup_mode(&svc_entry.start_mode, &svc_entry.status)
            else {
                return Err(TweakError::Journal(format!(
                    "Invalid service startup mode '{}' for service '{}' (allowed: Auto/2, Manual/3, Disabled/4).",
                    svc_entry.start_mode, svc_entry.name
                )));
            };
            if parsed_mode.is_some()
                && !svc_entry.status.eq_ignore_ascii_case("Running")
                && !svc_entry.status.eq_ignore_ascii_case("Stopped")
            {
                return Err(TweakError::Journal(format!(
                    "Invalid service status '{}' for service '{}' (allowed: Running, Stopped).",
                    svc_entry.status, svc_entry.name
                )));
            }
        }

        // 3. Validate BCD entries (valid identifier + catalog allowlist)
        for bcd_entry in snapshot.bcd.values() {
            if !crate::is_valid_bcd_element(&bcd_entry.name) {
                return Err(TweakError::Journal(format!(
                    "Invalid or disallowed BCD element in snapshot: {:?}",
                    bcd_entry.name
                )));
            }
            if !crate::allowlist::is_allowed_bcd_element(&bcd_entry.name) {
                return Err(TweakError::Safety(format!(
                    "Snapshot references unauthorized BCD element outside tweak catalog: {:?}",
                    bcd_entry.name
                )));
            }
            if bcd_entry.exists && bcd_entry.value.is_none() {
                return Err(TweakError::Journal("Missing BCD baseline value".into()));
            }
            if let Some(val) = &bcd_entry.value {
                if !crate::is_valid_bcd_setting(&bcd_entry.name, val) {
                    return Err(TweakError::Journal(format!(
                        "Invalid BCD value {:?} for element {:?}",
                        val, bcd_entry.name
                    )));
                }
            }
        }

        // 4. Validate Power entries (strict GUIDs)
        if let Some(power_snap) = &snapshot.power {
            if !power_snap.scheme.is_empty() && !crate::is_valid_guid(&power_snap.scheme) {
                return Err(TweakError::Journal(format!(
                    "Invalid power scheme GUID in snapshot: {:?}",
                    power_snap.scheme
                )));
            }
            for created in &power_snap.created_schemes {
                if !crate::is_valid_guid(created)
                    || created.eq_ignore_ascii_case(&power_snap.scheme)
                {
                    return Err(TweakError::Journal(format!(
                        "Invalid created power scheme GUID in snapshot: {:?}",
                        created
                    )));
                }
            }
            for setting in power_snap.settings.values() {
                if !crate::is_valid_guid(&setting.scheme_guid)
                    || !crate::is_valid_guid(&setting.subgroup_guid)
                    || !crate::is_valid_guid(&setting.setting_guid)
                {
                    return Err(TweakError::Journal(format!(
                        "Invalid power setting GUID in snapshot: {}/{}/{}",
                        setting.scheme_guid, setting.subgroup_guid, setting.setting_guid
                    )));
                }
            }
        }

        // 5. Validate DNS entries (static syntax, allowlist, and IPv4 safety only; live adapter
        // presence is verified per-adapter in resolve_dns_entry_target during restore)
        for dns_entry in snapshot.dns.values() {
            crate::network::validate_dns_entry_static(dns_entry)
                .map_err(|e| TweakError::Journal(e.to_string()))?;
        }

        // 6. Validate DoH entries (known DNS presets only)
        for doh_entry in snapshot.doh.values() {
            crate::network::validate_doh_entry(doh_entry)
                .map_err(|e| TweakError::Journal(e.to_string()))?;
        }

        // 7. Validate AppX entries
        for appx_entry in snapshot.appx.values() {
            if !crate::is_valid_appx_name(&appx_entry.package_name) {
                return Err(TweakError::Journal(format!(
                    "Invalid AppX package name in snapshot: {:?}",
                    appx_entry.package_name
                )));
            }
            if !appx_entry.package_family_name.is_empty()
                && !crate::is_valid_appx_name(&appx_entry.package_family_name)
            {
                return Err(TweakError::Journal(format!(
                    "Invalid AppX package family name in snapshot: {:?}",
                    appx_entry.package_family_name
                )));
            }
            if let Some(manifest) = &appx_entry.manifest_path {
                if !crate::is_safe_appx_manifest_path(Path::new(manifest)) {
                    return Err(TweakError::Journal(format!(
                        "Unsafe or invalid AppX manifest path in snapshot: {:?}",
                        manifest
                    )));
                }
            }
        }

        // 8. Validate FileMove entries (strictly inside user Startup folder, .disabled pairing, no reparse points)
        if !snapshot.file_moves.is_empty() {
            let startup_dir = match startup_dir_override {
                Some(dir) => dir.to_path_buf(),
                None => crate::startup::resolve_user_startup_dir().map_err(|_| {
                    TweakError::Journal(
                        "Invalid file move: unable to resolve user Startup directory.".to_string(),
                    )
                })?,
            };
            if !startup_dir.is_absolute()
                || startup_dir
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(TweakError::Journal(format!(
                    "Invalid file move: invalid user Startup directory {:?}.",
                    startup_dir
                )));
            }
            // Pin and verify the entire ancestor chain before canonicalizing so junctions cannot be resolved away.
            let _startup_guard =
                crate::cleaner::lock_local_directory(&startup_dir).map_err(|e| {
                    TweakError::Journal(format!(
                        "Invalid file move: user Startup directory failed safety lock ({}).",
                        e
                    ))
                })?;
            let startup_norm = dunce::canonicalize(&startup_dir)
                .map_err(|e| {
                    TweakError::Journal(format!(
                        "Invalid file move: unable to canonicalize user Startup directory ({}).",
                        e
                    ))
                })?
                .to_string_lossy()
                .replace('/', "\\")
                .to_ascii_lowercase();
            let startup_norm_trimmed = startup_norm.trim_end_matches('\\');

            for file_entry in snapshot.file_moves.values() {
                let src = Path::new(&file_entry.source);
                let dst = Path::new(&file_entry.destination);
                if !src.is_absolute()
                    || !dst.is_absolute()
                    || src
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                    || dst
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    return Err(TweakError::Journal(format!(
                        "Invalid file move path (must be absolute without '..'): {} -> {}",
                        file_entry.source, file_entry.destination
                    )));
                }

                if crate::cleaner::is_reparse_point(src) || crate::cleaner::is_reparse_point(dst) {
                    return Err(TweakError::Journal(format!(
                        "Invalid file move: reparse point detected ({} -> {})",
                        file_entry.source, file_entry.destination
                    )));
                }

                let (Some(src_parent), Some(dst_parent)) = (src.parent(), dst.parent()) else {
                    return Err(TweakError::Journal(format!(
                        "Invalid file move: missing parent directory ({} -> {})",
                        file_entry.source, file_entry.destination
                    )));
                };

                let norm_parent = |p: &Path| -> String {
                    dunce::canonicalize(p)
                        .unwrap_or_else(|_| p.to_path_buf())
                        .to_string_lossy()
                        .replace('/', "\\")
                        .to_ascii_lowercase()
                        .trim_end_matches('\\')
                        .to_string()
                };

                if norm_parent(src_parent) != startup_norm_trimmed
                    || norm_parent(dst_parent) != startup_norm_trimmed
                {
                    return Err(TweakError::Journal(format!(
                        "Invalid file move: paths must reside directly inside user Startup folder ({} -> {})",
                        file_entry.source, file_entry.destination
                    )));
                }

                let (Some(src_name), Some(dst_name)) = (
                    src.file_name().and_then(|n| n.to_str()),
                    dst.file_name().and_then(|n| n.to_str()),
                ) else {
                    return Err(TweakError::Journal(format!(
                        "Invalid file move: invalid filename ({} -> {})",
                        file_entry.source, file_entry.destination
                    )));
                };

                let src_lower = src_name.to_ascii_lowercase();
                let dst_lower = dst_name.to_ascii_lowercase();
                let valid_pair = dst_lower == format!("{}.disabled", src_lower)
                    || src_lower == format!("{}.disabled", dst_lower);
                if !valid_pair {
                    return Err(TweakError::Journal(format!(
                        "Invalid file move: source and destination must form a .disabled pair ({} -> {})",
                        file_entry.source, file_entry.destination
                    )));
                }
            }
        }

        Ok(())
    }

    pub fn restore_snapshot(&self, snapshot_path: &Path, keys: &[String]) -> Result<()> {
        self.restore_snapshot_inner(snapshot_path, keys, None)
    }

    pub fn restore_snapshot_with_startup_dir(
        &self,
        snapshot_path: &Path,
        keys: &[String],
        startup_dir: &Path,
    ) -> Result<()> {
        self.restore_snapshot_inner(snapshot_path, keys, Some(startup_dir))
    }

    fn restore_snapshot_inner(
        &self,
        snapshot_path: &Path,
        keys: &[String],
        startup_dir_override: Option<&Path>,
    ) -> Result<()> {
        if self.is_active() {
            return Err(TweakError::Journal(
                "Finish the active transaction before restoring.".to_string(),
            ));
        }
        let verified_dir = if !self.is_dry_run() {
            Some(crate::snapshot_security::VerifiedJournalDir::open(
                &self.snapshot_dir,
            )?)
        } else {
            None
        };
        let _lock = if !self.is_dry_run() {
            Some(JournalLock::acquire(&self.snapshot_dir)?)
        } else {
            None
        };
        let mut outcome = self.restore_snapshot_unlocked(
            snapshot_path,
            None,
            keys,
            startup_dir_override,
            None,
            verified_dir.as_ref(),
        )?;
        if keys.is_empty() && !self.is_dry_run() && outcome.snapshot.status != "Restored" {
            let done: HashSet<&str> = outcome
                .snapshot
                .restored_keys
                .iter()
                .map(String::as_str)
                .collect();
            if outcome
                .snapshot
                .appx
                .values()
                .any(|entry| entry.is_provisioned && is_entry_pending(&entry.owners, &done))
            {
                outcome.errors.push(
                    "Provisioned package changes or unconfirmed attempts cannot be restored automatically; review separately.".to_string(),
                );
            }
        }
        if !outcome.errors.is_empty() {
            return Err(TweakError::Journal(outcome.errors.join("; ")));
        }
        Ok(())
    }

    fn check_newer_snapshot_overlap(
        snapshot: &Snapshot,
        newer_overlaps: &NewerSnapshotOverlapIndex,
        f_name: &str,
        keys: &[String],
        selected_keys: &HashSet<&str>,
    ) -> Result<()> {
        // A restored snapshot, or any v3 snapshot with no unrestored baselines
        // (such as an empty failed or interrupted batch, an irreversible-only snapshot,
        // or a legacy v3 snapshot whose only pending options own no baselines), has
        // nothing to undo and must not block restoring an older snapshot.
        // Likewise, a newer snapshot whose only unrestored entries are irreversible
        // provisioned AppX packages must not block full rollback of older reversible snapshots.
        if newer_overlaps.is_restored
            || (newer_overlaps.version == 3 && !newer_overlaps.has_unrestored_baseline)
            || (keys.is_empty() && newer_overlaps.has_only_irreversible_provisioned_pending)
        {
            return Ok(());
        }
        if keys.is_empty() || newer_overlaps.version != 3 {
            return Err(TweakError::Journal(format!(
                "Restore newer snapshot first: {f_name}"
            )));
        }

        check_newer_snapshot_overlaps(snapshot, newer_overlaps, selected_keys, f_name)
    }

    // Only a known overlap may be skipped while restoring other options.
    // A corrupt newer snapshot leaves the affected targets unknown.
    fn check_tracked_restore_overlap(
        snapshot: &Snapshot,
        filename: &str,
        keys: &[String],
        tracked_newer: &[TrackedNewerSnapshot],
    ) -> Result<Option<String>> {
        for newer in tracked_newer {
            if let TrackedNewerSnapshot::Corrupt {
                filename: newer_name,
                error,
            } = newer
            {
                if newer_name.as_str() > filename {
                    return Err(TweakError::Journal(format!(
                        "Cannot evaluate rollback safety because newer snapshot {newer_name} is corrupt: {error}"
                    )));
                }
            }
        }

        let selected = keys.iter().map(String::as_str).collect();
        for newer in tracked_newer {
            if let TrackedNewerSnapshot::Indexed {
                filename: newer_name,
                overlaps,
            } = newer
            {
                if newer_name.as_str() > filename {
                    match Self::check_newer_snapshot_overlap(
                        snapshot, overlaps, newer_name, keys, &selected,
                    ) {
                        Ok(()) => {}
                        Err(TweakError::Journal(blocked)) => return Ok(Some(blocked)),
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(None)
    }

    fn restore_snapshot_unlocked(
        &self,
        snapshot_path: &Path,
        preloaded: Option<Snapshot>,
        keys: &[String],
        startup_dir_override: Option<&Path>,
        newer_snapshots: Option<&[TrackedNewerSnapshot]>,
        verified_dir: Option<&crate::snapshot_security::VerifiedJournalDir>,
    ) -> Result<RestoreSnapshotOutcome> {
        if self.is_active() {
            return Err(TweakError::Journal(
                "Finish the active transaction before restoring.".to_string(),
            ));
        }

        let mut snapshot = match preloaded {
            Some(s) => s,
            None => match verified_dir {
                Some(vd) if vd.contains_direct_child(snapshot_path) => {
                    Self::read_json_snapshot_in_dir(vd, snapshot_path)?
                }
                _ => Self::read_json_snapshot(snapshot_path)?,
            },
        };
        Self::validate_snapshot_for_restore_with_startup_dir(
            &snapshot,
            keys,
            startup_dir_override,
        )?;

        let filename = snapshot_path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or_default();
        let selected_keys: HashSet<&str> = keys.iter().map(String::as_str).collect();

        if let Some(tracked_newer) = newer_snapshots {
            if let Some(blocked) =
                Self::check_tracked_restore_overlap(&snapshot, filename, keys, tracked_newer)?
            {
                return Err(TweakError::Journal(blocked));
            }
        } else {
            let newer_files = Self::collect_rollback_snapshot_paths(
                fs::read_dir(&self.snapshot_dir)?.map(|entry| entry.map(|item| item.path())),
            )?;

            for (f_name, file_p) in newer_files {
                if f_name.as_str() <= filename {
                    continue;
                }
                let read_res = match verified_dir {
                    Some(vd) if vd.contains_direct_child(&file_p) => {
                        Self::read_json_snapshot_in_dir(vd, &file_p)
                    }
                    _ => Self::read_json_snapshot(&file_p),
                };
                let newer_snap = read_res.map_err(|e| {
                    TweakError::Journal(format!(
                        "Cannot evaluate rollback safety because newer snapshot {} is corrupt: {}",
                        f_name, e
                    ))
                })?;
                let overlaps = NewerSnapshotOverlapIndex::from_snapshot(&newer_snap);
                drop(newer_snap);
                Self::check_newer_snapshot_overlap(
                    &snapshot,
                    &overlaps,
                    &f_name,
                    keys,
                    &selected_keys,
                )?;
            }
        }

        if self.is_dry_run() {
            let simulated_keys = if keys.is_empty() {
                let provisioned_owners = pending_provisioned_owner_keys(&snapshot);
                snapshot
                    .options
                    .iter()
                    .filter(|o| {
                        !snapshot.restored_keys.contains(o)
                            && !provisioned_owners.contains(o.as_str())
                            && (snapshot.version != 3 || snapshot.key_has_captured_entries(o))
                    })
                    .cloned()
                    .collect()
            } else {
                keys.iter()
                    .filter(|key| !snapshot.restored_keys.contains(key))
                    .cloned()
                    .collect()
            };
            return Ok(RestoreSnapshotOutcome {
                snapshot,
                newly_restored_keys: simulated_keys,
                errors: Vec::new(),
            });
        }

        self.is_restoring.store(true, Ordering::Release);
        let _restore_guard = RestoreFlagGuard(&self.is_restoring);
        let mut errors = Vec::new();
        let mut failed_keys: HashSet<String> = HashSet::new();

        let restored_keys_set: HashSet<&str> =
            snapshot.restored_keys.iter().map(String::as_str).collect();
        let was_ownerless_reversible_restored = snapshot.ownerless_reversible_restored;
        let should_restore = |owners: &[String]| {
            if owners.is_empty() {
                return selected_keys.is_empty() && !was_ownerless_reversible_restored;
            }
            let pending = || {
                owners
                    .iter()
                    .filter(|o| !restored_keys_set.contains(o.as_str()))
            };
            pending().next().is_some()
                && (selected_keys.is_empty()
                    || pending().all(|o| selected_keys.contains(o.as_str())))
        };

        // Restore registry entries in reverse order
        for entry in snapshot.registry.values().rev() {
            if !should_restore(&entry.owners) {
                continue;
            }

            if entry.exists {
                if let (Some(kind), Some(val)) = (&entry.kind, &entry.value) {
                    if let Err(e) = reg_set_raw(&entry.path, &entry.name, val, kind) {
                        for o in &entry.owners {
                            failed_keys.insert(o.clone());
                        }
                        errors.push(format!(
                            "Registry set error ({}|{}): {}",
                            entry.path, entry.name, e
                        ));
                    }
                }
            } else {
                if let Err(e) = reg_remove_value(&entry.path, &entry.name) {
                    for o in &entry.owners {
                        failed_keys.insert(o.clone());
                    }
                    errors.push(format!(
                        "Registry remove error ({}|{}): {}",
                        entry.path, entry.name, e
                    ));
                }
                if !entry.key_existed {
                    if let Err(e) = reg_remove_key_if_empty(&entry.path) {
                        failed_keys.extend(entry.owners.iter().cloned());
                        errors.push(format!(
                            "Cannot remove empty registry key {}: {e}",
                            entry.path
                        ));
                    }
                }
            }
        }

        // Restore service entries
        restore_service_entries_with(
            snapshot.services.values().rev(),
            should_restore,
            ServiceRestoreOps {
                set_startup: crate::services::ServiceManager::set_service_startup,
                query_delayed_autostart:
                    crate::services::ServiceManager::query_service_delayed_autostart,
                set_delayed_autostart:
                    crate::services::ServiceManager::set_service_delayed_autostart,
                start_service: crate::services::start_service,
                stop_service: crate::services::ServiceManager::stop_service,
            },
            &mut failed_keys,
            &mut errors,
        );

        // Restore BCD entries
        for entry in snapshot.bcd.values().rev() {
            if !should_restore(&entry.owners) {
                continue;
            }

            if entry.exists {
                if let Some(val) = &entry.value {
                    let val = crate::bcd::normalize_bcd_boolean(val).unwrap_or(val.as_str());
                    if let Err(e) = crate::bcd::set_bcd_value(&entry.name, val) {
                        for o in &entry.owners {
                            failed_keys.insert(o.clone());
                        }
                        errors.push(format!("BCD restore error for {}: {}", entry.name, e));
                    }
                }
            } else if let Err(e) = crate::bcd::delete_bcd_value(&entry.name) {
                let err_str = e.to_string();
                if !err_str.contains("not found")
                    && !err_str.contains("The specified entry type is invalid")
                {
                    for o in &entry.owners {
                        failed_keys.insert(o.clone());
                    }
                    errors.push(format!("BCD delete error for {}: {}", entry.name, e));
                }
            }
        }

        // Restore DNS entries in a single batched netsh invocation with per-adapter error isolation
        restore_dns_entries_with(
            snapshot.dns.values().rev(),
            should_restore,
            crate::network::resolve_dns_entry_target,
            crate::network::apply_ipv4_dns_batch_results,
            &mut failed_keys,
            &mut errors,
        );

        // Restore DoH entries in a single batched PowerShell invocation with per-server error isolation
        restore_doh_entries_with(
            snapshot.doh.values().rev().cloned().collect(),
            should_restore,
            crate::network::restore_doh_servers,
            &mut failed_keys,
            &mut errors,
        );

        // Restore FileMove entries (destination -> source)
        let mut file_moves: Vec<crate::models::FileMoveSnapshotEntry> = snapshot
            .file_moves
            .values()
            .filter(|entry| should_restore(&entry.owners))
            .cloned()
            .collect();
        file_moves.reverse();

        if !file_moves.is_empty() {
            let resolve_direct_child = |raw: &Path, locked_canon: &Path| -> Option<PathBuf> {
                if !raw.is_absolute()
                    || raw
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    return None;
                }
                let parent = raw.parent()?;
                let file_name = raw.file_name()?;
                let parent_canon = dunce::canonicalize(parent).ok()?;
                let norm = |p: &Path| {
                    p.to_string_lossy()
                        .replace('/', "\\")
                        .trim_end_matches('\\')
                        .to_ascii_lowercase()
                };
                if norm(&parent_canon) != norm(locked_canon) {
                    return None;
                }
                Some(locked_canon.join(file_name))
            };

            let startup_dir_res = match startup_dir_override {
                Some(dir) => Ok(dir.to_path_buf()),
                None => crate::startup::resolve_user_startup_dir(),
            };

            let locked_startup = startup_dir_res.and_then(|dir| {
                if !dir.is_absolute()
                    || dir
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    return Err(TweakError::Safety(format!(
                        "Invalid user Startup directory path: {:?}",
                        dir
                    )));
                }
                let guard = crate::cleaner::lock_local_directory(&dir)?;
                let canon = dunce::canonicalize(&dir).map_err(|e| {
                    TweakError::Safety(format!("Cannot canonicalize Startup directory: {}", e))
                })?;
                Ok((guard, canon))
            });

            match locked_startup {
                Err(e) => {
                    for entry in &file_moves {
                        for o in &entry.owners {
                            failed_keys.insert(o.clone());
                        }
                    }
                    errors.push(format!(
                        "Refusing file move rollback because Startup directory could not be locked safely: {}",
                        e
                    ));
                }
                Ok((_startup_guard, startup_canon)) => {
                    for entry in file_moves {
                        let dest_path = Path::new(&entry.destination);
                        let src_path = Path::new(&entry.source);

                        let (Some(safe_dest), Some(safe_src)) = (
                            resolve_direct_child(dest_path, &startup_canon),
                            resolve_direct_child(src_path, &startup_canon),
                        ) else {
                            for o in &entry.owners {
                                failed_keys.insert(o.clone());
                            }
                            errors.push(format!(
                                "Refusing file move rollback outside locked Startup directory ({} -> {})",
                                entry.destination, entry.source
                            ));
                            continue;
                        };

                        if crate::cleaner::is_reparse_point(&safe_dest)
                            || crate::cleaner::is_reparse_point(&safe_src)
                        {
                            for o in &entry.owners {
                                failed_keys.insert(o.clone());
                            }
                            errors.push(format!(
                                "Refusing file move rollback involving reparse point ({} -> {})",
                                entry.destination, entry.source
                            ));
                            continue;
                        }

                        // A missing backup is only harmless if the original is already present.
                        let regular_file = |path: &Path| -> Result<bool> {
                            match fs::symlink_metadata(path) {
                                Ok(m) if m.is_file() => Ok(true),
                                Ok(_) => Err(TweakError::Journal(format!(
                                    "Expected a file: {}",
                                    path.display()
                                ))),
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                                Err(e) => Err(e.into()),
                            }
                        };
                        let result = match (regular_file(&safe_dest), regular_file(&safe_src)) {
                            (Err(e), _) | (_, Err(e)) => Err(e),
                            (Ok(true), Ok(true)) => Err(TweakError::Journal(
                                "original path is already occupied".into(),
                            )),
                            (Ok(false), Ok(false)) => Err(TweakError::Journal(
                                "both the original and backup files are missing".into(),
                            )),
                            (Ok(false), Ok(true)) => Ok(()),
                            (Ok(true), Ok(false)) => {
                                crate::startup::move_file_no_overwrite(&safe_dest, &safe_src)
                            }
                        };
                        if let Err(e) = result {
                            failed_keys.extend(entry.owners.iter().cloned());
                            errors.push(format!(
                                "File move rollback error ({} -> {}): {}",
                                entry.destination, entry.source, e
                            ));
                        }
                    }
                }
            }
        }

        // Restore AppX entries in a single batched PowerShell invocation.
        // During full rollback (empty keys), skip irreversible provisioned packages
        // rather than treating them as fatal errors so reversible entries and older
        // snapshots can still be restored.
        let mut skipped_provisioned_keys: HashSet<String> = HashSet::new();
        let mut skipped_provisioned_notes: Vec<String> = Vec::new();
        let mut appx_entries: Vec<crate::models::AppxSnapshotEntry> = Vec::new();
        for entry in snapshot.appx.values().filter(|entry| {
            should_restore(&entry.owners)
                || (keys.is_empty() && entry.is_provisioned && entry.owners.is_empty())
        }) {
            if keys.is_empty() && entry.is_provisioned {
                for o in &entry.owners {
                    skipped_provisioned_keys.insert(o.clone());
                }
                if entry.owners.is_empty()
                    && snapshot.options.iter().any(|o| o == "provisioned_app")
                {
                    skipped_provisioned_keys.insert("provisioned_app".to_string());
                }
                let outcome = snapshot
                    .provisioned_removal_outcomes
                    .get(&entry.package_name.to_ascii_lowercase());
                let state = match outcome {
                    Some(crate::models::ProvisionedRemovalOutcome::ConfirmedRemoved) => {
                        "removal confirmed"
                    }
                    _ => "removal unconfirmed; review manually",
                };
                skipped_provisioned_notes.push(format!(
                    "Skipped irreversible provisioned AppX package during full rollback: {} ({state})",
                    entry.package_name
                ));
                continue;
            }
            appx_entries.push(entry.clone());
        }
        appx_entries.reverse();

        let appx_results = crate::debloat::restore_appx_packages(&appx_entries);
        for (entry, res) in appx_entries.into_iter().zip(appx_results) {
            if let Err(e) = res {
                for o in &entry.owners {
                    failed_keys.insert(o.clone());
                }
                errors.push(format!(
                    "AppX restore error for {}: {}",
                    entry.package_name, e
                ));
            }
        }

        // Restore TCP global settings
        if let Some(tcp_entry) = &snapshot.tcp {
            if should_restore(&tcp_entry.owners) {
                if let Err(e) = crate::network::restore_tcp_global_settings(tcp_entry) {
                    failed_keys.extend(tcp_entry.owners.iter().cloned());
                    errors.push(format!("TCP global restore error: {e}"));
                }
            }
        }

        if let Some(power) = &snapshot.power {
            restore_power_snapshot_with(
                power,
                should_restore,
                crate::power::restore_power_setting_no_activate,
                crate::power::set_active_scheme,
                crate::power::delete_power_scheme,
                &mut failed_keys,
                &mut errors,
            );
        }

        let had_skipped_provisioned = !skipped_provisioned_notes.is_empty();
        for note in skipped_provisioned_notes {
            if !snapshot.notes.contains(&note) {
                snapshot.notes.push(note);
            }
        }

        if snapshot.version == 3 && snapshot.status == "InProgress" {
            let captured_options: Vec<String> = snapshot
                .options
                .iter()
                .filter(|k| snapshot.key_has_captured_entries(k))
                .cloned()
                .collect();
            snapshot.options = captured_options;
        }

        // Mark restored keys
        let candidate_keys = if keys.is_empty() {
            snapshot.options.clone()
        } else {
            keys.iter()
                .filter(|k| snapshot.options.contains(k))
                .cloned()
                .collect()
        };

        if !errors.is_empty() && (failed_keys.is_empty() || snapshot.version < 3) {
            failed_keys.extend(candidate_keys.iter().cloned());
        }
        let mut newly_restored_keys = Vec::new();
        for k in candidate_keys {
            if !failed_keys.contains(&k)
                && !skipped_provisioned_keys.contains(&k)
                && !snapshot.restored_keys.contains(&k)
            {
                snapshot.restored_keys.push(k.clone());
                if snapshot.version != 3 || snapshot.key_has_captured_entries(&k) {
                    newly_restored_keys.push(k);
                }
            }
        }

        // Selective restores do not visit ownerless baselines. Keep them pending
        // until a successful full restore has persisted the completion marker.
        if keys.is_empty() && errors.is_empty() && snapshot.has_pending_ownerless_reversible() {
            snapshot.ownerless_reversible_restored = true;
        }
        let all_options_restored = if snapshot.version == 3 {
            !snapshot_has_unrestored_baseline(&snapshot)
        } else if snapshot.options.is_empty() {
            keys.is_empty() && !snapshot.has_pending_ownerless_reversible()
        } else {
            !snapshot.has_pending_ownerless_reversible()
                && snapshot
                    .options
                    .iter()
                    .all(|option| snapshot.restored_keys.contains(option))
        };

        if errors.is_empty() && !had_skipped_provisioned && all_options_restored {
            snapshot.status = "Restored".to_string();
        } else if !snapshot.restored_keys.is_empty() {
            snapshot.status = "PartiallyRestored".to_string();
        }

        self.write_snapshot_to_disk_in_dir(snapshot_path, &snapshot, verified_dir)?;
        Self::remove_wal_if_exists(&Self::wal_path_for(snapshot_path))?;

        Ok(RestoreSnapshotOutcome {
            snapshot,
            newly_restored_keys,
            errors,
        })
    }

    pub fn revert(&self, keys: &[String]) -> Result<usize> {
        self.revert_inner(keys, None)
    }

    pub fn revert_with_startup_dir(&self, keys: &[String], startup_dir: &Path) -> Result<usize> {
        self.revert_inner(keys, Some(startup_dir))
    }

    fn has_untrusted_legacy_user_backups() -> bool {
        let Ok(user_profile) = std::env::var("USERPROFILE") else {
            return false;
        };
        let legacy_dir = PathBuf::from(user_profile).join("WindowsTweakTool_Backup");
        if crate::cleaner::is_reparse_point(&legacy_dir) || !legacy_dir.is_dir() {
            return false;
        }
        fs::read_dir(&legacy_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("snapshot_") && n.ends_with(".json"))
            })
    }

    fn collect_rollback_snapshot_paths(
        entries: impl IntoIterator<Item = std::io::Result<PathBuf>>,
    ) -> std::io::Result<Vec<(String, PathBuf)>> {
        let mut files = Vec::new();
        for entry in entries {
            let path = entry?;
            let name = path
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or_default();
            if name.starts_with("snapshot_") && name.ends_with(".json") {
                files.push((name.to_owned(), path));
            }
        }
        Ok(files)
    }

    fn revert_inner(&self, keys: &[String], startup_dir_override: Option<&Path>) -> Result<usize> {
        let verified_dir = if !self.is_dry_run() {
            Some(crate::snapshot_security::VerifiedJournalDir::open(
                &self.snapshot_dir,
            )?)
        } else {
            None
        };
        let _lock = if !self.is_dry_run() {
            Some(JournalLock::acquire(&self.snapshot_dir)?)
        } else {
            None
        };

        let mut remaining = keys.to_vec();
        let mut restored_count = 0;

        let mut files = Self::collect_rollback_snapshot_paths(
            fs::read_dir(&self.snapshot_dir)?.map(|entry| entry.map(|item| item.path())),
        )?;

        files.sort_by(|a, b| b.0.cmp(&a.0)); // Descending order

        let mut newer_snapshots: Vec<TrackedNewerSnapshot> = Vec::new();
        let mut revert_errors: Vec<String> = Vec::new();
        let mut skipped_irreversible_provisioned_snapshots = 0usize;

        for (name, path) in files {
            let read_res = match verified_dir.as_ref() {
                Some(vd) => Self::read_json_snapshot_in_dir(vd, &path),
                None => Self::read_json_snapshot(&path),
            };
            let snap = match read_res {
                Ok(s) => s,
                Err(e @ TweakError::Safety(_)) => return Err(e),
                Err(e) => {
                    newer_snapshots.push(TrackedNewerSnapshot::Corrupt {
                        filename: name,
                        error: e.to_string(),
                    });
                    continue;
                }
            };
            if snap.version < 2 || snap.version > 3 {
                if snap.status != "Restored" {
                    newer_snapshots.push(TrackedNewerSnapshot::Indexed {
                        filename: name,
                        overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&snap)),
                    });
                }
                continue;
            }
            if snap.version != 3 && !keys.is_empty() {
                if snap.status != "Restored" {
                    newer_snapshots.push(TrackedNewerSnapshot::Indexed {
                        filename: name,
                        overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&snap)),
                    });
                }
                continue;
            }
            if keys.is_empty() && has_only_irreversible_provisioned_pending(&snap) {
                skipped_irreversible_provisioned_snapshots += 1;
                newer_snapshots.push(TrackedNewerSnapshot::Indexed {
                    filename: name,
                    overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&snap)),
                });
                continue;
            }
            let pending: Vec<String> = snap
                .options
                .iter()
                .filter(|o| {
                    !snap.restored_keys.contains(o)
                        && (snap.version != 3 || snap.key_has_captured_entries(o))
                })
                .cloned()
                .collect();

            let mut selected: Vec<String> = if !keys.is_empty() {
                pending
                    .into_iter()
                    .filter(|o| remaining.contains(o))
                    .collect()
            } else {
                pending
            };

            let full_ownerless_restore =
                keys.is_empty() && snap.version == 3 && snap.has_pending_ownerless_reversible();
            if selected.is_empty() && !full_ownerless_restore {
                if snap.status != "Restored"
                    && (snap.version != 3 || snapshot_has_unrestored_baseline(&snap))
                {
                    newer_snapshots.push(TrackedNewerSnapshot::Indexed {
                        filename: name,
                        overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&snap)),
                    });
                }
                continue;
            }

            let needs_full_restore = keys.is_empty()
                && (snap.version != 3 || newer_snapshots.is_empty() || full_ownerless_restore);
            if needs_full_restore {
                if let Some(blocked) =
                    Self::check_tracked_restore_overlap(&snap, &name, &[], &newer_snapshots)?
                {
                    revert_errors.push(blocked);
                    newer_snapshots.push(TrackedNewerSnapshot::Indexed {
                        filename: name,
                        overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&snap)),
                    });
                    continue;
                }
            } else {
                let groups = pending_restore_owner_groups(&snap, &selected);
                let provisioned_owners = if keys.is_empty() {
                    pending_provisioned_owner_keys(&snap)
                } else {
                    HashSet::new()
                };
                let mut disjoint = Vec::with_capacity(selected.len());
                for group in groups {
                    if group.iter().any(|key| provisioned_owners.contains(key)) {
                        skipped_irreversible_provisioned_snapshots += 1;
                        continue;
                    }
                    let label = group.join(", ");
                    let group: Vec<String> = group.into_iter().map(str::to_owned).collect();
                    match Self::check_tracked_restore_overlap(
                        &snap,
                        &name,
                        &group,
                        &newer_snapshots,
                    )? {
                        Some(blocked) => revert_errors.push(format!("{label}: {blocked}")),
                        None => disjoint.extend(group),
                    }
                }
                selected = disjoint;
                if selected.is_empty() {
                    newer_snapshots.push(TrackedNewerSnapshot::Indexed {
                        filename: name,
                        overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&snap)),
                    });
                    continue;
                }
            }
            let ownerless_was_pending = snap.has_pending_ownerless_reversible();

            let restore_keys: &[String] = if needs_full_restore { &[] } else { &selected };

            let outcome = self.restore_snapshot_unlocked(
                &path,
                Some(snap),
                restore_keys,
                startup_dir_override,
                Some(&newer_snapshots),
                verified_dir.as_ref(),
            )?;
            let ownerless_restored = usize::from(
                needs_full_restore
                    && ownerless_was_pending
                    && (outcome.snapshot.ownerless_reversible_restored || self.is_dry_run()),
            );
            if outcome.snapshot.status != "Restored"
                && (outcome.snapshot.version != 3
                    || snapshot_has_unrestored_baseline(&outcome.snapshot))
            {
                newer_snapshots.push(TrackedNewerSnapshot::Indexed {
                    filename: name,
                    overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&outcome.snapshot)),
                });
            }
            restored_count += outcome.newly_restored_keys.len().max(ownerless_restored);
            remaining.retain(|k| !outcome.newly_restored_keys.contains(k));
            revert_errors.extend(outcome.errors);
            if !keys.is_empty() && remaining.is_empty() {
                break;
            }
        }

        if !revert_errors.is_empty() {
            return Err(TweakError::Journal(revert_errors.join("; ")));
        }

        if !remaining.is_empty() || restored_count == 0 {
            let legacy_note = if Self::has_untrusted_legacy_user_backups() {
                " Legacy snapshots in %USERPROFILE%\\WindowsTweakTool_Backup are ignored for security and require explicit administrator review or re-baselining."
            } else {
                ""
            };
            let msg = if remaining.is_empty() {
                if skipped_irreversible_provisioned_snapshots > 0 {
                    format!("No unrestored journal found (only provisioned package changes or unconfirmed attempts remain). No guessed defaults written.{legacy_note}")
                } else {
                    format!(
                        "No unrestored journal found. No guessed defaults written.{legacy_note}"
                    )
                }
            } else {
                format!(
                    "No unrestored journal found for: {}. No guessed defaults written.{legacy_note}",
                    remaining.join(", ")
                )
            };
            return Err(TweakError::Journal(msg));
        }

        Ok(restored_count)
    }
}

fn restore_doh_entries_with<FShould, FApply>(
    doh_entries: Vec<crate::models::DohSnapshotEntry>,
    should_restore: FShould,
    mut apply_batch: FApply,
    failed_keys: &mut std::collections::HashSet<String>,
    errors: &mut Vec<String>,
) where
    FShould: Fn(&[String]) -> bool,
    FApply: FnMut(&[crate::models::DohSnapshotEntry]) -> Vec<Result<()>>,
{
    let pending: Vec<crate::models::DohSnapshotEntry> = doh_entries
        .into_iter()
        .filter(|entry| should_restore(&entry.owners))
        .collect();
    if pending.is_empty() {
        return;
    }

    let mut results = apply_batch(&pending).into_iter();
    for entry in &pending {
        match results.next() {
            Some(Ok(())) => {}
            Some(Err(e)) => {
                for o in &entry.owners {
                    failed_keys.insert(o.clone());
                }
                errors.push(format!(
                    "DoH restore error for {}: {}",
                    entry.server_address, e
                ));
            }
            None => {
                for o in &entry.owners {
                    failed_keys.insert(o.clone());
                }
                errors.push(format!(
                    "DoH restore error for {}: missing batch result",
                    entry.server_address
                ));
            }
        }
    }
}

pub struct ServiceRestoreOps<FStartup, FQueryDelayed, FSetDelayed, FStart, FStop> {
    pub set_startup: FStartup,
    pub query_delayed_autostart: FQueryDelayed,
    pub set_delayed_autostart: FSetDelayed,
    pub start_service: FStart,
    pub stop_service: FStop,
}

pub fn restore_service_entries_with<
    I,
    FShould,
    FStartup,
    FQueryDelayed,
    FSetDelayed,
    FStart,
    FStop,
>(
    svc_entries: I,
    should_restore: FShould,
    mut ops: ServiceRestoreOps<FStartup, FQueryDelayed, FSetDelayed, FStart, FStop>,
    failed_keys: &mut std::collections::HashSet<String>,
    errors: &mut Vec<String>,
) where
    I: IntoIterator,
    I::Item: std::borrow::Borrow<ServiceSnapshotEntry>,
    FShould: Fn(&[String]) -> bool,
    FStartup: FnMut(&str, u32) -> Result<()>,
    FQueryDelayed: FnMut(&str) -> Result<bool>,
    FSetDelayed: FnMut(&str, bool) -> Result<()>,
    FStart: FnMut(&str) -> Result<()>,
    FStop: FnMut(&str) -> Result<()>,
{
    use std::borrow::Borrow;

    for entry in svc_entries {
        let entry = entry.borrow();
        if !should_restore(&entry.owners) {
            continue;
        }

        let Some(startup_type) =
            Journal::parse_allowed_service_startup_mode(&entry.start_mode, &entry.status).flatten()
        else {
            continue;
        };

        if let Err(e) = (ops.set_startup)(&entry.name, startup_type) {
            failed_keys.extend(entry.owners.iter().cloned());
            errors.push(format!(
                "Service startup restore error for {}: {}",
                entry.name, e
            ));
            continue;
        }

        // Delayed startup is applicable only to automatic services.
        if startup_type == 2 {
            let target_delayed = entry.has_delayed_auto_start && entry.delayed_auto_start != 0;
            let delayed_res = match (ops.query_delayed_autostart)(&entry.name) {
                Ok(current_delayed) => {
                    if current_delayed == target_delayed {
                        Ok(())
                    } else {
                        (ops.set_delayed_autostart)(&entry.name, target_delayed)
                    }
                }
                Err(e) => Err(e),
            };
            if let Err(e) = delayed_res {
                failed_keys.extend(entry.owners.iter().cloned());
                errors.push(format!(
                    "Delayed start restore error for {}: {e}",
                    entry.name
                ));
            }
        }

        // Restore runtime state
        if entry.status.eq_ignore_ascii_case("Running") {
            if let Err(e) = (ops.start_service)(&entry.name) {
                failed_keys.extend(entry.owners.iter().cloned());
                errors.push(format!("Service start error for {}: {}", entry.name, e));
            }
        } else if entry.status.eq_ignore_ascii_case("Stopped") {
            if let Err(e) = (ops.stop_service)(&entry.name) {
                let err_str = e.to_string();
                if !err_str.contains("1062")
                    && !err_str.contains("0x80070426")
                    && !err_str.contains("not active")
                    && !err_str.contains("not been started")
                {
                    failed_keys.extend(entry.owners.iter().cloned());
                    errors.push(format!("Service stop error for {}: {}", entry.name, e));
                }
            }
        } else {
            failed_keys.extend(entry.owners.iter().cloned());
            errors.push(format!(
                "Unsupported service status '{}' for {} during runtime state restore",
                entry.status, entry.name
            ));
        }
    }
}

fn restore_dns_entries_with<'a, I, FShould, FResolve, FApply>(
    dns_entries: I,
    should_restore: FShould,
    mut resolve_target: FResolve,
    mut apply_batch: FApply,
    failed_keys: &mut std::collections::HashSet<String>,
    errors: &mut Vec<String>,
) where
    I: IntoIterator<Item = &'a crate::models::DnsSnapshotEntry>,
    FShould: Fn(&[String]) -> bool,
    FResolve: FnMut(&crate::models::DnsSnapshotEntry) -> Result<crate::network::DnsBatchTarget>,
    FApply: FnMut(&[crate::network::DnsBatchTarget]) -> Vec<Result<()>>,
{
    let mut pending_dns_restore: Vec<(
        &'a crate::models::DnsSnapshotEntry,
        crate::network::DnsBatchTarget,
    )> = Vec::new();
    for entry in dns_entries {
        if !should_restore(&entry.owners) {
            continue;
        }

        match resolve_target(entry) {
            Ok(target) => pending_dns_restore.push((entry, target)),
            Err(e) => {
                for o in &entry.owners {
                    failed_keys.insert(o.clone());
                }
                errors.push(format!(
                    "DNS restore error for {}: {}",
                    entry.interface_alias, e
                ));
            }
        }
    }

    if !pending_dns_restore.is_empty() {
        let targets: Vec<crate::network::DnsBatchTarget> = pending_dns_restore
            .iter()
            .map(|(_, target)| target.clone())
            .collect();
        let mut results = apply_batch(&targets).into_iter();
        for (entry, _) in &pending_dns_restore {
            match results.next() {
                Some(Ok(())) => {}
                Some(Err(e)) => {
                    for o in &entry.owners {
                        failed_keys.insert(o.clone());
                    }
                    errors.push(format!(
                        "DNS restore error for {}: {}",
                        entry.interface_alias, e
                    ));
                }
                None => {
                    for o in &entry.owners {
                        failed_keys.insert(o.clone());
                    }
                    errors.push(format!(
                        "DNS restore error for {}: missing batch result",
                        entry.interface_alias
                    ));
                }
            }
        }
    }
}

fn restore_power_snapshot_with<FShould, FRestore, FActivate, FDelete>(
    power: &crate::models::PowerSnapshot,
    should_restore: FShould,
    mut restore_setting: FRestore,
    mut activate_scheme: FActivate,
    mut delete_scheme: FDelete,
    failed_keys: &mut std::collections::HashSet<String>,
    errors: &mut Vec<String>,
) where
    FShould: Fn(&[String]) -> bool,
    FRestore: FnMut(&crate::models::PowerSettingEntry) -> Result<()>,
    FActivate: FnMut(&str) -> Result<()>,
    FDelete: FnMut(&str) -> Result<()>,
{
    let mut schemes_to_activate: IndexMap<String, (String, Vec<String>)> = IndexMap::new();

    for setting in power
        .settings
        .values()
        .filter(|s| should_restore(&s.owners))
    {
        match restore_setting(setting) {
            Err(e) => {
                failed_keys.extend(setting.owners.iter().cloned());
                errors.push(format!("Power setting restore error: {e}"));
            }
            Ok(()) => {
                if setting.exists && !setting.scheme_guid.is_empty() {
                    let norm = setting.scheme_guid.to_ascii_lowercase();
                    let entry = schemes_to_activate
                        .entry(norm)
                        .or_insert_with(|| (setting.scheme_guid.clone(), Vec::new()));
                    for owner in &setting.owners {
                        if !entry.1.contains(owner) {
                            entry.1.push(owner.clone());
                        }
                    }
                }
            }
        }
    }

    let restore_power_scheme = should_restore(&power.owners);
    let power_scheme_norm = if restore_power_scheme && !power.scheme.is_empty() {
        Some(power.scheme.to_ascii_lowercase())
    } else {
        None
    };

    let mut deferred_power_scheme_owners = Vec::new();
    for (norm_scheme, (scheme_guid, owners)) in schemes_to_activate {
        if power_scheme_norm.as_deref() == Some(norm_scheme.as_str()) {
            deferred_power_scheme_owners = owners;
            continue;
        }
        if let Err(e) = activate_scheme(&scheme_guid) {
            failed_keys.extend(owners);
            errors.push(format!("Power scheme activation error: {e}"));
        }
    }

    if restore_power_scheme {
        let activate = if power.scheme.is_empty() {
            Ok(())
        } else {
            activate_scheme(&power.scheme)
        };
        match activate {
            Err(e) => {
                failed_keys.extend(power.owners.iter().cloned());
                failed_keys.extend(deferred_power_scheme_owners);
                errors.push(format!("Power scheme restore error: {e}"));
            }
            Ok(()) => {
                for created in &power.created_schemes {
                    if let Err(e) = delete_scheme(created) {
                        failed_keys.extend(power.owners.iter().cloned());
                        errors.push(format!("Power scheme removal error: {e}"));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod power_rollback_tests {
    use super::*;
    use crate::models::{PowerSettingEntry, PowerSnapshot};
    use std::collections::HashSet;

    #[test]
    fn rollback_path_discovery_rejects_partial_enumeration() {
        let paths = [
            Ok(PathBuf::from("snapshot_20260101.json")),
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "simulated enumeration failure",
            )),
        ];
        let result = Journal::collect_rollback_snapshot_paths(paths);
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    const SCHEME_A: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
    const SCHEME_B: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
    const CREATED_SCHEME: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

    fn make_setting(
        scheme: &str,
        setting_guid: &str,
        exists: bool,
        owners: &[&str],
    ) -> PowerSettingEntry {
        PowerSettingEntry {
            scheme_guid: scheme.to_string(),
            subgroup_guid: crate::power::SUB_PROCESSOR.to_string(),
            setting_guid: setting_guid.to_string(),
            ac_value_index: Some(100),
            dc_value_index: Some(50),
            exists,
            owners: owners.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn test_full_rollback_activates_scheme_once_and_deletes_created_schemes() {
        let mut settings = IndexMap::new();
        for (idx, guid) in [
            crate::power::CPMINCORES,
            crate::power::CPMAXCORES,
            crate::power::SCHEDPOLICY,
            crate::power::HETEROPOLICY,
        ]
        .iter()
        .enumerate()
        {
            let owner = if idx < 2 { "cpu_unpark" } else { "cpu_pcores" };
            settings.insert(
                format!("k{idx}"),
                make_setting(SCHEME_A, guid, true, &[owner]),
            );
        }

        let power = PowerSnapshot {
            scheme: SCHEME_A.to_string(),
            created_schemes: vec![CREATED_SCHEME.to_string()],
            settings,
            owners: vec!["cpu_unpark".to_string(), "cpu_pcores".to_string()],
        };

        let mut restored = Vec::new();
        let mut activated = Vec::new();
        let mut deleted = Vec::new();
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_power_snapshot_with(
            &power,
            |_| true,
            |entry| {
                restored.push(entry.setting_guid.clone());
                Ok(())
            },
            |scheme| {
                activated.push(scheme.to_string());
                Ok(())
            },
            |scheme| {
                deleted.push(scheme.to_string());
                Ok(())
            },
            &mut failed_keys,
            &mut errors,
        );

        assert_eq!(restored.len(), 4);
        assert_eq!(activated, vec![SCHEME_A.to_string()]);
        assert_eq!(deleted, vec![CREATED_SCHEME.to_string()]);
        assert!(failed_keys.is_empty());
        assert!(errors.is_empty());
    }

    #[test]
    fn test_partial_rollback_activates_affected_scheme_once_when_power_owners_false() {
        let mut settings = IndexMap::new();
        settings.insert(
            "min".to_string(),
            make_setting(SCHEME_A, crate::power::CPMINCORES, true, &["cpu_unpark"]),
        );
        settings.insert(
            "max".to_string(),
            make_setting(SCHEME_A, crate::power::CPMAXCORES, true, &["cpu_unpark"]),
        );
        settings.insert(
            "sched".to_string(),
            make_setting(SCHEME_A, crate::power::SCHEDPOLICY, true, &["cpu_pcores"]),
        );

        let power = PowerSnapshot {
            scheme: SCHEME_A.to_string(),
            created_schemes: vec![CREATED_SCHEME.to_string()],
            settings,
            owners: vec!["cpu_unpark".to_string(), "cpu_pcores".to_string()],
        };

        let mut restored = Vec::new();
        let mut activated = Vec::new();
        let mut deleted = Vec::new();
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        // Only cpu_unpark is being restored, so should_restore(&power.owners) is false
        restore_power_snapshot_with(
            &power,
            |owners| owners.iter().all(|o| o == "cpu_unpark"),
            |entry| {
                restored.push(entry.setting_guid.clone());
                Ok(())
            },
            |scheme| {
                activated.push(scheme.to_string());
                Ok(())
            },
            |scheme| {
                deleted.push(scheme.to_string());
                Ok(())
            },
            &mut failed_keys,
            &mut errors,
        );

        assert_eq!(
            restored,
            vec![
                crate::power::CPMINCORES.to_string(),
                crate::power::CPMAXCORES.to_string(),
            ]
        );
        assert_eq!(activated, vec![SCHEME_A.to_string()]);
        assert!(deleted.is_empty());
        assert!(failed_keys.is_empty());
        assert!(errors.is_empty());
    }

    #[test]
    fn test_nonexistent_and_failed_settings_do_not_trigger_activation() {
        let mut settings = IndexMap::new();
        settings.insert(
            "missing".to_string(),
            make_setting(SCHEME_A, crate::power::CPMINCORES, false, &["cpu_unpark"]),
        );
        settings.insert(
            "failing".to_string(),
            make_setting(SCHEME_B, crate::power::CPMAXCORES, true, &["cpu_pcores"]),
        );

        let power = PowerSnapshot {
            scheme: SCHEME_A.to_string(),
            created_schemes: Vec::new(),
            settings,
            owners: vec!["other_owner".to_string()],
        };

        let mut activated = Vec::new();
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_power_snapshot_with(
            &power,
            |owners| owners.iter().all(|o| o != "other_owner"),
            |entry| {
                if entry.setting_guid == crate::power::CPMAXCORES {
                    Err(TweakError::Power("write failed".to_string()))
                } else {
                    Ok(())
                }
            },
            |scheme| {
                activated.push(scheme.to_string());
                Ok(())
            },
            |_| Ok(()),
            &mut failed_keys,
            &mut errors,
        );

        assert!(activated.is_empty());
        assert!(failed_keys.contains("cpu_pcores"));
        assert!(!failed_keys.contains("cpu_unpark"));
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn test_multiple_schemes_deduplicate_case_insensitively_and_gate_delete() {
        let mut settings = IndexMap::new();
        settings.insert(
            "a_upper".to_string(),
            make_setting(
                &SCHEME_A.to_ascii_uppercase(),
                crate::power::CPMINCORES,
                true,
                &["cpu_unpark"],
            ),
        );
        settings.insert(
            "b".to_string(),
            make_setting(SCHEME_B, crate::power::CPMAXCORES, true, &["cpu_pcores"]),
        );

        let power = PowerSnapshot {
            scheme: SCHEME_A.to_string(),
            created_schemes: vec![CREATED_SCHEME.to_string()],
            settings,
            owners: vec!["cpu_unpark".to_string(), "cpu_pcores".to_string()],
        };

        let mut activated = Vec::new();
        let mut deleted = Vec::new();
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_power_snapshot_with(
            &power,
            |_| true,
            |_| Ok(()),
            |scheme| {
                activated.push(scheme.to_string());
                if scheme.eq_ignore_ascii_case(SCHEME_A) {
                    Err(TweakError::Power("activate failed".to_string()))
                } else {
                    Ok(())
                }
            },
            |scheme| {
                deleted.push(scheme.to_string());
                Ok(())
            },
            &mut failed_keys,
            &mut errors,
        );

        // SCHEME_B activated once, SCHEME_A activated once (not duplicated for uppercase setting)
        assert_eq!(activated, vec![SCHEME_B.to_string(), SCHEME_A.to_string()]);
        // delete_power_scheme remains gated on SCHEME_A activation succeeding
        assert!(deleted.is_empty());
        assert!(failed_keys.contains("cpu_unpark"));
        assert!(failed_keys.contains("cpu_pcores"));
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn test_list_snapshots_descending_order_and_corrupt_entries() {
        let dir = tempfile::tempdir().unwrap();
        let snap_dir = dir.path().join("snapshots");
        let journal = Journal::new(Some(snap_dir.clone())).unwrap();

        let older = Snapshot {
            version: 2,
            created_at: "2026-12-08T14:05:22Z".to_string(),
            status: "Applied".to_string(),
            options: vec!["telemetry".to_string()],
            ..Default::default()
        };
        let mut mid = Snapshot {
            version: 3,
            created_at: "2026-12-09T21:15:04Z".to_string(),
            status: "PartiallyRestored".to_string(),
            options: vec!["timerres".to_string(), "gamemode".to_string()],
            restored_keys: vec!["gamemode".to_string()],
            ..Default::default()
        };
        mid.registry.insert(
            canonical_registry_id(
                r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled",
                "WinTweakTest_ListSnapshots",
            ),
            RegistrySnapshotEntry {
                path: r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled".to_string(),
                name: "WinTweakTest_ListSnapshots".to_string(),
                key_existed: false,
                exists: false,
                kind: None,
                value: None,
                owners: vec!["timerres".to_string()],
            },
        );

        fs::write(
            snap_dir.join("snapshot_20261208_140522.json"),
            serde_json::to_string_pretty(&older).unwrap(),
        )
        .unwrap();
        fs::write(
            snap_dir.join("snapshot_20261209_211504.json"),
            serde_json::to_string_pretty(&mid).unwrap(),
        )
        .unwrap();
        fs::write(
            snap_dir.join("snapshot_20261210_184210.json"),
            "{ invalid json",
        )
        .unwrap();
        // Non-snapshot JSON file should be ignored
        fs::write(snap_dir.join("notes.json"), "{}").unwrap();

        let list = journal.list_snapshots().unwrap();
        assert_eq!(list.len(), 3);

        // 1. Newest: corrupt file
        assert_eq!(list[0].filename, "snapshot_20261210_184210.json");
        assert!(list[0].is_corrupt());
        assert!(!list[0].supports_selective_restore());
        assert_eq!(list[0].status, "Corrupt");
        assert!(list[0].error.is_some());

        // 2. Middle: v3 partially restored
        assert_eq!(list[1].filename, "snapshot_20261209_211504.json");
        assert!(!list[1].is_corrupt());
        assert!(list[1].supports_selective_restore());
        assert_eq!(list[1].version, Some(3));
        assert_eq!(list[1].status, "PartiallyRestored");
        assert_eq!(list[1].options, vec!["timerres", "gamemode"]);
        assert_eq!(list[1].restored_keys, vec!["gamemode"]);
        assert_eq!(list[1].pending_keys, vec!["timerres"]);

        // 3. Oldest: legacy v2 snapshot
        assert_eq!(list[2].filename, "snapshot_20261208_140522.json");
        assert!(!list[2].is_corrupt());
        assert!(!list[2].supports_selective_restore());
        assert_eq!(list[2].version, Some(2));
        assert_eq!(list[2].pending_keys, vec!["telemetry"]);
    }

    #[test]
    fn test_pending_keys_for_snapshot_filters_v3_without_captured_entries() {
        let mut v3 = Snapshot {
            version: 3,
            status: "PartiallyRestored".to_string(),
            options: vec!["timerres".to_string(), "gamemode".to_string()],
            restored_keys: vec!["gamemode".to_string()],
            ..Default::default()
        };
        assert!(pending_keys_for_snapshot(&v3).is_empty());

        v3.registry.insert(
            canonical_registry_id(
                r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled",
                "WinTweakTest_PendingKeys",
            ),
            RegistrySnapshotEntry {
                path: r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled".to_string(),
                name: "WinTweakTest_PendingKeys".to_string(),
                key_existed: false,
                exists: false,
                kind: None,
                value: None,
                owners: vec!["timerres".to_string()],
            },
        );
        assert_eq!(pending_keys_for_snapshot(&v3), vec!["timerres".to_string()]);

        let v2 = Snapshot {
            version: 2,
            status: "Applied".to_string(),
            options: vec!["telemetry".to_string()],
            ..Default::default()
        };
        assert_eq!(
            pending_keys_for_snapshot(&v2),
            vec!["telemetry".to_string()]
        );
    }

    #[test]
    fn test_list_snapshots_in_nonexistent_dir_returns_empty_without_creating() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does_not_exist");
        let list = Journal::list_snapshots_in_dir(&missing).unwrap();
        assert!(list.is_empty());
        assert!(!missing.exists());
    }

    #[test]
    fn test_dns_batch_restore_records_only_failing_adapters() {
        use crate::models::DnsSnapshotEntry;
        use crate::network::DnsBatchTarget;

        let entries = vec![
            DnsSnapshotEntry {
                interface_alias: "Ethernet".to_string(),
                interface_guid: "11111111-1111-1111-1111-111111111111".to_string(),
                address_family: "IPv4".to_string(),
                server_addresses: vec!["1.1.1.1".to_string()],
                automatic: false,
                owners: vec!["dns_cf".to_string()],
            },
            DnsSnapshotEntry {
                interface_alias: "Wi-Fi".to_string(),
                interface_guid: "22222222-2222-2222-2222-222222222222".to_string(),
                address_family: "IPv4".to_string(),
                server_addresses: vec![],
                automatic: true,
                owners: vec!["dns_gg".to_string()],
            },
            DnsSnapshotEntry {
                interface_alias: "USB-LAN".to_string(),
                interface_guid: "33333333-3333-3333-3333-333333333333".to_string(),
                address_family: "IPv4".to_string(),
                server_addresses: vec!["9.9.9.9".to_string()],
                automatic: false,
                owners: vec!["dns_quad9".to_string()],
            },
        ];

        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_dns_entries_with(
            &entries,
            |_| true,
            |entry| {
                let index = match entry.interface_alias.as_str() {
                    "Ethernet" => 12,
                    "Wi-Fi" => 19,
                    "USB-LAN" => 24,
                    _ => unreachable!(),
                };
                Ok(DnsBatchTarget {
                    index,
                    automatic: entry.automatic,
                    servers: entry.server_addresses.clone(),
                })
            },
            |targets| {
                assert_eq!(targets.len(), 3);
                vec![
                    Ok(()),
                    Err(TweakError::Network(
                        "Wi-Fi adapter disconnected".to_string(),
                    )),
                    Ok(()),
                ]
            },
            &mut failed_keys,
            &mut errors,
        );

        assert!(!failed_keys.contains("dns_cf"));
        assert!(failed_keys.contains("dns_gg"));
        assert!(!failed_keys.contains("dns_quad9"));
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("DNS restore error for Wi-Fi"));
        assert!(errors[0].contains("Wi-Fi adapter disconnected"));
    }

    #[test]
    fn test_list_snapshots_verifies_dir_once_and_checks_wal() {
        use crate::models::{
            AppxSnapshotEntry, BcdSnapshotEntry, DnsSnapshotEntry, DohSnapshotEntry, PowerSnapshot,
            RegistrySnapshotEntry, ServiceSnapshotEntry, TcpGlobalSnapshotEntry,
        };

        let dir = tempfile::tempdir().unwrap();
        let snap_dir = dir.path().join("snapshots");
        let _journal = Journal::new(Some(snap_dir.clone())).unwrap();

        // 1. Valid snapshot with rich body and a corrupt WAL sidecar
        let mut rich = Snapshot {
            version: 3,
            created_at: "2026-12-09T10:00:00Z".to_string(),
            status: "PartiallyRestored".to_string(),
            options: vec!["telemetry".to_string(), "gamemode".to_string()],
            restored_keys: vec!["gamemode".to_string()],
            notes: vec!["rich body".to_string()],
            ..Default::default()
        };
        rich.registry.insert(
            r"hkcu:\software\test|val".to_string(),
            RegistrySnapshotEntry {
                path: r"HKCU:\Software\Test".to_string(),
                name: "Val".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(1)),
                owners: vec!["telemetry".to_string()],
            },
        );
        rich.services.insert(
            "DiagTrack".to_string(),
            ServiceSnapshotEntry {
                name: "DiagTrack".to_string(),
                start_mode: "2".to_string(),
                status: "Running".to_string(),
                has_delayed_auto_start: false,
                delayed_auto_start: 0,
                owners: vec!["telemetry".to_string()],
            },
        );
        rich.dns.insert(
            "Ethernet".to_string(),
            DnsSnapshotEntry {
                interface_alias: "Ethernet".to_string(),
                interface_guid: "11111111-1111-1111-1111-111111111111".to_string(),
                address_family: "IPv4".to_string(),
                automatic: true,
                server_addresses: vec![],
                owners: vec!["telemetry".to_string()],
            },
        );
        rich.doh.insert(
            "1.1.1.1".to_string(),
            DohSnapshotEntry {
                server_address: "1.1.1.1".to_string(),
                doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
                auto_upgrade: true,
                allow_fallback_to_udp: false,
                exists: true,
                owners: vec!["telemetry".to_string()],
            },
        );
        rich.bcd.insert(
            "disabledynamictick".to_string(),
            BcdSnapshotEntry {
                name: "disabledynamictick".to_string(),
                exists: false,
                value: None,
                owners: vec!["telemetry".to_string()],
            },
        );
        rich.appx.insert(
            "Microsoft.XboxApp".to_string(),
            AppxSnapshotEntry {
                package_name: "Microsoft.XboxApp".to_string(),
                package_family_name: "Microsoft.XboxApp_8wekyb3d8bbwe".to_string(),
                is_provisioned: false,
                manifest_path: None,
                owners: vec!["telemetry".to_string()],
            },
        );
        rich.power = Some(PowerSnapshot {
            scheme: "381b4222-f694-41f0-9685-ff5bb260df2e".to_string(),
            created_schemes: vec![],
            settings: IndexMap::new(),
            owners: vec!["telemetry".to_string()],
        });
        rich.tcp = Some(TcpGlobalSnapshotEntry {
            autotuninglevel: "normal".to_string(),
            ecncapability: "disabled".to_string(),
            rss: "enabled".to_string(),
            congestionprovider: "default".to_string(),
            owners: vec!["telemetry".to_string()],
        });

        let rich_path = snap_dir.join("snapshot_20261209_100000.json");
        fs::write(&rich_path, serde_json::to_string_pretty(&rich).unwrap()).unwrap();
        fs::write(Journal::wal_path_for(&rich_path), b"{ not valid wal json\n").unwrap();

        // 2. UTF-8 BOM prefixed valid snapshot
        let mut bom_snap = Snapshot {
            version: 3,
            created_at: "2026-12-08T10:00:00Z".to_string(),
            status: "Completed".to_string(),
            options: vec!["stickykeys".to_string(), "cleanup".to_string()],
            ..Default::default()
        };
        bom_snap.registry.insert(
            r"hkcu:\control panel\accessibility\stickykeys|flags".to_string(),
            RegistrySnapshotEntry {
                path: r"HKCU:\Control Panel\Accessibility\StickyKeys".to_string(),
                name: "Flags".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("String".to_string()),
                value: Some(serde_json::json!("510")),
                owners: vec!["stickykeys".to_string()],
            },
        );
        let mut bom_bytes = b"\xef\xbb\xbf".to_vec();
        bom_bytes.extend_from_slice(serde_json::to_string(&bom_snap).unwrap().as_bytes());
        fs::write(snap_dir.join("snapshot_20261208_100000.json"), bom_bytes).unwrap();

        // 3. Empty file
        fs::write(snap_dir.join("snapshot_20261207_100000.json"), b"").unwrap();

        // 4. Valid header followed by truncated/malformed JSON body
        fs::write(
            snap_dir.join("snapshot_20261206_100000.json"),
            br#"{"Version":3,"CreatedAt":"2026-12-06T10:00:00Z","Status":"Completed","Options":["telemetry"],"Registry":{"k":{"Path":"#,
        )
        .unwrap();

        // 5. Oversized snapshot (> 16 MiB MAX_SNAPSHOT_BYTES)
        let mut oversized =
            br#"{"Version":3,"CreatedAt":"2026-12-05T10:00:00Z","Status":"Completed","Options":[],"Notes":[""#.to_vec();
        oversized.resize(MAX_SNAPSHOT_BYTES as usize + 64, b'a');
        oversized.extend_from_slice(br#""]}"#);
        fs::write(snap_dir.join("snapshot_20261205_100000.json"), oversized).unwrap();

        crate::snapshot_security::reset_test_security_counters();
        let list = Journal::list_snapshots_in_dir(&snap_dir).unwrap();

        assert_eq!(
            crate::snapshot_security::test_dir_verify_count(),
            1,
            "list_snapshots_in_dir must verify the parent directory once per batch"
        );
        assert_eq!(
            crate::snapshot_security::test_wal_open_attempt_count(),
            2,
            "list_snapshots_in_dir must check the optional WAL for each valid header"
        );

        assert_eq!(list.len(), 5);

        // Descending order: 20261209 -> 20261208 -> 20261207 -> 20261206 -> 20261205
        assert_eq!(list[0].filename, "snapshot_20261209_100000.json");
        assert!(list[0].is_corrupt());
        assert_eq!(list[0].status, "Corrupt");
        assert!(list[0].error.is_some());
        assert!(list[0].pending_keys.is_empty());

        assert_eq!(list[1].filename, "snapshot_20261208_100000.json");
        assert!(!list[1].is_corrupt());
        assert_eq!(list[1].version, Some(3));
        assert_eq!(list[1].status, "Completed");
        assert_eq!(list[1].pending_keys, vec!["stickykeys"]);

        assert_eq!(list[2].filename, "snapshot_20261207_100000.json");
        assert!(list[2].is_corrupt());
        assert_eq!(list[2].status, "Corrupt");

        assert_eq!(list[3].filename, "snapshot_20261206_100000.json");
        assert!(list[3].is_corrupt());
        assert_eq!(list[3].status, "Corrupt");

        assert_eq!(list[4].filename, "snapshot_20261205_100000.json");
        assert!(list[4].is_corrupt());
        assert_eq!(list[4].status, "Corrupt");
        assert!(list[4]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("exceeds maximum allowed size")));
    }

    #[test]
    fn test_compact_overlap_index_covers_all_resource_types_and_flags() {
        use crate::models::{
            AppxSnapshotEntry, BcdSnapshotEntry, DnsSnapshotEntry, DohSnapshotEntry,
            PowerSettingEntry, PowerSnapshot, RegistrySnapshotEntry, ServiceSnapshotEntry,
            TcpGlobalSnapshotEntry,
        };

        let sel = ["opt_a".to_string()];
        let selected_keys: HashSet<&str> = sel.iter().map(String::as_str).collect();

        // Empty failed v3 batch must NOT block full restore
        let empty_failed = Snapshot {
            version: 3,
            status: "CompletedWithErrors".to_string(),
            options: vec![],
            ..Default::default()
        };
        let empty_failed_idx = NewerSnapshotOverlapIndex::from_snapshot(&empty_failed);
        assert!(Journal::check_newer_snapshot_overlap(
            &Snapshot::default(),
            &empty_failed_idx,
            "newer.json",
            &[],
            &HashSet::new(),
        )
        .is_ok());

        // Legacy v2 snapshot must block selective restore
        let legacy_v2 = Snapshot {
            version: 2,
            status: "Completed".to_string(),
            options: vec!["other".to_string()],
            ..Default::default()
        };
        let legacy_idx = NewerSnapshotOverlapIndex::from_snapshot(&legacy_v2);
        let err = Journal::check_newer_snapshot_overlap(
            &Snapshot::default(),
            &legacy_idx,
            "newer_v2.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("Restore newer snapshot first: newer_v2.json"));

        // 1. Registry overlap (mixed case, forward slashes, Registry:: prefix)
        let mut older = Snapshot::default();
        older.registry.insert(
            canonical_registry_id(r"HKCU:\Software\WinTweak", "ValueA"),
            RegistrySnapshotEntry {
                path: r"HKCU:\Software\WinTweak".to_string(),
                name: "ValueA".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(1)),
                owners: vec!["opt_a".to_string()],
            },
        );
        let mut newer = Snapshot {
            status: "Completed".to_string(),
            ..Default::default()
        };
        newer.registry.insert(
            r"Registry::HKCU:/SOFTWARE/WINTWEAK|valuea".to_string(),
            RegistrySnapshotEntry {
                path: r"HKCU:\Software\WinTweak".to_string(),
                name: "valuea".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(2)),
                owners: vec!["opt_b".to_string()],
            },
        );
        let idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string()
        .contains("(Registry)"));
        newer.restored_keys.push("opt_b".to_string());
        let restored_idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &restored_idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .is_ok());

        // 2. Service overlap (case-insensitive)
        let mut older = Snapshot::default();
        older.services.insert(
            "DiagTrack".to_string(),
            ServiceSnapshotEntry {
                name: "DiagTrack".to_string(),
                start_mode: "2".to_string(),
                status: "Running".to_string(),
                has_delayed_auto_start: false,
                delayed_auto_start: 0,
                owners: vec!["opt_a".to_string()],
            },
        );
        let mut newer = Snapshot {
            status: "Completed".to_string(),
            ..Default::default()
        };
        newer.services.insert(
            "diagtrack".to_string(),
            ServiceSnapshotEntry {
                name: "diagtrack".to_string(),
                start_mode: "4".to_string(),
                status: "Stopped".to_string(),
                has_delayed_auto_start: false,
                delayed_auto_start: 0,
                owners: vec!["opt_b".to_string()],
            },
        );
        let idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string()
        .contains("(Service DiagTrack)"));

        // 3. BCD overlap
        let mut older = Snapshot::default();
        older.bcd.insert(
            "disabledynamictick".to_string(),
            BcdSnapshotEntry {
                name: "disabledynamictick".to_string(),
                exists: false,
                value: None,
                owners: vec!["opt_a".to_string()],
            },
        );
        let mut newer = Snapshot {
            status: "Completed".to_string(),
            ..Default::default()
        };
        newer.bcd.insert(
            "DisableDynamicTick".to_string(),
            BcdSnapshotEntry {
                name: "DisableDynamicTick".to_string(),
                exists: true,
                value: Some("Yes".to_string()),
                owners: vec!["opt_b".to_string()],
            },
        );
        let idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string()
        .contains("(BCD disabledynamictick)"));

        // 4. DNS overlap by GUID (even when alias differs)
        let mut older = Snapshot::default();
        older.dns.insert(
            "Ethernet".to_string(),
            DnsSnapshotEntry {
                interface_alias: "Ethernet".to_string(),
                interface_guid: "{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}".to_string(),
                address_family: "IPv4".to_string(),
                automatic: true,
                server_addresses: vec![],
                owners: vec!["opt_a".to_string()],
            },
        );
        let mut newer = Snapshot {
            status: "Completed".to_string(),
            ..Default::default()
        };
        newer.dns.insert(
            "RenamedNIC".to_string(),
            DnsSnapshotEntry {
                interface_alias: "RenamedNIC".to_string(),
                interface_guid: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".to_string(),
                address_family: "IPv4".to_string(),
                automatic: false,
                server_addresses: vec!["1.1.1.1".to_string()],
                owners: vec!["opt_b".to_string()],
            },
        );
        let idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string()
        .contains("(DNS Ethernet)"));

        // 5. AppX overlap (matched via package_family_name)
        let mut older = Snapshot::default();
        older.appx.insert(
            "pkg".to_string(),
            AppxSnapshotEntry {
                package_name: "Microsoft.XboxApp_8wekyb3d8bbwe".to_string(),
                package_family_name: "Microsoft.XboxApp_8wekyb3d8bbwe".to_string(),
                is_provisioned: false,
                manifest_path: None,
                owners: vec!["opt_a".to_string()],
            },
        );
        let mut newer = Snapshot {
            status: "Completed".to_string(),
            ..Default::default()
        };
        newer.appx.insert(
            "other_key".to_string(),
            AppxSnapshotEntry {
                package_name: "Microsoft.XboxApp".to_string(),
                package_family_name: "microsoft.xboxapp_8wekyb3d8bbwe".to_string(),
                is_provisioned: false,
                manifest_path: None,
                owners: vec!["opt_b".to_string()],
            },
        );
        let idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string()
        .contains("(AppX Microsoft.XboxApp_8wekyb3d8bbwe)"));

        // 6. TCP overlap
        let older = Snapshot {
            tcp: Some(TcpGlobalSnapshotEntry {
                autotuninglevel: "normal".to_string(),
                ecncapability: "disabled".to_string(),
                rss: "enabled".to_string(),
                congestionprovider: "default".to_string(),
                owners: vec!["opt_a".to_string()],
            }),
            ..Default::default()
        };
        let newer = Snapshot {
            status: "Completed".to_string(),
            tcp: Some(TcpGlobalSnapshotEntry {
                autotuninglevel: "disabled".to_string(),
                ecncapability: "disabled".to_string(),
                rss: "enabled".to_string(),
                congestionprovider: "default".to_string(),
                owners: vec!["opt_b".to_string()],
            }),
            ..Default::default()
        };
        let idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string()
        .contains("(TCP Global Settings)"));

        // 7. Power overlap via setting owners
        let mut older_settings = IndexMap::new();
        older_settings.insert(
            "s1".to_string(),
            PowerSettingEntry {
                scheme_guid: SCHEME_A.to_string(),
                subgroup_guid: crate::power::SUB_PROCESSOR.to_string(),
                setting_guid: crate::power::CPMINCORES.to_string(),
                ac_value_index: Some(10),
                dc_value_index: Some(10),
                exists: true,
                owners: vec!["opt_a".to_string()],
            },
        );
        let older = Snapshot {
            power: Some(PowerSnapshot {
                scheme: SCHEME_A.to_string(),
                created_schemes: vec![],
                settings: older_settings,
                owners: vec![],
            }),
            ..Default::default()
        };
        let mut newer_settings = IndexMap::new();
        newer_settings.insert(
            "s2".to_string(),
            PowerSettingEntry {
                scheme_guid: SCHEME_B.to_string(),
                subgroup_guid: crate::power::SUB_PROCESSOR.to_string(),
                setting_guid: crate::power::CPMAXCORES.to_string(),
                ac_value_index: Some(100),
                dc_value_index: Some(100),
                exists: true,
                owners: vec!["opt_b".to_string()],
            },
        );
        let newer = Snapshot {
            status: "Completed".to_string(),
            power: Some(PowerSnapshot {
                scheme: SCHEME_B.to_string(),
                created_schemes: vec![],
                settings: newer_settings,
                owners: vec![],
            }),
            ..Default::default()
        };
        let idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string()
        .contains("(Power policy changes)"));

        // 8. DoH overlap
        let mut older = Snapshot::default();
        older.doh.insert(
            "1.1.1.1".to_string(),
            DohSnapshotEntry {
                server_address: "1.1.1.1".to_string(),
                doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
                auto_upgrade: true,
                allow_fallback_to_udp: false,
                exists: true,
                owners: vec!["opt_a".to_string()],
            },
        );
        let mut newer = Snapshot {
            status: "Completed".to_string(),
            ..Default::default()
        };
        newer.doh.insert(
            "1.1.1.1".to_string(),
            DohSnapshotEntry {
                server_address: "1.1.1.1".to_string(),
                doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
                auto_upgrade: false,
                allow_fallback_to_udp: true,
                exists: true,
                owners: vec!["opt_b".to_string()],
            },
        );
        let idx = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &idx,
            "newer.json",
            &sel,
            &selected_keys,
        )
        .unwrap_err()
        .to_string()
        .contains("(DoH 1.1.1.1)"));
    }

    #[test]
    fn test_revert_verifies_dir_once_and_probes_wal_for_each_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let snap_dir = tmp.path().join("snapshots");
        let journal = Journal::new(Some(snap_dir.clone())).unwrap();

        let src = tmp.path().join("demo.lnk");
        let dst = tmp.path().join("demo.lnk.disabled");
        fs::write(&dst, b"demo").unwrap();

        let mut older = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["startup".to_string()],
            ..Default::default()
        };
        older.file_moves.insert(
            "demo".to_string(),
            crate::models::FileMoveSnapshotEntry {
                source: src.to_string_lossy().to_string(),
                destination: dst.to_string_lossy().to_string(),
                owners: vec!["startup".to_string()],
            },
        );
        let newer = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["telemetry".to_string()],
            ..Default::default()
        };

        fs::write(
            snap_dir.join("snapshot_20261208_100000.json"),
            serde_json::to_string_pretty(&older).unwrap(),
        )
        .unwrap();
        fs::write(
            snap_dir.join("snapshot_20261209_100000.json"),
            serde_json::to_string_pretty(&newer).unwrap(),
        )
        .unwrap();

        crate::snapshot_security::reset_test_security_counters();
        let restored = journal
            .revert_with_startup_dir(&["startup".to_string()], tmp.path())
            .unwrap();
        assert_eq!(restored, 1);
        assert!(src.exists());
        assert_eq!(
            crate::snapshot_security::test_dir_verify_count(),
            1,
            "revert_inner must verify self.snapshot_dir once per revert"
        );
        assert_eq!(
            crate::snapshot_security::test_wal_open_attempt_count(),
            2,
            "revert_inner must probe the optional .wal sidecar for each snapshot read"
        );
    }

    #[test]
    fn test_revert_replays_present_wal_sidecar_with_single_dir_verify() {
        let tmp = tempfile::tempdir().unwrap();
        let snap_dir = tmp.path().join("snapshots");
        let src = tmp.path().join("wal_demo.lnk");
        let dst = tmp.path().join("wal_demo.lnk.disabled");
        fs::write(&dst, b"wal_demo").unwrap();

        {
            let writer_journal = Journal::new(Some(snap_dir.clone())).unwrap();
            let _path = writer_journal
                .start_snapshot(&["startup".to_string()])
                .unwrap();
            writer_journal.set_current_key(Some("startup".to_string()));
            writer_journal
                .record_file_move(&src.to_string_lossy(), &dst.to_string_lossy())
                .unwrap();
            // Drop without complete_snapshot so the .wal sidecar remains on disk.
        }

        let recovery_journal = Journal::new(Some(snap_dir)).unwrap();
        crate::snapshot_security::reset_test_security_counters();
        let restored = recovery_journal
            .revert_with_startup_dir(&["startup".to_string()], tmp.path())
            .unwrap();
        assert_eq!(restored, 1);
        assert!(src.exists());
        assert_eq!(
            crate::snapshot_security::test_dir_verify_count(),
            1,
            "revert_inner must verify self.snapshot_dir once even when replaying a WAL"
        );
        assert_eq!(
            crate::snapshot_security::test_wal_open_attempt_count(),
            1,
            "revert_inner must open the present .wal sidecar exactly once"
        );
    }

    #[test]
    fn restore_doh_entries_with_batches_and_isolates_owner_failures() {
        let entries = vec![
            crate::models::DohSnapshotEntry {
                server_address: "1.1.1.1".to_string(),
                exists: true,
                doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
                auto_upgrade: true,
                allow_fallback_to_udp: false,
                owners: vec!["dns_cf".to_string()],
            },
            crate::models::DohSnapshotEntry {
                server_address: "8.8.8.8".to_string(),
                exists: false,
                doh_template: String::new(),
                auto_upgrade: false,
                allow_fallback_to_udp: false,
                owners: vec!["dns_gg".to_string()],
            },
            crate::models::DohSnapshotEntry {
                server_address: "9.9.9.9".to_string(),
                exists: false,
                doh_template: String::new(),
                auto_upgrade: false,
                allow_fallback_to_udp: false,
                owners: vec!["dns_quad9".to_string()],
            },
        ];

        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();
        let mut batch_calls = 0usize;

        restore_doh_entries_with(
            entries,
            |owners| !owners.iter().any(|o| o == "dns_quad9"),
            |pending| {
                batch_calls += 1;
                assert_eq!(pending.len(), 2);
                vec![
                    Ok(()),
                    Err(TweakError::Network("DoH remove failed".to_string())),
                ]
            },
            &mut failed_keys,
            &mut errors,
        );

        assert_eq!(batch_calls, 1);
        assert!(!failed_keys.contains("dns_cf"));
        assert!(failed_keys.contains("dns_gg"));
        assert!(!failed_keys.contains("dns_quad9"));
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("DoH restore error for 8.8.8.8"));
        assert!(errors[0].contains("DoH remove failed"));
    }

    #[test]
    fn journal_tweak_write_tracking_flags_behave_accurately() {
        let journal = Journal::new_dry_run();
        journal.reset_tweak_write_tracking();
        assert!(!journal.completed_only_verified_reg_writes());

        journal.record_applied_tcp_params(&[("rss", "enabled")]);
        assert!(!journal.completed_only_verified_reg_writes());

        journal.reset_tweak_write_tracking();
        assert!(!journal.completed_only_verified_reg_writes());
    }

    #[test]
    fn test_overlap_barrier_keeps_shared_pending_owners_together() {
        let mut older = Snapshot::default();
        for (name, owners) in [
            ("Shared", vec!["a".to_string(), "b".to_string()]),
            ("Only A", vec!["a".to_string()]),
            ("Independent", vec!["independent".to_string()]),
        ] {
            let entry = RegistrySnapshotEntry {
                path: r"HKCU:\Software\WindowsTweakTool\Fixture".to_string(),
                name: name.to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(1)),
                owners,
            };
            older
                .registry
                .insert(canonical_registry_id(&entry.path, &entry.name), entry);
        }
        let selected: Vec<String> = ["a", "b", "independent"].map(str::to_owned).to_vec();
        let groups = pending_restore_owner_groups(&older, &selected);
        assert_eq!(groups, [vec!["a", "b"], vec!["independent"]]);
        // The newer snapshot overlaps A's private baseline, so B cannot be
        // selected alone and reported restored without applying the shared baseline.
        let mut newer = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["newer".to_string()],
            ..Default::default()
        };
        let (key, baseline) = older
            .registry
            .iter()
            .find(|(_, e)| e.name == "Only A")
            .unwrap();
        let mut baseline = baseline.clone();
        baseline.owners = vec!["newer".to_string()];
        newer.registry.insert(key.clone(), baseline);
        let newer = [TrackedNewerSnapshot::Indexed {
            filename: "snapshot_002.json".to_string(),
            overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&newer)),
        }];
        let disjoint: Vec<&str> = groups
            .into_iter()
            .filter(|group| {
                let selected = group
                    .iter()
                    .map(|key| (*key).to_owned())
                    .collect::<Vec<_>>();
                Journal::check_tracked_restore_overlap(
                    &older,
                    "snapshot_001.json",
                    &selected,
                    &newer,
                )
                .unwrap()
                .is_none()
            })
            .flatten()
            .collect();
        assert_eq!(disjoint, ["independent"]);

        // Selecting only `b` while `a` remains active keeps `b` independent so
        // explicit single-owner selective rollback succeeds while `should_restore`
        // preserves the shared baseline until `a` is reverted.
        let subset: Vec<String> = ["b", "independent"].map(str::to_owned).to_vec();
        assert_eq!(
            pending_restore_owner_groups(&older, &subset),
            [vec!["b"], vec!["independent"]]
        );

        older.restored_keys.push("a".to_string());
        assert_eq!(
            pending_restore_owner_groups(&older, &subset),
            [vec!["b"], vec!["independent"]]
        );
    }

    #[test]
    fn test_dns_target_resolution_error_isolates_absent_adapter_from_active_adapter() {
        use crate::models::DnsSnapshotEntry;
        use crate::network::DnsBatchTarget;

        let entries = vec![
            DnsSnapshotEntry {
                interface_alias: "Ethernet".to_string(),
                interface_guid: "11111111-1111-1111-1111-111111111111".to_string(),
                address_family: "IPv4".to_string(),
                server_addresses: vec!["1.1.1.1".to_string()],
                automatic: false,
                owners: vec!["dns_cf".to_string()],
            },
            DnsSnapshotEntry {
                interface_alias: "USB-Dock".to_string(),
                interface_guid: "22222222-2222-2222-2222-222222222222".to_string(),
                address_family: "IPv4".to_string(),
                server_addresses: vec!["8.8.8.8".to_string()],
                automatic: false,
                owners: vec!["dns_gg".to_string()],
            },
        ];

        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();
        let mut applied_indices = Vec::new();

        restore_dns_entries_with(
            &entries,
            |_| true,
            |entry| {
                if entry.interface_alias == "USB-Dock" {
                    Err(TweakError::Safety(format!(
                        "DNS snapshot references unknown or non-existent network adapter GUID {}",
                        entry.interface_guid
                    )))
                } else {
                    Ok(DnsBatchTarget {
                        index: 12,
                        automatic: entry.automatic,
                        servers: entry.server_addresses.clone(),
                    })
                }
            },
            |targets| {
                applied_indices.extend(targets.iter().map(|t| t.index));
                targets.iter().map(|_| Ok(())).collect()
            },
            &mut failed_keys,
            &mut errors,
        );

        assert_eq!(applied_indices, vec![12]);
        assert!(!failed_keys.contains("dns_cf"));
        assert!(failed_keys.contains("dns_gg"));
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("DNS restore error for USB-Dock"));
        assert!(errors[0].contains("unknown or non-existent network adapter GUID"));
    }

    #[test]
    fn test_dns_overlap_uses_adapter_identity_and_all_pending_records() {
        let a = "11111111-1111-1111-1111-111111111111";
        let b = "22222222-2222-2222-2222-222222222222";
        let entry =
            |alias: &str, guid: &str, owner: Option<&str>| crate::models::DnsSnapshotEntry {
                interface_alias: alias.to_string(),
                interface_guid: guid.to_string(),
                address_family: "IPv4".to_string(),
                automatic: true,
                server_addresses: Vec::new(),
                owners: owner.into_iter().map(str::to_owned).collect(),
            };
        let mut older = Snapshot::default();
        older
            .dns
            .insert("older".to_string(), entry("Wi-Fi", a, Some("older")));
        let mut newer = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            restored_keys: vec!["restored".to_string()],
            ..Default::default()
        };
        let selected = HashSet::from(["older"]);
        let check = |snapshot: &Snapshot| {
            let overlaps = NewerSnapshotOverlapIndex::from_snapshot(snapshot);
            check_newer_snapshot_overlaps(&older, &overlaps, &selected, "newer.json")
        };
        newer.dns.insert(
            "reused_name".to_string(),
            entry("Wi-Fi", b, Some("pending")),
        );
        assert!(check(&newer).is_ok());

        newer
            .dns
            .insert("done".to_string(), entry("Renamed", a, Some("restored")));
        assert!(check(&newer).is_ok());
        newer.dns.insert(
            "same_adapter".to_string(),
            entry("Renamed again", &format!("{{{a}}}"), Some("pending")),
        );
        assert!(check(&newer).is_err());
        newer.dns.get_mut("same_adapter").unwrap().owners.clear();
        assert!(check(&newer).is_err());
    }

    #[test]
    fn test_check_newer_snapshot_overlap_exempts_baseline_free_v3_and_keeps_v2_strict() {
        let older = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["safe".to_string()],
            ..Default::default()
        };
        let empty_selected: HashSet<&str> = HashSet::new();

        // New irreversible-only v3 snapshot (empty options, no baselines) does not block full restore
        let newer_new_irrev = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: Vec::new(),
            ..Default::default()
        };
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_new_irrev),
            "snapshot_newer_new.json",
            &[],
            &empty_selected,
        )
        .is_ok());

        // Legacy v3 snapshot with zero-baseline key in options does not block full restore
        let newer_legacy_irrev = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["cleanup".to_string()],
            ..Default::default()
        };
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_legacy_irrev),
            "snapshot_newer_legacy.json",
            &[],
            &empty_selected,
        )
        .is_ok());

        // Legacy v3 mixed snapshot where all baseline-owning keys are restored does not block
        let mut newer_legacy_mixed = Snapshot {
            version: 3,
            status: "PartiallyRestored".to_string(),
            options: vec!["safe".to_string(), "cleanup".to_string()],
            restored_keys: vec!["safe".to_string()],
            ..Default::default()
        };
        newer_legacy_mixed.registry.insert(
            "hklm\\software\\test|val".to_string(),
            RegistrySnapshotEntry {
                path: r"HKLM:\SOFTWARE\Test".to_string(),
                name: "Val".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(1)),
                owners: vec!["safe".to_string()],
            },
        );
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_legacy_mixed),
            "snapshot_newer_mixed.json",
            &[],
            &empty_selected,
        )
        .is_ok());

        // v3 snapshot with an unrestored baseline MUST still block full restore
        let mut newer_unrestored_v3 = newer_legacy_mixed.clone();
        newer_unrestored_v3.restored_keys.clear();
        newer_unrestored_v3.status = "Completed".to_string();
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_unrestored_v3),
            "snapshot_newer_unrestored.json",
            &[],
            &empty_selected,
        )
        .is_err());

        // v2 snapshot MUST remain strictly blocking even with empty maps
        let newer_v2 = Snapshot {
            version: 2,
            status: "Completed".to_string(),
            options: vec!["cleanup".to_string()],
            ..Default::default()
        };
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_v2),
            "snapshot_newer_v2.json",
            &[],
            &empty_selected,
        )
        .is_err());
    }

    #[test]
    fn test_empty_power_metadata_does_not_block_full_rollback() {
        let older = Snapshot::default();
        let newer = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["cpu_unpark".to_string()],
            power: Some(PowerSnapshot {
                scheme: String::new(),
                created_schemes: Vec::new(),
                settings: IndexMap::new(),
                owners: vec!["cpu_unpark".to_string()],
            }),
            ..Default::default()
        };
        assert!(!newer.key_has_captured_entries("cpu_unpark"));
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer),
            "snapshot_empty_power.json",
            &[],
            &HashSet::new(),
        )
        .is_ok());
    }

    #[test]
    fn test_ownerless_power_scheme_is_pending_after_owned_settings_restore() {
        let mut settings = IndexMap::new();
        settings.insert(
            "setting".to_string(),
            make_setting(SCHEME_A, crate::power::CPMINCORES, true, &["owned"]),
        );
        let mut snapshot = Snapshot {
            version: 3,
            status: "PartiallyRestored".to_string(),
            options: vec!["owned".to_string()],
            restored_keys: vec!["owned".to_string()],
            power: Some(PowerSnapshot {
                scheme: SCHEME_A.to_string(),
                created_schemes: Vec::new(),
                settings,
                owners: Vec::new(),
            }),
            ..Default::default()
        };
        assert!(snapshot_has_unrestored_baseline(&snapshot));
        snapshot.status = "Restored".to_string();
        assert!(!snapshot_has_unrestored_baseline(&snapshot));
    }

    #[test]
    fn test_storage_latency_rollback_baselines_are_allowlisted() {
        let def = crate::catalog::find_tweak("storage_latency")
            .expect("storage_latency must exist in catalog");
        assert!(def.reversible, "storage_latency must be marked reversible");

        let dry = Journal::new_dry_run();
        dry.set_current_key(Some("storage_latency".to_string()));
        (def.apply)(&dry).expect("storage_latency dry-run must succeed");
        let diffs = dry.get_recorded_diffs();
        assert!(
            diffs.iter().any(|d| d.name == "NtfsMemoryUsage"),
            "storage_latency must record NtfsMemoryUsage diff"
        );
        assert!(!diffs.iter().any(|d| d.name == "DisableDeleteNotification"));

        let mut snap = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["storage_latency".to_string()],
            ..Default::default()
        };
        for (name, val) in [
            ("NtfsMemoryUsage", 1u32),
            ("DisableDeleteNotification", 1u32),
        ] {
            snap.registry.insert(
                canonical_registry_id(r"HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem", name),
                RegistrySnapshotEntry {
                    path: r"HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem".to_string(),
                    name: name.to_string(),
                    key_existed: true,
                    exists: true,
                    kind: Some("DWord".to_string()),
                    value: Some(serde_json::json!(val)),
                    owners: vec!["storage_latency".to_string()],
                },
            );
        }
        Journal::validate_snapshot_for_restore(&snap, &["storage_latency".to_string()])
            .expect("Both storage_latency registry entries must pass allowlist validation");
    }

    #[test]
    fn test_wal_replay_keeps_shared_baseline_and_rejects_conflicting_alias() {
        let record = |path: &str, value: u32, owner: &str| WalRecord::Registry {
            id: path.to_string(),
            entry: RegistrySnapshotEntry {
                path: path.to_string(),
                name: "Example".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(value)),
                owners: vec![owner.to_string()],
            },
        };
        let first = record(r"HKCU:\Software\Demo", 1, "first");
        let second = record(r"Registry::HKCU:/software/demo", 1, "second");
        let conflicting = record(r"Registry::HKCU:/software/demo", 2, "third");
        let full_line =
            |record: WalRecord| format!("{}\n", serde_json::to_string(&record).unwrap());
        let mut snapshot = Snapshot::default();
        Journal::replay_wal_bytes(
            &mut snapshot,
            format!("{}{}", full_line(first), full_line(second)).as_bytes(),
        )
        .unwrap();
        let before = snapshot.registry.clone();
        assert_eq!(before.len(), 1);
        assert_eq!(
            before.values().next().unwrap().owners,
            vec!["first", "second"]
        );
        assert!(
            Journal::replay_wal_bytes(&mut snapshot, full_line(conflicting).as_bytes()).is_err()
        );
        assert_eq!(snapshot.registry, before);
    }

    #[test]
    fn test_mid_batch_error_does_not_capture_the_unattempted_suffix() {
        let tmp = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
        let opt = "batch_fixture".to_string();
        let path = journal.start_snapshot(std::slice::from_ref(&opt)).unwrap();
        journal.set_current_key(Some(opt.clone()));
        let entries = ["one", "two", "three"].map(|n| tmp.path().join(n));
        let mut attempts = 0;
        let result = apply_batch_in_order(&entries, |target| {
            let source = target.to_str().unwrap();
            let moved = target.with_extension("disabled");
            journal.record_file_move(source, moved.to_str().unwrap())?;
            attempts += 1;
            if attempts == 2 {
                return Err(TweakError::Journal("fixture write failed".to_string()));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(attempts, 2);
        assert_eq!(journal.wal_flush_count(), 2);

        let replayed = Journal::read_json_snapshot(&path).unwrap();
        for attempted in &entries[..2] {
            let baseline = &replayed.file_moves[attempted.to_str().unwrap()];
            assert_eq!(baseline.owners.as_slice(), std::slice::from_ref(&opt));
        }
        assert!(!replayed
            .file_moves
            .contains_key(entries[2].to_str().unwrap()));
    }

    #[test]
    fn test_wal_capture_error_cannot_promote_undurable_baseline() {
        let tmp = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
        let path = journal.start_snapshot(&["fixture".to_string()]).unwrap();
        let first = tmp.path().join("first");
        let second = tmp.path().join("second");
        journal
            .record_file_move(first.to_str().unwrap(), "first.disabled")
            .unwrap();
        {
            let mut active = journal.active_snapshot.lock().unwrap();
            active.as_mut().unwrap().wal_synced_len = MAX_SNAPSHOT_BYTES;
        }
        assert!(journal
            .record_file_move(second.to_str().unwrap(), "second.disabled")
            .is_err());
        assert!(journal.complete_snapshot("Completed", &[]).is_err());
        journal.abort_snapshot();

        let recovered = Journal::read_json_snapshot(&path).unwrap();
        assert!(recovered.file_moves.contains_key(first.to_str().unwrap()));
        assert!(!recovered.file_moves.contains_key(second.to_str().unwrap()));
    }

    #[test]
    fn test_complete_snapshot_restores_status_and_notes_on_write_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let snap_dir = tmp.path().join("snapshots");
        let journal = Journal::new(Some(snap_dir.clone())).unwrap();
        let opt = "complete_rollback_test".to_string();
        let _snap_path = journal.start_snapshot(std::slice::from_ref(&opt)).unwrap();

        // Point active path at a non-existent directory so write_snapshot_to_disk fails.
        {
            let mut active = journal
                .active_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let state = active.as_mut().unwrap();
            state.snapshot.notes.push("existing_note".to_string());
            state.path = tmp.path().join("missing_dir").join("snapshot.json");
        }

        let err = journal.complete_snapshot("Completed", &["new_note".to_string()]);
        assert!(err.is_err());

        let active = journal
            .active_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let state = active.as_ref().unwrap();
        assert_eq!(state.snapshot.status, "InProgress");
        assert_eq!(state.snapshot.notes, vec!["existing_note".to_string()]);
    }

    #[test]
    fn test_dry_run_journal_reuses_read_cache_across_overlapping_tweaks() {
        let cache = Arc::new(Mutex::new(RegistryReadCache::new()));
        let path_a = "HKCU:\\Software\\Win10TweakTool_DryRunCacheTest";
        let path_b = "HKEY_CURRENT_USER/software/win10tweaktool_dryruncachetest";
        cache.lock().unwrap().insert_test_value(
            path_a,
            "SampleVal",
            (true, Some(("DWord".to_string(), serde_json::json!(1)))),
        );

        let journal = Journal::new_dry_run_with_cache(Arc::clone(&cache));
        journal.set_current_key(Some("tweak_one".to_string()));
        journal
            .set_reg(path_a, "SampleVal", &serde_json::json!(1), "DWord")
            .unwrap();

        let diffs = journal.get_recorded_diffs();
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].current_value, Some(serde_json::json!(1)));
        assert!(!diffs[0].will_change);

        // Second tweak writing a different value via a different path spelling reuses cached baseline
        journal.set_current_key(Some("tweak_two".to_string()));
        journal
            .set_reg(path_b, "sampleval", &serde_json::json!(0), "DWord")
            .unwrap();
        let diffs = journal.get_recorded_diffs();
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].tweak_key, "tweak_two");
        assert_eq!(diffs[0].current_value, Some(serde_json::json!(1)));
        assert_eq!(diffs[0].proposed_value, serde_json::json!(0));
        assert!(diffs[0].will_change);

        // Delete on the same canonical target reuses the recorded baseline without new registry reads
        journal.set_current_key(Some("tweak_three".to_string()));
        journal.remove_reg_value(path_b, "SampleVal").unwrap();
        let diffs = journal.get_recorded_diffs();
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].kind, "DeleteValue");
        assert_eq!(diffs[0].current_value, Some(serde_json::json!(1)));
        assert!(diffs[0].will_change);
        assert_eq!(cache.lock().unwrap().cached_key_count(), 0);
        assert_eq!(cache.lock().unwrap().cached_value_count(), 1);
    }

    #[test]
    fn test_has_unrestored_owner_treats_empty_owners_as_unrestored() {
        let empty_restored: HashSet<&str> = HashSet::new();
        let restored: HashSet<&str> = HashSet::from(["startup", "telemetry"]);

        assert!(has_unrestored_owner(&[], &empty_restored));
        assert!(has_unrestored_owner(&[], &restored));
        assert!(!has_unrestored_owner(&["startup".to_string()], &restored));
        assert!(has_unrestored_owner(
            &["startup".to_string(), "other".to_string()],
            &restored
        ));
    }

    #[test]
    fn test_check_newer_snapshot_overlap_blocks_unowned_entries_unless_newer_restored() {
        use crate::models::{canonical_registry_id, RegistrySnapshotEntry, TcpGlobalSnapshotEntry};

        let reg_path = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled";
        let reg_name = "WinTweakTest_UnownedOverlap";
        let reg_id = canonical_registry_id(reg_path, reg_name);

        let mut older = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["startup".to_string()],
            ..Default::default()
        };
        older.registry.insert(
            reg_id.clone(),
            RegistrySnapshotEntry {
                path: reg_path.to_string(),
                name: reg_name.to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(1)),
                owners: vec!["startup".to_string()],
            },
        );

        let mut newer = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec![],
            ..Default::default()
        };
        newer.registry.insert(
            reg_id,
            RegistrySnapshotEntry {
                path: reg_path.to_string(),
                name: reg_name.to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(2)),
                owners: vec![],
            },
        );

        let keys = vec!["startup".to_string()];
        let selected_keys: HashSet<&str> = HashSet::from(["startup"]);

        let err = Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer),
            "snapshot_newer.json",
            &keys,
            &selected_keys,
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("Restore newer dependent options first: snapshot_newer.json (Registry)"),
            "Unexpected error: {err}"
        );

        // Once the newer snapshot is marked Restored, its unowned entries must not block.
        let mut completed_ownerless = newer.clone();
        completed_ownerless.status = "PartiallyRestored".to_string();
        completed_ownerless.ownerless_reversible_restored = true;
        completed_ownerless.appx.insert(
            "fixture".to_string(),
            crate::models::AppxSnapshotEntry {
                package_name: "fixture".to_string(),
                package_family_name: "fixture".to_string(),
                is_provisioned: true,
                manifest_path: None,
                owners: Vec::new(),
            },
        );
        let mut completed_ownerless: Snapshot =
            serde_json::from_slice(&serde_json::to_vec(&completed_ownerless).unwrap()).unwrap();
        Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&completed_ownerless),
            "snapshot_newer.json",
            &keys,
            &selected_keys,
        )
        .unwrap();

        // A completed alias must not conceal a second still-pending owner.
        let mut pending_alias = completed_ownerless
            .registry
            .values()
            .next()
            .unwrap()
            .clone();
        pending_alias.path = pending_alias.path.to_ascii_lowercase();
        pending_alias.owners = vec!["newer_pending".to_string()];
        completed_ownerless
            .registry
            .insert("pending_alias".to_string(), pending_alias);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&completed_ownerless),
            "snapshot_newer.json",
            &keys,
            &selected_keys,
        )
        .is_err());

        let mut newer_restored = newer.clone();
        newer_restored.status = "Restored".to_string();
        Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_restored),
            "snapshot_newer.json",
            &keys,
            &selected_keys,
        )
        .unwrap();

        // Also verify unowned TCP and Power entries block selective restore of overlapping older entries.
        let older_tcp = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["tcp_opt".to_string()],
            tcp: Some(TcpGlobalSnapshotEntry {
                autotuninglevel: "normal".to_string(),
                ecncapability: "disabled".to_string(),
                rss: "enabled".to_string(),
                congestionprovider: "default".to_string(),
                owners: vec!["tcp_opt".to_string()],
            }),
            ..Default::default()
        };
        let newer_tcp = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec![],
            tcp: Some(TcpGlobalSnapshotEntry {
                autotuninglevel: "disabled".to_string(),
                ecncapability: "disabled".to_string(),
                rss: "enabled".to_string(),
                congestionprovider: "default".to_string(),
                owners: vec![],
            }),
            ..Default::default()
        };
        let tcp_keys = vec!["tcp_opt".to_string()];
        let tcp_selected: HashSet<&str> = HashSet::from(["tcp_opt"]);
        let tcp_err = Journal::check_newer_snapshot_overlap(
            &older_tcp,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_tcp),
            "snapshot_newer_tcp.json",
            &tcp_keys,
            &tcp_selected,
        )
        .unwrap_err();
        assert!(
            tcp_err
                .to_string()
                .contains("Restore newer dependent options first: snapshot_newer_tcp.json (TCP Global Settings)"),
            "Unexpected TCP error: {tcp_err}"
        );

        let older_power = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["cpu_unpark".to_string()],
            power: Some(PowerSnapshot {
                scheme: SCHEME_A.to_string(),
                created_schemes: vec![],
                settings: IndexMap::new(),
                owners: vec!["cpu_unpark".to_string()],
            }),
            ..Default::default()
        };
        let newer_power = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec![],
            power: Some(PowerSnapshot {
                scheme: SCHEME_A.to_string(),
                created_schemes: vec![],
                settings: IndexMap::new(),
                owners: vec![],
            }),
            ..Default::default()
        };
        let power_keys = vec!["cpu_unpark".to_string()];
        let power_selected: HashSet<&str> = HashSet::from(["cpu_unpark"]);
        let power_err = Journal::check_newer_snapshot_overlap(
            &older_power,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_power),
            "snapshot_newer_power.json",
            &power_keys,
            &power_selected,
        )
        .unwrap_err();
        assert!(
            power_err
                .to_string()
                .contains("Restore newer dependent options first: snapshot_newer_power.json (Power policy changes)"),
            "Unexpected Power error: {power_err}"
        );
        let mut empty_power = newer_power.clone();
        empty_power.power.as_mut().unwrap().scheme.clear();
        Journal::check_newer_snapshot_overlap(
            &older_power,
            &NewerSnapshotOverlapIndex::from_snapshot(&empty_power),
            "snapshot_newer_power.json",
            &power_keys,
            &power_selected,
        )
        .unwrap();

        let mut completed_power = newer_power;
        completed_power.ownerless_reversible_restored = true;
        Journal::check_newer_snapshot_overlap(
            &older_power,
            &NewerSnapshotOverlapIndex::from_snapshot(&completed_power),
            "snapshot_newer_power.json",
            &power_keys,
            &power_selected,
        )
        .unwrap();
    }

    #[test]
    fn test_completed_ownerless_reversible_work_does_not_block_older_restore() {
        let mut snapshot = Snapshot {
            version: 3,
            status: "PartiallyRestored".to_string(),
            options: vec!["provisioned_app".to_string()],
            ..Default::default()
        };
        snapshot.file_moves.insert(
            "fixture".to_string(),
            crate::models::FileMoveSnapshotEntry {
                source: "fixture.lnk".to_string(),
                destination: "fixture.lnk.disabled".to_string(),
                owners: Vec::new(),
            },
        );
        snapshot.appx.insert(
            "package".to_string(),
            crate::models::AppxSnapshotEntry {
                package_name: "fixture".to_string(),
                package_family_name: "fixture".to_string(),
                is_provisioned: true,
                manifest_path: None,
                owners: vec!["provisioned_app".to_string()],
            },
        );
        assert!(snapshot.has_pending_ownerless_reversible());
        assert!(!has_only_irreversible_provisioned_pending(&snapshot));
        snapshot.ownerless_reversible_restored = true;
        let reloaded: Snapshot =
            serde_json::from_slice(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
        assert!(!reloaded.has_pending_ownerless_reversible());
        assert!(has_only_irreversible_provisioned_pending(&reloaded));
        let mut older = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["older_package".to_string()],
            ..Default::default()
        };
        let mut registration = reloaded.appx["package"].clone();
        registration.is_provisioned = false;
        registration.owners = vec!["older_package".to_string()];
        older
            .appx
            .insert("fixture".to_string(), registration.clone());
        let keys = vec!["older_package".to_string()];
        let selected = HashSet::from(["older_package"]);
        Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&reloaded),
            "snapshot_newer.json",
            &keys,
            &selected,
        )
        .unwrap();

        // A genuinely pending user registration still blocks, even though
        // the preceding provisioned record names the same package.
        let mut newer_with_registration = reloaded;
        registration.owners = vec!["newer_package".to_string()];
        newer_with_registration
            .appx
            .insert("different_storage_key".to_string(), registration);
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&newer_with_registration),
            "snapshot_newer.json",
            &keys,
            &selected,
        )
        .is_err());
    }

    #[test]
    fn test_has_only_irreversible_provisioned_pending_and_overlap_checks() {
        use crate::models::AppxSnapshotEntry;

        let mut provisioned_only = Snapshot {
            status: "Completed".to_string(),
            options: vec!["provisioned_app".to_string()],
            ..Default::default()
        };
        provisioned_only.appx.insert(
            "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe".to_string(),
            AppxSnapshotEntry {
                package_name: "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe".to_string(),
                package_family_name: "Microsoft.BingNews".to_string(),
                is_provisioned: true,
                manifest_path: None,
                owners: vec!["provisioned_app".to_string()],
            },
        );
        assert!(has_only_irreversible_provisioned_pending(&provisioned_only));

        // Mixed snapshot with pending reversible registry entry is NOT provisioned-only
        let mut mixed = provisioned_only.clone();
        mixed.options.push("telemetry".to_string());
        mixed.registry.insert(
            "hkcu\\software\\test|val".to_string(),
            RegistrySnapshotEntry {
                path: r"HKCU:\Software\Test".to_string(),
                name: "Val".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(1)),
                owners: vec!["telemetry".to_string()],
            },
        );
        assert!(!has_only_irreversible_provisioned_pending(&mixed));

        // Once the reversible key is restored, only irreversible provisioned entries remain
        mixed.restored_keys.push("telemetry".to_string());
        mixed.status = "PartiallyRestored".to_string();
        assert!(has_only_irreversible_provisioned_pending(&mixed));

        // Newer snapshot with only irreversible provisioned entries must not block full rollback
        let older = Snapshot {
            status: "Completed".to_string(),
            options: vec!["older_opt".to_string()],
            ..Default::default()
        };
        let empty_selected: HashSet<&str> = HashSet::new();
        assert!(Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&mixed),
            "snapshot_20261210_000001.json",
            &[],
            &empty_selected,
        )
        .is_ok());

        // Newer snapshot with an unrestored reversible entry still blocks full rollback
        mixed.restored_keys.clear();
        mixed.status = "Completed".to_string();
        let err = Journal::check_newer_snapshot_overlap(
            &older,
            &NewerSnapshotOverlapIndex::from_snapshot(&mixed),
            "snapshot_20261210_000001.json",
            &[],
            &empty_selected,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("Restore newer snapshot first"));

        // Non-provisioned empty-resources snapshot is NOT treated as provisioned-only
        assert!(!has_only_irreversible_provisioned_pending(&older));
    }

    #[test]
    fn test_check_newer_snapshot_overlaps_detects_hive_aliases_and_trailing_slashes() {
        let mut older = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["opt_old".to_string()],
            ..Default::default()
        };
        older.registry.insert(
            canonical_registry_id(
                r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
                "AllowTelemetry",
            ),
            RegistrySnapshotEntry {
                path: r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection".to_string(),
                name: "AllowTelemetry".to_string(),
                key_existed: true,
                exists: true,
                kind: Some("DWord".to_string()),
                value: Some(serde_json::json!(1)),
                owners: vec!["opt_old".to_string()],
            },
        );

        let selected: HashSet<&str> = ["opt_old"].into_iter().collect();

        for (newer_map_key, newer_path) in [
            (
                r"HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection|AllowTelemetry",
                r"HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            ),
            (
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection\|AllowTelemetry",
                r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection\",
            ),
            (
                r"Microsoft.PowerShell.Core\Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection|AllowTelemetry",
                r"Microsoft.PowerShell.Core\Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            ),
            (
                "legacy_opaque_key",
                r"Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection\",
            ),
        ] {
            let mut newer = Snapshot {
                version: 3,
                status: "Completed".to_string(),
                options: vec!["opt_new".to_string()],
                restored_keys: vec!["already_restored".to_string()],
                ..Default::default()
            };
            let canonical_path = r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection";
            newer.registry.insert(
                canonical_registry_id(canonical_path, "AllowTelemetry"),
                RegistrySnapshotEntry {
                    path: canonical_path.to_string(),
                    name: "AllowTelemetry".to_string(),
                    key_existed: true,
                    exists: true,
                    kind: Some("DWord".to_string()),
                    value: Some(serde_json::json!(0)),
                    owners: vec!["already_restored".to_string()],
                },
            );
            newer.registry.insert(
                newer_map_key.to_string(),
                RegistrySnapshotEntry {
                    path: newer_path.to_string(),
                    name: "AllowTelemetry".to_string(),
                    key_existed: true,
                    exists: true,
                    kind: Some("DWord".to_string()),
                    value: Some(serde_json::json!(0)),
                    owners: vec!["opt_new".to_string()],
                },
            );

            let newer_overlaps = NewerSnapshotOverlapIndex::from_snapshot(&newer);
            let res = check_newer_snapshot_overlaps(
                &older,
                &newer_overlaps,
                &selected,
                "snapshot_20260102_000001.json",
            );
            assert!(
                res.is_err(),
                "Expected overlap block for newer path '{}' (key '{}')",
                newer_path,
                newer_map_key
            );
            let msg = res.unwrap_err().to_string();
            assert!(
                msg.contains("Restore newer dependent options first"),
                "Unexpected overlap error message: {msg}"
            );

            newer.restored_keys.push("opt_new".to_string());
            let all_restored_overlaps = NewerSnapshotOverlapIndex::from_snapshot(&newer);
            check_newer_snapshot_overlaps(
                &older,
                &all_restored_overlaps,
                &selected,
                "snapshot_20260102_000001.json",
            )
            .expect("all newer owners were restored");
        }
    }

    #[test]
    fn test_wal_add_registry_owner_replays_across_hive_aliases() {
        let mut snap = Snapshot::default();
        let entry = RegistrySnapshotEntry {
            path: r"HKCU:\Software\WinTweakWalAlias".to_string(),
            name: "SharedVal".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(serde_json::json!(7)),
            owners: vec!["opt_a".to_string()],
        };
        WalRecord::Registry {
            id: canonical_registry_id(&entry.path, &entry.name),
            entry,
        }
        .apply(&mut snap)
        .unwrap();

        WalRecord::AddRegistryOwner {
            path: r"HKEY_CURRENT_USER\Software\WinTweakWalAlias\".to_string(),
            name: "sharedval".to_string(),
            owner: "opt_b".to_string(),
        }
        .apply(&mut snap)
        .unwrap();

        assert_eq!(snap.registry.len(), 1);
        let recovered = snap
            .find_registry_entry(r"HKCU\Software\WinTweakWalAlias", "SharedVal")
            .expect("Entry must be found across aliases");
        assert_eq!(recovered.owners, vec!["opt_a", "opt_b"]);
    }

    #[test]
    fn test_check_newer_snapshot_overlaps_blocks_matching_file_moves_case_insensitively() {
        use crate::models::FileMoveSnapshotEntry;

        let mut older = Snapshot {
            status: "Completed".to_string(),
            options: vec!["startup_a".to_string()],
            ..Default::default()
        };
        older.file_moves.insert(
            r"C:\Users\Alice\Startup\App.lnk".to_string(),
            FileMoveSnapshotEntry {
                source: r"C:\Users\Alice\Startup\App.lnk".to_string(),
                destination: r"C:\Users\Alice\Startup\App.lnk.disabled".to_string(),
                owners: vec!["startup_a".to_string()],
            },
        );

        let mut newer = Snapshot {
            status: "Completed".to_string(),
            options: vec!["startup_b".to_string()],
            ..Default::default()
        };
        newer.file_moves.insert(
            r"\\?\c:/users/alice/startup/app.lnk".to_string(),
            FileMoveSnapshotEntry {
                source: r"\\?\c:/users/alice/startup/app.lnk".to_string(),
                destination: r"\\?\c:/users/alice/startup/app.lnk.disabled".to_string(),
                owners: vec!["startup_b".to_string()],
            },
        );

        let selected: HashSet<&str> = ["startup_a"].into_iter().collect();
        let newer_overlaps = NewerSnapshotOverlapIndex::from_snapshot(&newer);

        let err = check_newer_snapshot_overlaps(
            &older,
            &newer_overlaps,
            &selected,
            "snapshot_newer.json",
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("Restore newer dependent options first: snapshot_newer.json (FileMove"),
            "unexpected error: {msg}"
        );

        // Once the newer owner is restored, selective restore of the older snapshot is allowed.
        newer.restored_keys.push("startup_b".to_string());
        let newer_overlaps_done = NewerSnapshotOverlapIndex::from_snapshot(&newer);
        check_newer_snapshot_overlaps(
            &older,
            &newer_overlaps_done,
            &selected,
            "snapshot_newer.json",
        )
        .unwrap();
    }

    #[test]
    fn test_check_newer_snapshot_overlaps_blocks_reversed_file_move_and_allows_unrelated() {
        use crate::models::FileMoveSnapshotEntry;

        let mut older = Snapshot {
            status: "Completed".to_string(),
            options: vec!["disable_app".to_string()],
            ..Default::default()
        };
        older.file_moves.insert(
            r"C:\Startup\App.lnk".to_string(),
            FileMoveSnapshotEntry {
                source: r"C:\Startup\App.lnk".to_string(),
                destination: r"C:\Startup\App.lnk.disabled".to_string(),
                owners: vec!["disable_app".to_string()],
            },
        );

        // Newer snapshot re-enables the same file (destination <-> source swapped)
        let mut newer_reversed = Snapshot {
            status: "Completed".to_string(),
            options: vec!["enable_app".to_string()],
            ..Default::default()
        };
        newer_reversed.file_moves.insert(
            r"c:\startup\app.lnk.disabled".to_string(),
            FileMoveSnapshotEntry {
                source: r"c:\startup\app.lnk.disabled".to_string(),
                destination: r"c:\startup\app.lnk".to_string(),
                owners: vec!["enable_app".to_string()],
            },
        );

        let selected: HashSet<&str> = ["disable_app"].into_iter().collect();
        let newer_reversed_overlaps = NewerSnapshotOverlapIndex::from_snapshot(&newer_reversed);
        assert!(check_newer_snapshot_overlaps(
            &older,
            &newer_reversed_overlaps,
            &selected,
            "snapshot_newer.json",
        )
        .is_err());

        // Newer snapshot moving a different file must not block selective restore
        let mut newer_unrelated = Snapshot {
            status: "Completed".to_string(),
            options: vec!["disable_other".to_string()],
            ..Default::default()
        };
        newer_unrelated.file_moves.insert(
            r"C:\Startup\Other.lnk".to_string(),
            FileMoveSnapshotEntry {
                source: r"C:\Startup\Other.lnk".to_string(),
                destination: r"C:\Startup\Other.lnk.disabled".to_string(),
                owners: vec!["disable_other".to_string()],
            },
        );

        let newer_unrelated_overlaps = NewerSnapshotOverlapIndex::from_snapshot(&newer_unrelated);
        check_newer_snapshot_overlaps(
            &older,
            &newer_unrelated_overlaps,
            &selected,
            "snapshot_newer.json",
        )
        .unwrap();
    }

    #[test]
    fn test_file_move_paths_preserve_filename_whitespace() {
        let plain = r"C:\Startup\example";
        let with_nbsp = "C:\\Startup\\example\u{00a0}";
        let normalized_plain = normalize_windows_path(plain);
        let normalized_nbsp = normalize_windows_path(with_nbsp);
        assert_ne!(normalized_plain, normalized_nbsp);
        assert!(!file_move_paths_overlap(
            &normalized_plain,
            "",
            &normalized_nbsp,
            ""
        ));
    }

    #[test]
    fn test_record_file_move_in_snapshot_preserves_baseline_merges_owners_and_replays_wal() {
        let mut snap = Snapshot::default();
        let mut wal_records = Vec::new();

        let r1 = record_file_move_in_snapshot(
            &mut snap,
            r"C:\Startup\Demo.lnk",
            r"C:\Startup\Demo.lnk.disabled",
            Some("opt_first"),
        );
        wal_records.extend(r1);

        // Repeat with different casing/separators, different destination, and a new owner
        let r2 = record_file_move_in_snapshot(
            &mut snap,
            r"c:/startup/demo.lnk",
            r"c:/startup/demo.lnk.second",
            Some("opt_second"),
        );
        wal_records.extend(r2);

        // Repeat with already-present owner: must not duplicate owner or emit WAL record
        let r3 = record_file_move_in_snapshot(
            &mut snap,
            r"\\?\C:\Startup\Demo.lnk",
            r"\\?\C:\Startup\Demo.lnk.third",
            Some("opt_first"),
        );
        assert!(r3.is_none());

        assert_eq!(snap.file_moves.len(), 1);
        let entry = snap.file_moves.get(r"C:\Startup\Demo.lnk").unwrap();
        assert_eq!(entry.source, r"C:\Startup\Demo.lnk");
        assert_eq!(entry.destination, r"C:\Startup\Demo.lnk.disabled");
        assert_eq!(
            entry.owners,
            vec!["opt_first".to_string(), "opt_second".to_string()]
        );

        // Replaying the WAL records onto a fresh snapshot must produce the exact same state
        let mut replayed = Snapshot::default();
        for rec in &wal_records {
            rec.apply(&mut replayed).unwrap();
        }
        assert_eq!(replayed.file_moves, snap.file_moves);
    }

    #[test]
    fn test_journal_record_file_move_preserves_baseline_and_merges_owners_across_wal() {
        let dir = tempfile::tempdir().unwrap();
        let snap_dir = dir.path().join("snapshots");
        let journal = Journal::new(Some(snap_dir)).unwrap();

        let snap_path = journal
            .start_snapshot(&["opt_a".to_string(), "opt_b".to_string()])
            .unwrap();
        journal.set_current_key(Some("opt_a".to_string()));
        journal
            .record_file_move(r"C:\Startup\Demo.lnk", r"C:\Startup\Demo.lnk.disabled")
            .unwrap();

        journal.set_current_key(Some("opt_b".to_string()));
        journal
            .record_file_move(r"c:/startup/demo.lnk", r"c:/startup/demo.lnk.alt")
            .unwrap();

        // Duplicate call with same owner must remain deduplicated
        journal
            .record_file_move(r"C:\Startup\Demo.lnk", r"C:\Startup\Demo.lnk.other")
            .unwrap();

        // Verify WAL replay before completing the snapshot
        let replayed = Journal::read_json_snapshot(&snap_path).unwrap();
        assert_eq!(replayed.file_moves.len(), 1);
        let replayed_entry = replayed.file_moves.get(r"C:\Startup\Demo.lnk").unwrap();
        assert_eq!(replayed_entry.source, r"C:\Startup\Demo.lnk");
        assert_eq!(replayed_entry.destination, r"C:\Startup\Demo.lnk.disabled");
        assert_eq!(
            replayed_entry.owners,
            vec!["opt_a".to_string(), "opt_b".to_string()]
        );

        journal.complete_snapshot("Completed", &[]).unwrap();

        let completed = Journal::read_json_snapshot(&snap_path).unwrap();
        assert_eq!(completed.file_moves, replayed.file_moves);
    }

    #[test]
    fn test_journal_selective_restore_blocks_overlapping_newer_file_move() {
        let dir = tempfile::tempdir().unwrap();
        let startup_dir = dir.path().join("Startup");
        fs::create_dir_all(&startup_dir).unwrap();
        let snap_dir = dir.path().join("snapshots");
        let journal = Journal::new(Some(snap_dir.clone())).unwrap();

        let src = startup_dir.join("Demo.lnk");
        let dst = startup_dir.join("Demo.lnk.disabled");
        fs::write(&dst, b"disabled").unwrap();

        // Older snapshot moving Demo.lnk -> Demo.lnk.disabled
        let older_tmp = journal
            .start_snapshot(&["startup_old".to_string()])
            .unwrap();
        journal.set_current_key(Some("startup_old".to_string()));
        journal
            .record_file_move(src.to_str().unwrap(), dst.to_str().unwrap())
            .unwrap();
        journal.complete_snapshot("Completed", &[]).unwrap();
        let older_path = snap_dir.join("snapshot_20261201_000001.json");
        fs::rename(&older_tmp, &older_path).unwrap();

        // Newer snapshot moving the same file (with different case/separators) alongside an
        // unrelated option so restoring `startup_new` leaves the snapshot PartiallyRestored
        // and still exercises `check_newer_snapshot_overlaps`.
        let newer_tmp = journal
            .start_snapshot(&["startup_new".to_string(), "other_opt".to_string()])
            .unwrap();
        journal.set_current_key(Some("startup_new".to_string()));
        let src_variant = src
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        let dst_variant = dst
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        journal
            .record_file_move(&src_variant, &dst_variant)
            .unwrap();
        journal.complete_snapshot("Completed", &[]).unwrap();
        let newer_path = snap_dir.join("snapshot_20261202_000001.json");
        fs::rename(&newer_tmp, &newer_path).unwrap();

        // Out-of-order selective restore of older snapshot must be blocked
        let err = journal
            .restore_snapshot_with_startup_dir(
                &older_path,
                &["startup_old".to_string()],
                &startup_dir,
            )
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("Restore newer dependent options first"),
            "expected newer-snapshot overlap error, got: {err}"
        );
        assert!(dst.exists() && !src.exists());

        // Restoring the newer snapshot first unblocks selective restore of the older snapshot
        journal
            .restore_snapshot_with_startup_dir(
                &newer_path,
                &["startup_new".to_string()],
                &startup_dir,
            )
            .unwrap();
        assert!(src.exists() && !dst.exists());

        journal
            .restore_snapshot_with_startup_dir(
                &older_path,
                &["startup_old".to_string()],
                &startup_dir,
            )
            .unwrap();
    }

    #[test]
    fn test_save_registry_original_state_rejects_unencodable_baseline_without_mutating_snapshot_or_wal(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let snap_dir = dir.path().join("snapshots");
        let journal = Journal::new(Some(snap_dir)).unwrap();
        let snap_path = journal.start_snapshot(&["test_opt".to_string()]).unwrap();
        let wal_path = PathBuf::from(format!("{}.wal", snap_path.display()));
        journal.set_current_key(Some("test_opt".to_string()));

        let path = r"HKCU:\Software\WinTweakTest\BaselineValidation";
        let name = "UnsupportedVal";

        // 1. Unencodable kind/value pair must fail before snapshot or WAL mutation.
        let err = journal
            .save_registry_original_state_with(path, name, |_, _| {
                Ok((true, Some(("Unknown".to_string(), Value::Null))))
            })
            .unwrap_err();
        match err {
            TweakError::Registry(msg) => {
                assert!(msg.contains("Unknown"), "msg: {msg}");
                assert!(msg.contains(path), "msg: {msg}");
                assert!(msg.contains(name), "msg: {msg}");
            }
            other => panic!("expected TweakError::Registry, got {:?}", other),
        }

        // 2. Reader decoding error (e.g. REG_NONE / malformed REG_DWORD) must also fail closed.
        let err = journal
            .save_registry_original_state_with(path, name, |_, _| {
                Err(TweakError::Registry(format!(
                    "Failed to decode registry value {}\\{}: Unsupported registry value type: 0",
                    path, name
                )))
            })
            .unwrap_err();
        assert!(matches!(err, TweakError::Registry(_)));

        // Neither in-memory snapshot nor WAL file should have recorded anything.
        {
            let active = journal.active_snapshot.lock().unwrap();
            assert!(active.as_ref().unwrap().snapshot.registry.is_empty());
        }
        let wal_contents = fs::read_to_string(&wal_path).unwrap();
        assert!(
            wal_contents.trim().is_empty(),
            "WAL should remain empty after rejected baselines, got: {wal_contents}"
        );

        // 3. Supported baseline succeeds and records into snapshot and WAL.
        journal
            .save_registry_original_state_with(path, "SupportedVal", |_, _| {
                Ok((true, Some(("DWord".to_string(), serde_json::json!(42u32)))))
            })
            .unwrap();
        {
            let active = journal.active_snapshot.lock().unwrap();
            assert_eq!(active.as_ref().unwrap().snapshot.registry.len(), 1);
        }
        let wal_contents = fs::read_to_string(&wal_path).unwrap();
        assert!(
            !wal_contents.trim().is_empty(),
            "WAL should contain the valid registry baseline record"
        );
    }

    #[test]
    fn test_known_newer_dns_overlap_does_not_hide_disjoint_older_options() {
        let dns = |owner: &str| crate::models::DnsSnapshotEntry {
            interface_alias: "Test adapter".to_string(),
            interface_guid: "11111111-1111-1111-1111-111111111111".to_string(),
            address_family: "IPv4".to_string(),
            automatic: true,
            server_addresses: Vec::new(),
            owners: vec![owner.to_string()],
        };
        let mut older = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["dns_old".to_string(), "unrelated".to_string()],
            ..Default::default()
        };
        older.dns.insert("adapter".to_string(), dns("dns_old"));
        let mut newer = Snapshot {
            version: 3,
            status: "PartiallyRestored".to_string(),
            options: vec!["dns_new".to_string()],
            ..Default::default()
        };
        newer.dns.insert("adapter".to_string(), dns("dns_new"));
        let mut tracked = vec![TrackedNewerSnapshot::Indexed {
            filename: "snapshot_002.json".to_string(),
            overlaps: Box::new(NewerSnapshotOverlapIndex::from_snapshot(&newer)),
        }];
        let filename = "snapshot_001.json";
        assert!(Journal::check_tracked_restore_overlap(
            &older,
            filename,
            &["dns_old".to_string()],
            &tracked
        )
        .unwrap()
        .is_some());
        assert!(Journal::check_tracked_restore_overlap(
            &older,
            filename,
            &["unrelated".to_string()],
            &tracked
        )
        .unwrap()
        .is_none());

        tracked.push(TrackedNewerSnapshot::Corrupt {
            filename: "snapshot_003.json".to_string(),
            error: "unreadable fixture".to_string(),
        });
        assert!(Journal::check_tracked_restore_overlap(
            &older,
            filename,
            &["dns_old".to_string()],
            &tracked
        )
        .is_err());
    }

    #[test]
    fn test_check_newer_snapshot_overlap_exemption_matrix() {
        use crate::models::FileMoveSnapshotEntry;

        let older = Snapshot {
            version: 3,
            status: "Completed".to_string(),
            options: vec!["older_opt".to_string()],
            ..Default::default()
        };
        let empty_keys: Vec<String> = Vec::new();
        let empty_selected: HashSet<&str> = HashSet::new();

        // Exempt: Restored, empty v3 CompletedWithErrors, and empty v3 InProgress.
        for (label, newer) in [
            (
                "v3 Restored",
                Snapshot {
                    version: 3,
                    status: "Restored".to_string(),
                    options: vec!["startup_item:Demo".to_string()],
                    ..Default::default()
                },
            ),
            (
                "empty v3 CompletedWithErrors",
                Snapshot {
                    version: 3,
                    status: "CompletedWithErrors".to_string(),
                    options: vec!["startup_item:Demo".to_string()],
                    ..Default::default()
                },
            ),
            (
                "empty v3 InProgress",
                Snapshot {
                    version: 3,
                    status: "InProgress".to_string(),
                    options: vec!["startup_item:Demo".to_string()],
                    ..Default::default()
                },
            ),
        ] {
            let newer_overlaps = NewerSnapshotOverlapIndex::from_snapshot(&newer);
            Journal::check_newer_snapshot_overlap(
                &older,
                &newer_overlaps,
                "snapshot_20260102_000001.json",
                &empty_keys,
                &empty_selected,
            )
            .unwrap_or_else(|e| panic!("Expected {label} to be exempt, got error: {e}"));
        }

        // Non-exempt: v2 CompletedWithErrors, non-empty v3 InProgress, and non-empty v3 Completed.
        let mut non_empty_in_progress = Snapshot {
            version: 3,
            status: "InProgress".to_string(),
            options: vec!["startup_item:Demo".to_string()],
            ..Default::default()
        };
        non_empty_in_progress.file_moves.insert(
            "demo".to_string(),
            FileMoveSnapshotEntry {
                source: "demo.lnk".to_string(),
                destination: "demo.lnk.disabled".to_string(),
                owners: vec!["startup_item:Demo".to_string()],
            },
        );
        let mut non_empty_completed = non_empty_in_progress.clone();
        non_empty_completed.status = "Completed".to_string();

        for (label, newer) in [
            (
                "v2 CompletedWithErrors",
                Snapshot {
                    version: 2,
                    status: "CompletedWithErrors".to_string(),
                    options: vec!["startup_item:Demo".to_string()],
                    ..Default::default()
                },
            ),
            ("non-empty v3 InProgress", non_empty_in_progress),
            ("non-empty v3 Completed", non_empty_completed),
        ] {
            let newer_overlaps = NewerSnapshotOverlapIndex::from_snapshot(&newer);
            let err = Journal::check_newer_snapshot_overlap(
                &older,
                &newer_overlaps,
                "snapshot_20260102_000001.json",
                &empty_keys,
                &empty_selected,
            )
            .expect_err(&format!("Expected {label} to block older full restore"))
            .to_string();
            assert!(
                err.contains("Restore newer snapshot first"),
                "Expected {label} error message, got: {err}"
            );
        }
    }
}
