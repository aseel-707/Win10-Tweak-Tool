pub mod allowlist;
pub mod anticheat;
pub mod bcd;
pub mod bench_baseline;
pub mod catalog;
pub mod cleaner;
pub mod crypto;
pub mod daemon;
pub mod debloat;
pub mod error;
pub mod hardware;
pub mod journal;
pub mod maintenance;
pub mod models;
pub mod network;
pub mod operations;
pub mod plan;
pub mod power;
pub mod presets;
pub mod probe;
pub mod registry;
pub mod restore_point;
pub mod services;
pub mod snapshot_security;
pub mod startup;

pub use anticheat::{
    audit_anticheat_compliance, audit_anticheat_compliance_with_bcd, lock_timer_resolution,
    query_timer_resolution, AntiCheatCheckItem, AntiCheatComplianceReport, ComplianceStatus,
    TimerResolutionInfo, TimerResolutionLock,
};
pub use bcd::{BcdCurrentSnapshot, BcdSnapshotOutcome, SharedBcdSnapshot};
pub use catalog::RiskTier;
pub use cleaner::{
    clear_safe_directory, clear_safe_directory_with_stats, clear_spool_queue_with_stats,
    clear_spool_queue_with_stats_with_root, empty_recycle_bin, open_verified_dir_handle,
    safe_delete_dir_via_handle, safe_delete_file_via_handle, validate_safe_cleanup_path,
    validate_spool_cleanup_path, validate_spool_cleanup_path_with_root,
    verify_ancestor_chain_handles, CleanupStats,
};
pub use crypto::{compute_sha256, verify_sha256};
pub use daemon::{
    get_current_process_memory_mb, install_ctrl_c_handler, install_ctrl_c_signal_handler,
    restore_daemon_boosted_processes, run_auto_boost_daemon, run_auto_boost_daemon_with_signal,
    run_daemon_single_cycle, trim_all_background_working_sets, trim_current_process_working_set,
    BoostedProcessInfo, DaemonConfig, DaemonEvent, DaemonState, DaemonStopSignal,
};
pub use error::{Result, TweakError};
pub use hardware::{
    detect_cpu_architecture, detect_hardware_profile, detect_system_capabilities,
    get_hardware_diagnostics, get_hardware_profile, measure_system_responsiveness,
    recommend_preset, CpuArchitectureInfo, CpuTimesSample, CpuVendor, DpcLatencyReport,
    HardwareDiagnostics, HardwareProfile, LatencyRating, PresetRecommendation, SystemCapabilities,
    SystemTelemetrySampler, SystemTelemetrySnapshot,
};
pub use journal::Journal;
pub use maintenance::{
    export_html_benchmark_report, export_system_report, install_directx_runtimes,
    install_selected_winget_apps, install_visual_cpp_all_in_one, repair_audio_and_network,
    repair_microsoft_store, repair_spooler, repair_spooler_with_controller, repair_system_files,
    repair_windows_update, test_disk_health, test_winget_available, upgrade_all_winget_apps,
    DiskHealthInfo, SpoolerServiceController, SystemSpoolerController,
};
pub use models::*;
pub use presets::{
    diff_keys, diff_profile, export_profile, import_profile, import_profile_with_info,
    ImportedProfileInfo,
};
pub use probe::{
    is_action_only_tweak, probe_all_tweaks, probe_all_tweaks_with_bcd, probe_tweak, probe_tweaks,
};
pub use restore_point::{create_system_restore_point, RestorePointResult};
pub use startup::{get_startup_programs, set_startup_program_state, StartupProgram};

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::{OnceLock, RwLock};

/// Validates that a string is safe to pass to PowerShell (no control chars, NUL,
/// ASCII quotes, Unicode single/double quotes U+2018..=U+201F, or shell metacharacters).
pub fn is_valid_powershell_safe_str(s: &str) -> bool {
    if s.is_empty() || s.len() > 256 {
        return false;
    }
    !s.chars().any(|c| {
        c == '\0'
            || c.is_control()
            || matches!(
                c,
                '\'' | '"'
                    | '\u{2018}'..='\u{201B}'
                    | '\u{201C}'..='\u{201F}'
                    | '`'
                    | '$'
                    | ';'
                    | '|'
                    | '&'
                    | '<'
                    | '>'
            )
    })
}

/// Validates a strict 36-character ASCII hexadecimal GUID (`8-4-4-4-12`).
pub fn is_valid_guid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Validates a Windows service name (non-empty, <= 256 bytes, no NUL, separators, or control chars).
pub fn is_valid_service_name(s: &str) -> bool {
    if s.is_empty() || s.len() > 256 {
        return false;
    }
    !s.chars()
        .any(|c| c == '\0' || c == '\\' || c == '/' || c.is_control())
}

/// Validates an AppX package name or family name (`[A-Za-z0-9._~+-]`, <= 256 bytes, no leading `-` or `..`).
pub fn is_valid_appx_name(s: &str) -> bool {
    if s.is_empty() || s.len() > 256 || s.starts_with('-') || s.contains("..") {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'+' | b'-'))
}

/// Validates a BCD element identifier against the strict allowlist of elements
/// managed by this tool.
pub fn is_valid_bcd_element(s: &str) -> bool {
    s.eq_ignore_ascii_case("disabledynamictick")
}

/// Validates a BCD element value token against the strict allowlist of boolean values.
pub fn is_valid_bcd_value(s: &str) -> bool {
    s.eq_ignore_ascii_case("yes")
        || s.eq_ignore_ascii_case("no")
        || s.eq_ignore_ascii_case("true")
        || s.eq_ignore_ascii_case("false")
        || s.eq_ignore_ascii_case("on")
        || s.eq_ignore_ascii_case("off")
}

/// Validates a BCD `(element, value)` pair against the strict per-element allowlist.
pub fn is_valid_bcd_setting(name: &str, value: &str) -> bool {
    if name.eq_ignore_ascii_case("disabledynamictick") {
        is_valid_bcd_value(value)
    } else {
        false
    }
}

/// Validates a DNS-over-HTTPS (DoH) URI template (`https://`, ASCII graphic, no quotes/metachars).
pub fn is_valid_doh_template(s: &str) -> bool {
    if !s.starts_with("https://") || s.len() <= "https://".len() || s.len() > 512 {
        return false;
    }
    s.bytes().all(|b| {
        b.is_ascii_graphic()
            && !matches!(
                b,
                b'\'' | b'"' | b'`' | b'$' | b';' | b'|' | b'&' | b'<' | b'>' | b'\\'
            )
    })
}

/// Validates an IPv4 or IPv6 address literal.
pub fn is_valid_ip_str(s: &str) -> bool {
    s.parse::<IpAddr>().is_ok()
}

/// Validates that `path` points to a canonical, non-reparse `AppxManifest.xml`
/// inside `%ProgramFiles%\WindowsApps` or `%SystemRoot%\SystemApps`.
pub fn is_safe_appx_manifest_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    if raw.trim().is_empty() || raw.contains('\0') || !path.is_absolute() {
        return false;
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !file_name.eq_ignore_ascii_case("AppxManifest.xml") {
        return false;
    }

    // Reject reparse points on the path or any ancestor before canonicalization
    if cleaner::is_reparse_point(path) {
        return false;
    }
    let mut anc = path.parent();
    while let Some(a) = anc {
        if cleaner::is_reparse_point(a) {
            return false;
        }
        anc = a.parent();
    }

    let Ok(canon) = dunce::canonicalize(path) else {
        return false;
    };
    if !canon.is_file() || cleaner::is_reparse_point(&canon) {
        return false;
    }
    let canon_lower = canon.to_string_lossy().to_ascii_lowercase();

    [
        cleaner::shell_folder(windows::Win32::UI::Shell::CSIDL_PROGRAM_FILES)
            .map(|p| p.join("WindowsApps")),
        cleaner::windows_directory().map(|p| p.join("SystemApps")),
    ]
    .into_iter()
    .flatten()
    .any(|root| {
        !root.ancestors().any(cleaner::is_reparse_point)
            && canon_lower.starts_with(&format!(
                "{}\\",
                root.to_string_lossy()
                    .to_ascii_lowercase()
                    .trim_end_matches('\\')
            ))
    })
}

fn resolve_system32_dir() -> Result<PathBuf> {
    static SYS32_DIR: OnceLock<PathBuf> = OnceLock::new();
    if let Some(cached) = SYS32_DIR.get() {
        return Ok(cached.clone());
    }

    #[cfg(windows)]
    let raw_sys32: Option<PathBuf> = {
        let mut buf = [0u16; 512];
        let len = unsafe {
            windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut buf))
        };
        if len > 0 && (len as usize) < buf.len() {
            let s = String::from_utf16_lossy(&buf[..len as usize]);
            if !s.is_empty() {
                Some(PathBuf::from(s))
            } else {
                None
            }
        } else {
            None
        }
    };

    #[cfg(not(windows))]
    let raw_sys32: Option<PathBuf> = None;

    let sys32 = raw_sys32
        .ok_or_else(|| TweakError::System("Windows did not return its system directory".into()))?;
    let canon = dunce::canonicalize(sys32)?;
    let _ = SYS32_DIR.set(canon.clone());
    Ok(canon)
}

pub fn get_system32_exe(name: &str) -> Result<std::path::PathBuf> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(TweakError::Safety(
            "System executable name must not be empty or contain NUL bytes".to_string(),
        ));
    }

    let req_path = std::path::Path::new(trimmed);
    if req_path.is_absolute()
        || req_path.components().any(|c| {
            matches!(
                c,
                std::path::Component::Prefix(_)
                    | std::path::Component::RootDir
                    | std::path::Component::ParentDir
            )
        })
    {
        return Err(TweakError::Safety(format!(
            "System executable name '{}' must be a relative path inside System32 without traversal",
            name
        )));
    }

    let cache_key = trimmed.to_ascii_lowercase();
    static EXE_CACHE: OnceLock<RwLock<HashMap<String, PathBuf>>> = OnceLock::new();
    let cache = EXE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(guard) = cache.read() {
        if let Some(hit) = guard.get(&cache_key) {
            return Ok(hit.clone());
        }
    }

    let filename = if cache_key.ends_with(".exe") {
        trimmed.to_string()
    } else {
        format!("{}.exe", trimmed)
    };

    let sys32_canon = resolve_system32_dir()?;
    if cleaner::is_reparse_point(&sys32_canon) {
        return Err(TweakError::Safety(
            "System32 directory resolved to a reparse point".to_string(),
        ));
    }
    let sys32_prefix = format!(
        "{}\\",
        sys32_canon
            .to_string_lossy()
            .to_ascii_lowercase()
            .trim_end_matches('\\')
    );

    let verify_within_sys32 = |candidate: &std::path::Path| -> Option<PathBuf> {
        if cleaner::is_reparse_point(candidate) || !candidate.is_file() {
            return None;
        }
        let canon = dunce::canonicalize(candidate).ok()?;
        if cleaner::is_reparse_point(&canon) || !canon.is_file() {
            return None;
        }
        let canon_norm = canon.to_string_lossy().to_ascii_lowercase();
        if canon_norm.starts_with(&sys32_prefix) && canon_norm.ends_with(".exe") {
            Some(canon)
        } else {
            None
        }
    };

    // 1. Direct in System32 (also handles relative subpaths such as WindowsPowerShell\v1.0\powershell.exe)
    let p = sys32_canon.join(&filename);
    if let Some(canon) = verify_within_sys32(&p) {
        if let Ok(mut guard) = cache.write() {
            guard.insert(cache_key, canon.clone());
        }
        return Ok(canon);
    }

    // 2. In WindowsPowerShell\v1.0
    let ps = sys32_canon.join("WindowsPowerShell\\v1.0").join(&filename);
    if let Some(canon) = verify_within_sys32(&ps) {
        if let Ok(mut guard) = cache.write() {
            guard.insert(cache_key, canon.clone());
        }
        return Ok(canon);
    }

    Err(TweakError::System(format!(
        "Trusted system executable '{}' not found in System32 or PowerShell directory",
        name
    )))
}

/// Windows process creation flag that suppresses console window flashes for background subprocesses.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Configures `cmd` to run without creating a visible console window on Windows.
pub fn configure_no_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Builds a `std::process::Command` for `exe` with Windows `CREATE_NO_WINDOW` enabled.
pub fn hidden_command(exe: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(exe);
    configure_no_window(&mut cmd);
    cmd
}

/// Resolves a trusted System32 executable via `get_system32_exe` and returns a `Command`
/// configured with Windows `CREATE_NO_WINDOW` (`0x08000000`).
pub fn system32_command(name: &str) -> Result<std::process::Command> {
    let exe = get_system32_exe(name)?;
    Ok(hidden_command(exe))
}

/// True when the Windows display (UI) language is Arabic (primary language ID `LANG_ARABIC` = 0x01).
pub fn is_arabic_ui_language() -> bool {
    let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    lang_id & 0x3FF == 0x01
}

pub fn is_elevated() -> bool {
    static ELEVATED_CACHE: OnceLock<bool> = OnceLock::new();
    *ELEVATED_CACHE.get_or_init(|| unsafe {
        use windows::Win32::Foundation::{BOOL, HANDLE};
        use windows::Win32::Security::{
            AllocateAndInitializeSid, CheckTokenMembership, FreeSid, PSID, SID_IDENTIFIER_AUTHORITY,
        };
        use windows::Win32::System::SystemServices::SECURITY_BUILTIN_DOMAIN_RID;

        let mut sid = PSID::default();
        let authority = SID_IDENTIFIER_AUTHORITY {
            Value: [0, 0, 0, 0, 0, 5],
        };
        if AllocateAndInitializeSid(
            &authority,
            2,
            SECURITY_BUILTIN_DOMAIN_RID as u32,
            0x00000220,
            0,
            0,
            0,
            0,
            0,
            0,
            &mut sid,
        )
        .is_err()
        {
            return false;
        }

        let mut is_member = BOOL(0);
        // Passing NULL (HANDLE::default()) instructs CheckTokenMembership to use the impersonation token of the calling thread,
        // or duplicate the primary process token to an impersonation token if not impersonating.
        let res = CheckTokenMembership(HANDLE::default(), sid, &mut is_member);
        FreeSid(sid);

        res.is_ok() && is_member.as_bool()
    })
}

fn relaunch_as_admin_inner(args: Option<&str>) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };

    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe_wide: Vec<u16> = OsStr::new(&exe).encode_wide().chain(Some(0)).collect();
    let args_wide: Option<Vec<u16>> =
        args.map(|a| OsStr::new(a).encode_wide().chain(Some(0)).collect());
    let params = args_wide
        .as_ref()
        .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr()));
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("runas"),
            PCWSTR(exe_wide.as_ptr()),
            params,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    // ShellExecuteW returns an HINSTANCE > 32 on success
    (res.0 as usize) > 32
}

pub fn relaunch_as_admin() -> bool {
    relaunch_as_admin_inner(None)
}

pub fn relaunch_as_admin_with_args(args: &str) -> bool {
    relaunch_as_admin_inner((!args.is_empty()).then_some(args))
}

#[cfg(test)]
mod command_helper_tests {
    use super::*;

    #[test]
    fn test_system32_command_rejects_traversal_and_empty() {
        assert!(matches!(system32_command(""), Err(TweakError::Safety(_))));
        assert!(matches!(
            system32_command("..\\cmd.exe"),
            Err(TweakError::Safety(_))
        ));
        assert!(matches!(
            system32_command("C:\\Windows\\System32\\cmd.exe"),
            Err(TweakError::Safety(_))
        ));
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
    }
}
