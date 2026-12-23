use crate::error::{Result, TweakError};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

const MAX_PROFILE_BYTES: u64 = 256 * 1024;
const MAX_PROFILE_KEYS: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetInfo {
    pub id: String,
    pub name_ar: String,
    pub name_en: String,
    pub description_ar: String,
    pub description_en: String,
    pub accent_color: String,
    pub keys: Vec<String>,
}

static PRESETS_CACHE: OnceLock<HashMap<String, PresetInfo>> = OnceLock::new();

pub fn presets_map() -> &'static HashMap<String, PresetInfo> {
    PRESETS_CACHE.get_or_init(build_presets)
}

pub fn get_presets() -> HashMap<String, PresetInfo> {
    presets_map().clone()
}

fn build_presets() -> HashMap<String, PresetInfo> {
    let mut map = HashMap::new();

    map.insert(
        "Safe".to_string(),
        PresetInfo {
            id: "safe".to_string(),
            name_ar: "الأساسي".to_string(),
            name_en: "Safe".to_string(),
            description_ar: "تعديلات الخصوصية والحماية الأساسية الآمنة.".to_string(),
            description_en: "Baseline privacy and security hardening.".to_string(),
            accent_color: "#38BDF8".to_string(),
            keys: vec![
                "safe".into(),
                "telemetry".into(),
                "harden_autorun".into(),
                "harden_smb".into(),
                "harden_llmnr".into(),
            ],
        },
    );

    map.insert(
        "Balanced".to_string(),
        PresetInfo {
            id: "balanced".to_string(),
            name_ar: "المتوازن".to_string(),
            name_en: "Balanced".to_string(),
            description_ar: "تحسينات الاستجابة وقوائم ويندوز المتزنة.".to_string(),
            description_en: "Balanced everyday responsiveness and UI fixes.".to_string(),
            accent_color: "#38BDF8".to_string(),
            keys: vec![
                "safe".into(),
                "startup".into(),
                "stickykeys".into(),
                "win11ui".into(),
                "contextmenu".into(),
            ],
        },
    );

    map.insert(
        "Gaming".to_string(),
        PresetInfo {
            id: "gaming".to_string(),
            name_ar: "الألعاب".to_string(),
            name_en: "Gaming".to_string(),
            description_ar: "تقليل زمن استجابة الإدخال وتحسين أداء بطاقة الشاشة والشبكة."
                .to_string(),
            description_en:
                "Input latency reduction, GPU scheduling, and network optimization for games."
                    .to_string(),
            accent_color: "#10B981".to_string(),
            keys: vec![
                "safe".into(),
                "telemetry".into(),
                "performance".into(),
                "gamemode".into(),
                "cs2".into(),
                "network".into(),
                "stickykeys".into(),
                "inputlatency".into(),
                "xboxoverlays".into(),
                "timerres".into(),
                "cpu_unpark".into(),
                "cpu_pcores".into(),
                "cpu_quantum".into(),
                "cpu_throttling".into(),
                "disk_io".into(),
                "memory_mgmt".into(),
                "gfx_pipeline".into(),
                "gaming_nic".into(),
                "storage_latency".into(),
                "ntfs_perf".into(),
                "visual_effects_perf".into(),
                "gamedvr_capture".into(),
                "gpu_priority".into(),
                "tcp_latency".into(),
                "harden_autorun".into(),
                "harden_smb".into(),
                "harden_llmnr".into(),
            ],
        },
    );

    map.insert(
        "Performance".to_string(),
        PresetInfo {
            id: "performance".to_string(),
            name_ar: "الأداء".to_string(),
            name_en: "Performance".to_string(),
            description_ar: "أقصى استجابة لنظام التشغيل والمعالج.".to_string(),
            description_en: "High responsiveness and core processor performance.".to_string(),
            accent_color: "#F59E0B".to_string(),
            keys: vec![
                "safe".into(),
                "performance".into(),
                "gamemode".into(),
                "startup".into(),
                "inputlatency".into(),
                "disk_io".into(),
                "memory_mgmt".into(),
                "gfx_pipeline".into(),
                "ntfs_perf".into(),
                "visual_effects_perf".into(),
            ],
        },
    );

    map.insert(
        "LowRam".to_string(),
        PresetInfo {
            id: "lowram".to_string(),
            name_ar: "خفيف على الرام".to_string(),
            name_en: "Low RAM".to_string(),
            description_ar: "إيقاف ما يعمل بالخلفية لتقليل استهلاك الذاكرة.".to_string(),
            description_en: "Stops background activity to lower memory use.".to_string(),
            accent_color: "#14B8A6".to_string(),
            keys: vec![
                "background".into(),
                "edge_purge".into(),
                "copilot".into(),
                "xboxoverlays".into(),
                "gamedvr_capture".into(),
                "services".into(),
                "visual_effects_perf".into(),
                "ramopt".into(),
            ],
        },
    );

    map.insert(
        "Privacy".to_string(),
        PresetInfo {
            id: "privacy".to_string(),
            name_ar: "الخصوصية".to_string(),
            name_en: "Privacy".to_string(),
            description_ar: "إيقاف التتبع والمستشعرات والميزات السحابية الإضافية.".to_string(),
            description_en: "Disable telemetry, diagnostics sensors, and cloud integrations."
                .to_string(),
            accent_color: "#A855F7".to_string(),
            keys: vec![
                "safe".into(),
                "telemetry".into(),
                "privacysensors".into(),
                "copilot".into(),
                "ai_recall".into(),
                "ceip_telemetry".into(),
                "harden_llmnr".into(),
                "harden_scripthost".into(),
                "harden_autorun".into(),
                "harden_smb".into(),
                "harden_lsa".into(),
                "harden_rdp".into(),
                "harden_dma".into(),
                "harden_remote".into(),
                "asr_rules".into(),
                "doh_encrypted".into(),
                "exploit_guard".into(),
                "net_exposure".into(),
                "bing_search".into(),
            ],
        },
    );

    map.insert(
        "Max".to_string(),
        PresetInfo {
            id: "max".to_string(),
            name_ar: "الموسع".to_string(),
            name_en: "Max".to_string(),
            description_ar: "تطبيق جميع التحسينات والتنظيف والتصليد الشامل.".to_string(),
            description_en: "Full suite optimization, hardening, and debloat.".to_string(),
            accent_color: "#EF4444".to_string(),
            keys: vec![
                "safe".into(),
                "telemetry".into(),
                "privacysensors".into(),
                "performance".into(),
                "gamemode".into(),
                "cs2".into(),
                "timerres".into(),
                "startup".into(),
                "stickykeys".into(),
                "inputlatency".into(),
                "xboxoverlays".into(),
                "services".into(),
                "background".into(),
                "cpu_unpark".into(),
                "cpu_pcores".into(),
                "cpu_quantum".into(),
                "cpu_throttling".into(),
                "disk_io".into(),
                "memory_mgmt".into(),
                "gfx_pipeline".into(),
                "network".into(),
                "gaming_nic".into(),
                "storage_latency".into(),
                "edge_purge".into(),
                "ai_recall".into(),
                "ceip_telemetry".into(),
                "cleanup".into(),
                "extcleanup".into(),
                "shadercache".into(),
                "ramopt".into(),
                "win11ui".into(),
                "copilot".into(),
                "debloat".into(),
                "ntfs_perf".into(),
                "visual_effects_perf".into(),
                "gamedvr_capture".into(),
                "gpu_priority".into(),
                "tcp_latency".into(),
                "harden_autorun".into(),
                "harden_smb".into(),
                "harden_llmnr".into(),
                "asr_rules".into(),
                "doh_encrypted".into(),
                "exploit_guard".into(),
                "net_exposure".into(),
                "bing_search".into(),
                "fast_startup".into(),
            ],
        },
    );

    map
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct ImportedProfileInfo {
    pub keys: Vec<String>,
    pub version: u32,
    pub checksum_verified: Option<bool>,
    pub expected_checksum: Option<String>,
    pub calculated_checksum: String,
}

pub fn validate_keys(keys: &[String], catalog_keys: &[&str], gui: bool) -> Result<()> {
    if keys.is_empty() || keys.len() > MAX_PROFILE_KEYS {
        return Err(TweakError::Catalog(
            "A profile must contain between 1 and 128 options.".to_string(),
        ));
    }

    let catalog_set: HashSet<&str> = catalog_keys.iter().copied().collect();
    let mut seen: HashSet<&str> = HashSet::with_capacity(keys.len());
    let mut dns_count = 0usize;

    for k in keys {
        let ks = k.as_str();
        if !catalog_set.contains(ks) {
            return Err(TweakError::Catalog(format!(
                "Unknown profile option: {}",
                k
            )));
        }
        if !seen.insert(ks) {
            return Err(TweakError::Catalog(
                "Duplicate profile options.".to_string(),
            ));
        }
        if ks.starts_with("dns_") || ks == "doh_encrypted" {
            dns_count += 1;
        }
        if !gui && (ks == "autoBooster" || ks == "autoRamClean") {
            return Err(TweakError::Catalog(format!(
                "Option '{}' requires a running graphical session.",
                k
            )));
        }
    }

    // Conflicting DNS
    if dns_count > 1 {
        return Err(TweakError::Catalog(
            "Conflicting DNS providers.".to_string(),
        ));
    }

    // Conflicting Security
    if seen.contains("coreisolation") && seen.contains("harden_dma") {
        return Err(TweakError::Catalog(
            "Conflicting security options: Core Isolation and Kernel DMA.".to_string(),
        ));
    }

    Ok(())
}

fn canonical_keys_bytes(keys: &[String]) -> Result<Vec<u8>> {
    serde_json::to_vec(keys).map_err(TweakError::Json)
}

fn is_path_sep_u16(unit: u16) -> bool {
    unit == b'\\' as u16 || unit == b'/' as u16
}

fn is_reserved_dos_device_name(component: &std::ffi::OsStr) -> bool {
    let raw = component.to_string_lossy();
    let trimmed = raw.trim_end_matches([' ', '.']);
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CONIN$"
            | "CONOUT$"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn has_unsafe_raw_prefix(wide: &[u16]) -> bool {
    // Reject UNC (`\\server\share`, `//server/share`) and Win32 device prefixes (`\\.\`, `\\?\`).
    if wide.len() >= 2 && is_path_sep_u16(wide[0]) && is_path_sep_u16(wide[1]) {
        return true;
    }
    // Reject NT object manager prefix (`\??\`, `/??/`).
    if wide.len() >= 4
        && is_path_sep_u16(wide[0])
        && wide[1] == b'?' as u16
        && wide[2] == b'?' as u16
        && is_path_sep_u16(wide[3])
    {
        return true;
    }
    false
}

fn validate_and_resolve_profile_import_path(
    path: &std::path::Path,
) -> Result<(
    std::path::PathBuf,
    Vec<std::ffi::OsString>,
    std::ffi::OsString,
)> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, PathBuf, Prefix};

    if path.as_os_str().is_empty() || path.to_string_lossy().trim().is_empty() {
        return Err(TweakError::Safety(
            "Profile import path must not be empty.".to_string(),
        ));
    }

    let raw_wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if raw_wide.contains(&0) {
        return Err(TweakError::Safety(
            "Profile import path must not contain NUL bytes.".to_string(),
        ));
    }
    if has_unsafe_raw_prefix(&raw_wide) {
        return Err(TweakError::Safety(format!(
            "UNC and Win32 device paths are prohibited for profile import: {:?}",
            path
        )));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(TweakError::Safety(format!(
            "Path traversal '..' is prohibited in profile import path: {:?}",
            path
        )));
    }

    let mut raw_components = path.components();
    let resolved = match raw_components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) => {
                if !matches!(raw_components.next(), Some(Component::RootDir)) {
                    return Err(TweakError::Safety(format!(
                        "Drive-relative paths are prohibited for profile import: {:?}",
                        path
                    )));
                }
                path.to_path_buf()
            }
            Prefix::UNC(_, _)
            | Prefix::Verbatim(_)
            | Prefix::VerbatimUNC(_, _)
            | Prefix::VerbatimDisk(_)
            | Prefix::DeviceNS(_) => {
                return Err(TweakError::Safety(format!(
                    "UNC and Win32 device paths are prohibited for profile import: {:?}",
                    path
                )));
            }
        },
        Some(Component::RootDir) => {
            return Err(TweakError::Safety(format!(
                "Profile import path must be relative or start with a local drive prefix (e.g. C:\\): {:?}",
                path
            )));
        }
        Some(_) => {
            let cwd = std::env::current_dir().map_err(|e| {
                TweakError::Profile(format!(
                    "Failed to resolve current working directory for profile {:?}: {}",
                    path, e
                ))
            })?;
            cwd.join(path)
        }
        None => {
            return Err(TweakError::Safety(
                "Profile import path must not be empty.".to_string(),
            ));
        }
    };

    let resolved_wide: Vec<u16> = resolved.as_os_str().encode_wide().collect();
    if resolved_wide.is_empty() || resolved_wide.contains(&0) {
        return Err(TweakError::Safety(
            "Resolved profile import path is empty or contains NUL bytes.".to_string(),
        ));
    }
    if has_unsafe_raw_prefix(&resolved_wide) {
        return Err(TweakError::Safety(format!(
            "Resolved profile import path must be on a local drive (UNC and device paths are prohibited): {:?}",
            path
        )));
    }

    let mut components = resolved.components();
    let drive_letter = match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) if drive.is_ascii_alphabetic() => {
                (drive as char).to_ascii_uppercase()
            }
            _ => {
                return Err(TweakError::Safety(format!(
                    "Profile import path must start with a local drive prefix (e.g. C:\\): {:?}",
                    path
                )));
            }
        },
        _ => {
            return Err(TweakError::Safety(format!(
                "Profile import path must start with a local drive prefix (e.g. C:\\): {:?}",
                path
            )));
        }
    };

    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err(TweakError::Safety(format!(
            "Profile import path must start with a local drive root (e.g. C:\\): {:?}",
            path
        )));
    }

    let mut normal_components: Vec<std::ffi::OsString> = Vec::new();
    for comp in components {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                if seg.encode_wide().any(|u| u == b':' as u16) {
                    return Err(TweakError::Safety(format!(
                        "Alternate data streams or ':' characters are prohibited in profile import path: {:?}",
                        path
                    )));
                }
                if is_reserved_dos_device_name(seg) {
                    return Err(TweakError::Safety(format!(
                        "Reserved Windows device name is prohibited in profile import path: {:?}",
                        path
                    )));
                }
                normal_components.push(seg.to_os_string());
            }
            Component::ParentDir => {
                return Err(TweakError::Safety(format!(
                    "Path traversal '..' is prohibited in profile import path: {:?}",
                    path
                )));
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(TweakError::Safety(format!(
                    "Unexpected path prefix or root component in profile import path: {:?}",
                    path
                )));
            }
        }
    }

    let file_name = normal_components.pop().ok_or_else(|| {
        TweakError::Safety(format!(
            "Profile import path must include a target file name: {:?}",
            path
        ))
    })?;
    let volume_root = PathBuf::from(format!("{}:\\", drive_letter));

    Ok((volume_root, normal_components, file_name))
}

fn parse_local_profile_volume_root(wide: &[u16]) -> Option<String> {
    let end = wide.iter().position(|unit| *unit == 0)?;
    let path = String::from_utf16(&wide[..end]).ok()?;
    let guid = path.strip_prefix(r"\\?\Volume{")?.strip_suffix("}\\")?;
    uuid::Uuid::parse_str(guid).ok()?;
    Some(path)
}

fn same_volume_mapping(drive: &str, volume: &str) -> bool {
    !drive.is_empty() && drive.eq_ignore_ascii_case(volume)
}

fn query_profile_dos_device(device: &str) -> Result<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::QueryDosDeviceW;

    let name: Vec<u16> = device.encode_utf16().chain(std::iter::once(0)).collect();
    let mut target = vec![0u16; 32768];
    // QueryDosDeviceW returns the active mapping first, followed by any older mappings.
    let count = unsafe { QueryDosDeviceW(PCWSTR::from_raw(name.as_ptr()), Some(&mut target)) };
    let active = target
        .get(..count as usize)
        .filter(|_| count != 0)
        .and_then(|wide| {
            let end = wide.iter().position(|unit| *unit == 0)?;
            String::from_utf16(&wide[..end]).ok()
        });
    active
        .filter(|target| !target.is_empty())
        .ok_or_else(|| TweakError::Safety(format!("Could not verify profile drive {device:?}")))
}

fn resolve_local_profile_volume_root(volume_root: &std::path::Path) -> Result<std::path::PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;

    let drive = volume_root
        .to_str()
        .and_then(|s| s.strip_suffix('\\'))
        .ok_or_else(|| TweakError::Safety("Invalid profile drive".to_string()))?;
    let drive_target = query_profile_dos_device(drive)?;
    let mount: Vec<u16> = drive.encode_utf16().chain(['\\' as u16, 0]).collect();
    let mut resolved = [0u16; 64];
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR::from_raw(mount.as_ptr()), &mut resolved) }
        .map_err(|err| {
        TweakError::Safety(format!(
            "Profile import requires a local mounted volume for {volume_root:?}: {err}"
        ))
    })?;
    let pinned = parse_local_profile_volume_root(&resolved).ok_or_else(|| {
        TweakError::Safety("Invalid mounted volume returned for profile".to_string())
    })?;
    let device = pinned
        .strip_prefix(r"\\?\")
        .and_then(|s| s.strip_suffix('\\'))
        .ok_or_else(|| TweakError::Safety("Invalid mounted volume target".to_string()))?;
    let volume_target = query_profile_dos_device(device)?;
    if !same_volume_mapping(&drive_target, &volume_target)
        || !same_volume_mapping(&query_profile_dos_device(drive)?, &volume_target)
    {
        return Err(TweakError::Safety(
            "Profile import requires a direct local volume mapping".to_string(),
        ));
    }
    Ok(std::path::PathBuf::from(pinned))
}

fn open_verified_local_profile_file(path: &std::path::Path) -> Result<std::fs::File> {
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use windows::Wdk::Storage::FileSystem::{
        FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    };
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, GetFileType, BY_HANDLE_FILE_INFORMATION,
        FILE_ATTRIBUTE_DIRECTORY, FILE_GENERIC_READ, FILE_SHARE_READ, FILE_TYPE_DISK,
    };

    let (volume_root, dir_components, file_name) = validate_and_resolve_profile_import_path(path)?;
    let volume_root = resolve_local_profile_volume_root(&volume_root)?;

    // Open and pin the verified volume identity without following reparse points
    // and without granting delete sharing.
    let mut pinned_handles = Vec::with_capacity(dir_components.len() + 1);
    let root_handle = crate::cleaner::open_verified_dir_handle(&volume_root)?;
    pinned_handles.push(root_handle);

    // Step through each intermediate ancestor directory relative to its pinned parent handle.
    let mut current_path = volume_root;
    for dir_comp in &dir_components {
        current_path.push(dir_comp);
        let parent_handle = pinned_handles
            .last()
            .ok_or_else(|| {
                TweakError::Safety(format!("Failed to pin ancestor directory for {:?}", path))
            })?
            .0;

        match crate::cleaner::open_verified_dir_handle_relative_status(
            parent_handle,
            dir_comp,
            &current_path,
        )? {
            Ok(dir_handle) => pinned_handles.push(dir_handle),
            Err(status)
                if status.0 == crate::cleaner::STATUS_OBJECT_NAME_NOT_FOUND_RAW
                    || status.0 == crate::cleaner::STATUS_OBJECT_PATH_NOT_FOUND_RAW =>
            {
                return Err(TweakError::Profile(format!(
                    "Failed to read profile {:?}: ancestor directory {:?} not found (NTSTATUS(0x{:08X}))",
                    path, current_path, status.0 as u32
                )));
            }
            Err(status) => {
                return Err(TweakError::Safety(format!(
                    "Failed to open verified ancestor directory {:?}: NTSTATUS(0x{:08X})",
                    current_path, status.0 as u32
                )));
            }
        }
    }

    // Open the target leaf file relative to the pinned parent directory handle using
    // FILE_OPEN_REPARSE_POINT so the kernel cannot follow a swapped leaf symlink.
    let parent_handle = pinned_handles
        .last()
        .ok_or_else(|| {
            TweakError::Safety(format!("Failed to pin parent directory for {:?}", path))
        })?
        .0;

    let file_handle = match crate::cleaner::open_child_handle_relative(
        parent_handle,
        &file_name,
        FILE_GENERIC_READ.0,
        FILE_SHARE_READ,
        FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_FOR_BACKUP_INTENT,
    )? {
        Ok(h) => h,
        Err(status) => {
            return Err(TweakError::Profile(format!(
                "Failed to read profile {:?}: NTSTATUS(0x{:08X})",
                path, status.0 as u32
            )));
        }
    };

    // Verify on the opened kernel handle that it is a regular disk file and neither a
    // reparse point nor a directory before reading any bytes.
    let file_type = unsafe { GetFileType(file_handle.0) };
    if file_type != FILE_TYPE_DISK {
        return Err(TweakError::Safety(format!(
            "Refusing to read profile from non-disk file handle: {:?}",
            path
        )));
    }

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(file_handle.0, &mut info) }.map_err(|e| {
        TweakError::Safety(format!(
            "Failed to verify profile file handle for {:?}: {}",
            path, e
        ))
    })?;

    if (info.dwFileAttributes & crate::cleaner::FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Err(TweakError::Safety(format!(
            "Refusing to read profile from reparse point or symlink: {:?}",
            path
        )));
    }
    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
        return Err(TweakError::Safety(format!(
            "Refusing to read directory as profile: {:?}",
            path
        )));
    }

    let raw_handle = file_handle.0 .0 as RawHandle;
    std::mem::forget(file_handle);
    Ok(unsafe { std::fs::File::from_raw_handle(raw_handle) })
}

pub fn import_profile_with_info(path: &std::path::Path) -> Result<ImportedProfileInfo> {
    let file = open_verified_local_profile_file(path)?;
    let mut raw_bytes = Vec::new();
    file.take(MAX_PROFILE_BYTES + 1)
        .read_to_end(&mut raw_bytes)
        .map_err(|e| TweakError::Profile(format!("Failed to read profile {:?}: {}", path, e)))?;

    if raw_bytes.len() as u64 > MAX_PROFILE_BYTES {
        return Err(TweakError::Profile(format!(
            "Profile {:?} exceeds maximum allowed size ({} bytes).",
            path, MAX_PROFILE_BYTES
        )));
    }

    let raw_content = String::from_utf8(raw_bytes).map_err(|e| {
        TweakError::Profile(format!("Profile {:?} is not valid UTF-8: {}", path, e))
    })?;
    let content = raw_content.trim_start_matches('\u{FEFF}').trim();

    if let Ok(keys) = serde_json::from_str::<Vec<String>>(content) {
        if keys.len() > MAX_PROFILE_KEYS {
            return Err(TweakError::Profile(format!(
                "Profile {:?} exceeds maximum allowed options ({}).",
                path, MAX_PROFILE_KEYS
            )));
        }
        if !keys.is_empty() {
            let bytes = canonical_keys_bytes(&keys)?;
            let digest = crate::crypto::compute_sha256(&bytes)?;
            return Ok(ImportedProfileInfo {
                keys,
                version: 1,
                checksum_verified: None,
                expected_checksum: None,
                calculated_checksum: format!("sha256:{}", digest),
            });
        }
    }

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(content) {
        let keys_field = val
            .get("keys")
            .or_else(|| val.get("Keys"))
            .or_else(|| val.get("options"))
            .or_else(|| val.get("Options"));

        if let Some(kf) = keys_field {
            if let Some(arr) = kf.as_array() {
                if arr.len() > MAX_PROFILE_KEYS {
                    return Err(TweakError::Profile(format!(
                        "Profile {:?} exceeds maximum allowed options ({}).",
                        path, MAX_PROFILE_KEYS
                    )));
                }
                if !arr.iter().all(|v| v.is_string()) {
                    return Err(TweakError::Profile(format!(
                        "Invalid profile format in {:?}: all profile keys must be strings.",
                        path
                    )));
                }
                let keys: Vec<String> = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect();

                if !keys.is_empty() {
                    let bytes = canonical_keys_bytes(&keys)?;
                    let digest = crate::crypto::compute_sha256(&bytes)?;
                    let calculated = format!("sha256:{}", digest);

                    let version = match val.get("version").or_else(|| val.get("Version")) {
                        Some(v) => {
                            let ver_u64 = v.as_u64().ok_or_else(|| {
                                TweakError::Profile(format!(
                                    "Invalid profile 'version' field in {:?}: expected positive integer.",
                                    path
                                ))
                            })?;
                            let ver_u32 = u32::try_from(ver_u64).map_err(|_| {
                                TweakError::Profile(format!(
                                    "Invalid profile 'version' field in {:?}: version out of range.",
                                    path
                                ))
                            })?;
                            if ver_u32 == 0 {
                                return Err(TweakError::Profile(format!(
                                    "Invalid profile 'version' 0 in {:?}.",
                                    path
                                )));
                            }
                            ver_u32
                        }
                        None => 1,
                    };

                    let checksum_field = val.get("checksum").or_else(|| val.get("Checksum"));

                    match checksum_field {
                        Some(cf) => {
                            let expected = cf
                                .as_str()
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .ok_or_else(|| {
                                    TweakError::Profile(format!(
                                        "Invalid or empty SHA-256 checksum field in {:?}.",
                                        path
                                    ))
                                })?;

                            if !crate::crypto::verify_digest_matches(&digest, expected) {
                                return Err(TweakError::Profile(format!(
                                    "Profile integrity verification failed for {:?}: SHA-256 checksum mismatch (expected {}, calculated {}).",
                                    path, expected, calculated
                                )));
                            }

                            return Ok(ImportedProfileInfo {
                                keys,
                                version,
                                checksum_verified: Some(true),
                                expected_checksum: Some(expected.to_string()),
                                calculated_checksum: calculated,
                            });
                        }
                        None => {
                            if version >= 2 {
                                return Err(TweakError::Profile(format!(
                                    "Profile v{} in {:?} is missing mandatory SHA-256 'checksum' field.",
                                    version, path
                                )));
                            }

                            return Ok(ImportedProfileInfo {
                                keys,
                                version,
                                checksum_verified: None,
                                expected_checksum: None,
                                calculated_checksum: calculated,
                            });
                        }
                    }
                }
            }
        }
    }

    Err(TweakError::Profile(format!(
        "Invalid profile format in {:?}. Expected a JSON array of keys or an object containing 'keys'.",
        path
    )))
}

pub fn import_profile(path: &std::path::Path) -> Result<Vec<String>> {
    Ok(import_profile_with_info(path)?.keys)
}

fn reject_reparse_ancestors(dir: &std::path::Path) -> Result<()> {
    for ancestor in dir.ancestors() {
        if !ancestor.as_os_str().is_empty() && crate::cleaner::is_reparse_point(ancestor) {
            return Err(TweakError::Safety(format!(
                "Refusing to export profile when ancestor directory is a reparse point: {:?}",
                ancestor
            )));
        }
    }
    Ok(())
}

pub fn export_profile(path: &std::path::Path, keys: &[String]) -> Result<()> {
    use std::io::Write;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_FLAG_OPEN_REPARSE_POINT,
    };

    if keys.is_empty() {
        return Err(TweakError::Profile(
            "Cannot export an empty tweak profile.".to_string(),
        ));
    }
    if keys.len() > MAX_PROFILE_KEYS {
        return Err(TweakError::Profile(format!(
            "Cannot export more than {} options in a single profile.",
            MAX_PROFILE_KEYS
        )));
    }
    if path.as_os_str().encode_wide().any(|unit| unit == 0) {
        return Err(TweakError::Safety(
            "Profile export path must not contain NUL bytes.".to_string(),
        ));
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(TweakError::Safety(format!(
            "Path traversal '..' is prohibited in profile export path: {:?}",
            path
        )));
    }
    let file_name = path.file_name().ok_or_else(|| {
        TweakError::Safety(format!(
            "Profile export path must include a target file name: {:?}",
            path
        ))
    })?;

    let parent_dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => {
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                std::env::current_dir()?.join(p)
            }
        }
        _ => std::env::current_dir()?,
    };

    let initial_target = parent_dir.join(file_name);
    if crate::cleaner::is_reparse_point(&initial_target) {
        return Err(TweakError::Safety(format!(
            "Refusing to export profile to a reparse point or symlink: {:?}",
            path
        )));
    }
    reject_reparse_ancestors(&parent_dir)?;

    let bytes = canonical_keys_bytes(keys)?;
    let digest = crate::crypto::compute_sha256(&bytes)?;
    let checksum = format!("sha256:{}", digest);

    let json = serde_json::json!({
        "version": 2,
        "created_at": chrono::Utc::now().to_rfc3339(),
        "keys": keys,
        "checksum": checksum,
        "metadata": {
            "generator": concat!("win-tweak-tool v", env!("CARGO_PKG_VERSION")),
            "count": keys.len()
        }
    });

    let s = serde_json::to_string_pretty(&json)?;

    if !parent_dir.exists() {
        std::fs::create_dir_all(&parent_dir)?;
    }
    reject_reparse_ancestors(&parent_dir)?;

    let canonical_parent = dunce::canonicalize(&parent_dir)?;
    reject_reparse_ancestors(&canonical_parent)?;

    // Hold a verified, delete-locked directory handle on the canonical parent
    // so it cannot be renamed into a junction while we open and write the file.
    let _parent_lock = crate::cleaner::open_verified_dir_handle(&canonical_parent)?;

    let target_path = canonical_parent.join(file_name);
    if crate::cleaner::is_reparse_point(&target_path) {
        return Err(TweakError::Safety(format!(
            "Refusing to export profile to a reparse point or symlink: {:?}",
            target_path
        )));
    }

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&target_path)?;

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let raw_handle = HANDLE(file.as_raw_handle());
    unsafe { GetFileInformationByHandle(raw_handle, &mut info) }.map_err(|e| {
        TweakError::Safety(format!(
            "Failed to verify profile output handle for {:?}: {}",
            target_path, e
        ))
    })?;

    if (info.dwFileAttributes & crate::cleaner::FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Err(TweakError::Safety(format!(
            "Refusing to export profile to a reparse point or symlink: {:?}",
            target_path
        )));
    }
    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
        return Err(TweakError::Safety(format!(
            "Refusing to export profile to a directory: {:?}",
            target_path
        )));
    }

    file.set_len(0)?;
    file.write_all(s.as_bytes())?;
    Ok(())
}

/// Computes an exact dry-run preview of all registry keys/values that applying `keys` would change
pub fn diff_keys(keys: &[String], gui: bool) -> Result<crate::models::ProfileDiffReport> {
    let catalog = crate::catalog::catalog_slice();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();
    validate_keys(keys, &catalog_keys, gui)?;
    // The GUI explicitly labels retired options and filters them on import.
    if !gui {
        let plan = crate::plan::get_tweak_plan(keys, &catalog_keys, false);
        if let Some(item) = plan.items.iter().find(|i| !i.supported) {
            return Err(TweakError::Catalog(format!(
                "{}: {}",
                item.key,
                item.reasons.join(" ")
            )));
        }
    }

    let journal = crate::journal::Journal::new_dry_run();
    journal.clear_recorded_diffs();

    for key in keys {
        let def = crate::catalog::find_tweak(key)
            .ok_or_else(|| TweakError::Catalog(format!("Unknown tweak: {}", key)))?;
        journal.set_current_key(Some(key.clone()));
        (def.apply)(&journal)?;
    }
    journal.set_current_key(None);

    let items = journal.get_recorded_diffs();
    let changes_count = items.iter().filter(|i| i.will_change).count();
    let unchanged_count = items.len().saturating_sub(changes_count);

    let non_reg_keys = [
        (
            "services",
            "Modifies Windows service startup types and runtime states",
        ),
        (
            "aggressive",
            "Modifies Windows service startup types and runtime states (SysMain, WSearch, WerSvc, PcaSvc)",
        ),
        (
            "network",
            "Modifies global TCP stack parameters (AutoTuning, RSS, CUBIC congestion provider) via netsh",
        ),
        (
            "tcp_latency",
            "Modifies global TCP stack parameters (AutoTuning, RSS) via netsh",
        ),
        (
            "gaming_nic",
            "Enables Receive-Side Scaling (RSS) via netsh",
        ),
        (
            "autoBooster",
            "Starts the background Auto-Boost game priority watcher daemon in GUI mode",
        ),
        (
            "autoRamClean",
            "Configures background working-set trimming in the GUI Auto-Boost daemon",
        ),
        (
            "cpu_unpark",
            "Modifies active power scheme processor performance policies via powercfg",
        ),
        (
            "cpu_pcores",
            "Modifies Intel hybrid scheduling policies via powercfg",
        ),
        (
            "timerres",
            "Modifies boot configuration data (BCD dynamic ticks)",
        ),
        ("cleanup", "Deletes temporary files and empties Recycle Bin"),
        (
            "extcleanup",
            "Deletes browser cache files and Windows error reports",
        ),
        (
            "rebuildicons",
            "Deletes and rebuilds Explorer icon/thumbnail caches",
        ),
        ("shadercache", "Clears GPU DX/D3D shader caches"),
        ("winsxs", "Executes DISM Component Cleanup"),
        ("ramopt", "Flushes process working sets via Win32 API"),
        (
            "provisioned_app",
            "Removes provisioned AppX bloatware packages via DISM",
        ),
        (
            "debloat",
            "Removes user-installed bloatware packages via PowerShell AppX cmdlets",
        ),
        (
            "storage_latency",
            "Sets NTFS memory usage and executes fsutil for DisableDeleteNotify",
        ),
    ];

    let mut uncovered_operations = Vec::new();
    for key in keys {
        for (k, desc) in &non_reg_keys {
            if key == *k {
                uncovered_operations.push(format!("{}: {}", key, desc));
            }
        }
        if key.starts_with("dns_") {
            uncovered_operations.push(format!(
                "{}: Configures network adapter DNS server addresses",
                key
            ));
        }
    }

    Ok(crate::models::ProfileDiffReport {
        profile_path: None,
        total_options: keys.len(),
        checksum_verified: None,
        expected_checksum: None,
        calculated_checksum: None,
        items,
        changes_count,
        unchanged_count,
        uncovered_operations,
    })
}

/// Verifies a profile JSON file and previews exact registry changes without modifying the system
pub fn diff_profile(path: &std::path::Path) -> Result<crate::models::ProfileDiffReport> {
    let info = import_profile_with_info(path)?;
    let mut report = diff_keys(&info.keys, false)?;
    report.profile_path = Some(path.display().to_string());
    report.checksum_verified = info.checksum_verified;
    report.expected_checksum = info.expected_checksum;
    report.calculated_checksum = Some(info.calculated_checksum);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    #[test]
    fn test_low_ram_preset_is_valid_and_keeps_windows_search() {
        let catalog: Vec<&str> = crate::catalog::catalog_slice()
            .iter()
            .map(|t| t.key)
            .collect();
        let keys = &super::presets_map()["LowRam"].keys;
        super::validate_keys(keys, &catalog, false).expect("LowRam must be usable from the CLI");
        assert!(!keys.iter().any(|k| k == "aggressive"));
    }

    #[test]
    fn test_profile_volume_uses_only_verified_local_identity() {
        let canonical = r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\";
        let wide = |text: &str| {
            text.encode_utf16()
                .chain(std::iter::once(0))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            parse_local_profile_volume_root(&wide(canonical)).as_deref(),
            Some(canonical)
        );
        assert!(parse_local_profile_volume_root(&wide(r"C:\")).is_none());
        assert!(parse_local_profile_volume_root(&wide(r"\\?\Volume{invalid}\")).is_none());
        assert!(parse_local_profile_volume_root(&wide(canonical.trim_end_matches('\\'))).is_none());
        assert!(
            parse_local_profile_volume_root(&canonical.encode_utf16().collect::<Vec<_>>())
                .is_none()
        );
        assert!(same_volume_mapping("local-volume-1", "LOCAL-VOLUME-1"));
        assert!(!same_volume_mapping(
            "local-volume-1/alias",
            "local-volume-1"
        ));
        assert!(!same_volume_mapping("", ""));
    }

    #[test]
    fn test_validate_and_resolve_volume_root_profile_path() {
        let (root, dirs, leaf) =
            validate_and_resolve_profile_import_path(Path::new(r"C:\profile.json"))
                .expect("File directly under volume root must be accepted");
        assert_eq!(root, PathBuf::from(r"C:\"));
        assert!(dirs.is_empty());
        assert_eq!(leaf, OsString::from("profile.json"));
    }

    #[test]
    fn test_validate_and_resolve_nested_local_profile_path() {
        let (root, dirs, leaf) =
            validate_and_resolve_profile_import_path(Path::new(r"d:\profiles\.\safe.json"))
                .expect("Nested local path with '.' must be accepted");
        assert_eq!(root, PathBuf::from(r"D:\"));
        assert_eq!(dirs, vec![OsString::from("profiles")]);
        assert_eq!(leaf, OsString::from("safe.json"));
    }

    #[test]
    fn test_validate_and_resolve_rejects_unsafe_paths() {
        let unsafe_cases = [
            "",
            "   ",
            r"\\server\share\profile.json",
            "//server/share/profile.json",
            r"\\?\UNC\server\share\profile.json",
            r"\\?\C:\profile.json",
            r"\\.\COM1",
            r"\\.\PhysicalDrive0",
            "//./NUL",
            r"\??\C:\profile.json",
            r"C:\profiles\..\secret.json",
            r"..\secret.json",
            r"C:relative.json",
            r"\root_relative.json",
            r"C:\",
            "CON",
            "NUL",
            "con.json",
            r"C:\Temp\NUL",
            r"C:\Temp\CON\profile.json",
            "COM1",
            "LPT9.json",
            r"C:\Temp\profile.json:ads",
        ];

        for raw in unsafe_cases {
            let res = validate_and_resolve_profile_import_path(Path::new(raw));
            assert!(
                matches!(res, Err(TweakError::Safety(_))),
                "Path {:?} must be rejected with TweakError::Safety, got {:?}",
                raw,
                res
            );
        }

        let nul_wide: Vec<u16> = "C:\\Temp\\prof"
            .encode_utf16()
            .chain(std::iter::once(0))
            .chain("ile.json".encode_utf16())
            .collect();
        let nul_path = PathBuf::from(OsString::from_wide(&nul_wide));
        let res = validate_and_resolve_profile_import_path(&nul_path);
        assert!(
            matches!(res, Err(TweakError::Safety(_))),
            "Path with interior NUL must be rejected with TweakError::Safety, got {:?}",
            res
        );
    }
}
