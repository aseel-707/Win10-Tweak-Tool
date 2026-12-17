//! Static catalog allowlist enumerating all registry key/value pairs, Windows services,
//! BCD elements, and DoH server configurations managed by `win-tweak-core`.
//!
//! Derived from `catalog.rs`, `operations.rs`, `network.rs`, and `startup.rs`.
//! Enforced during snapshot validation (`Journal::validate_snapshot_for_restore_with_startup_dir`)
//! so tampered snapshots cannot execute arbitrary `HKLM`/`HKCU` registry writes,
//! arbitrary service changes, or unauthorized BCD/DoH modifications.

use crate::registry::{normalize_registry_path, strip_ascii_prefix_ci};

/// All static `(registry_path, value_name)` pairs managed by tweaks in `catalog.rs` and `network.rs`.
pub const ALLOWED_REGISTRY_ENTRIES: &[(&str, &str)] = &[
    // HKCU Accessibility & Input
    (
        r"HKCU:\Control Panel\Accessibility\Keyboard Response",
        "Flags",
    ),
    (r"HKCU:\Control Panel\Accessibility\StickyKeys", "Flags"),
    (r"HKCU:\Control Panel\Accessibility\ToggleKeys", "Flags"),
    (r"HKCU:\Control Panel\Desktop", "FontSmoothing"),
    (r"HKCU:\Control Panel\Desktop", "FontSmoothingType"),
    (r"HKCU:\Control Panel\Desktop", "MenuShowDelay"),
    (r"HKCU:\Control Panel\Desktop", "UserPreferencesMask"),
    (r"HKCU:\Control Panel\Desktop\WindowMetrics", "MinAnimate"),
    (r"HKCU:\Control Panel\Keyboard", "KeyboardDelay"),
    (r"HKCU:\Control Panel\Keyboard", "KeyboardSpeed"),
    // HKCU Context Menu & Win11 Classic UI
    (r"HKCU:\Software\Classes\*\shell\TakeOwnership", ""),
    (r"HKCU:\Software\Classes\*\shell\TakeOwnership", "Icon"),
    (r"HKCU:\Software\Classes\*\shell\TakeOwnership\command", ""),
    (
        r"HKCU:\Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32",
        "",
    ),
    (
        r"HKCU:\Software\Classes\Directory\Background\shell\OpenPSAdmin",
        "",
    ),
    (
        r"HKCU:\Software\Classes\Directory\Background\shell\OpenPSAdmin",
        "Icon",
    ),
    (
        r"HKCU:\Software\Classes\Directory\Background\shell\OpenPSAdmin\command",
        "",
    ),
    (r"HKCU:\Software\Classes\Directory\shell\OpenPSAdmin", ""),
    (
        r"HKCU:\Software\Classes\Directory\shell\OpenPSAdmin",
        "Icon",
    ),
    (
        r"HKCU:\Software\Classes\Directory\shell\OpenPSAdmin\command",
        "",
    ),
    // HKCU Gaming, Privacy, Explorer, Shell
    (r"HKCU:\Software\Microsoft\GameBar", "AllowAutoGameMode"),
    (r"HKCU:\Software\Microsoft\GameBar", "AutoGameModeEnabled"),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows Script Host\Settings",
        "Enabled",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
        "Enabled",
    ),
    (
        r"HKCU:\Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications",
        "GlobalUserDisabled",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
        "Value",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam",
        "Value",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
        "SilentInstalledAppsEnabled",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
        "SystemPaneSuggestionsEnabled",
    ),
    (
        r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
        "ShowCopilotButton",
    ),
    (
        r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
        "TaskbarAl",
    ),
    (
        r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
        "TaskbarAnimations",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Serialize",
        "StartupDelayInMSec",
    ),
    (
        r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\VisualEffects",
        "VisualFXSetting",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\GameDVR",
        "AppCaptureEnabled",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\GameDVR",
        "HistoricalCaptureEnabled",
    ),
    (
        r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run",
        "OneDrive",
    ),
    (
        r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Search",
        "BackgroundAppGlobalToggle",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Search",
        "BingSearchEnabled",
    ),
    (
        r"HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Search",
        "CortanaConsent",
    ),
    (
        r"HKCU:\Software\Microsoft\Windows\DWM",
        "ColorizationOpaqueBlend",
    ),
    (r"HKCU:\Software\Microsoft\Windows\DWM", "Composition"),
    (
        r"HKCU:\SOFTWARE\Policies\Microsoft\Windows\Explorer",
        "DisableSearchBoxSuggestions",
    ),
    (
        r"HKCU:\Software\Policies\Microsoft\Windows\WindowsAI",
        "DisableAIDataAnalysis",
    ),
    (
        r"HKCU:\Software\Policies\Microsoft\Windows\WindowsCopilot",
        "TurnOffWindowsCopilot",
    ),
    (r"HKCU:\System\GameConfigStore", "GameDVR_Enabled"),
    (r"HKCU:\System\GameConfigStore", "GameDVR_FSEBehaviorMode"),
    // HKLM Gaming, Multimedia, DWM, Security, Policies
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\cs2.exe\PerfOptions",
        "CpuPriorityClass",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\cs2.exe\PerfOptions",
        "IoPriority",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile",
        "NetworkThrottlingIndex",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile",
        "SystemResponsiveness",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games",
        "GPU Priority",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games",
        "Priority",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games",
        "Scheduling Category",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games",
        "SFIO Priority",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows Script Host\Settings",
        "Enabled",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer",
        "NoAutorun",
    ),
    (
        r"HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer",
        "NoDriveTypeAutoRun",
    ),
    (r"HKLM:\SOFTWARE\Microsoft\Windows\Dwm", "OverlayTestMode"),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Edge",
        "BackgroundModeEnabled",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Edge",
        "StartupBoostEnabled",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\SQMClient\Windows",
        "CEIPEnable",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender",
        "PUAProtection",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender\Policy Manager",
        "AllowCloudProtection",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection",
        "DisableRealtimeMonitoring",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\ASR",
        "ExploitGuard_ASR_Rules",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\ASR\Rules",
        "D4F940AB-401B-4EFC-AADC-AD5F3C50688A",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\ASR\Rules",
        "3B576C26-A4EC-4529-8536-B80A7769E899",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\ASR\Rules",
        "75668C1F-73B5-4CF0-BB93-3ECF5CB7CC84",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\ASR\Rules",
        "92E97FA1-2EDF-4476-BDD6-9DD0B4DDDC7B",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access",
        "EnableControlledFolderAccess",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows NT\DNSClient",
        "EnableAutoDoh",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows NT\DNSClient",
        "EnableMulticast",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
        "AllowTelemetry",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\GameDVR",
        "AllowGameDVR",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\Kernel DMA Protection",
        "DeviceEnumerationPolicy",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\LocationAndSensors",
        "DisableLocation",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\OneDrive",
        "DisableFileSyncNGSC",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\System",
        "EnableActivityFeed",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\Windows Search",
        "AllowCortana",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
        "DisableAIDataAnalysis",
    ),
    (
        r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsCopilot",
        "TurnOffWindowsCopilot",
    ),
    // HKLM System / Kernel / Network
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity",
        "Enabled",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem",
        "DisableDeleteNotification",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem",
        "NtfsDisable8dot3NameCreation",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem",
        "NtfsDisableLastAccessUpdate",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem",
        "NtfsMemoryUsage",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers",
        "HwSchMode",
    ),
    (r"HKLM:\SYSTEM\CurrentControlSet\Control\Lsa", "RunAsPPL"),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\Power\PowerThrottling",
        "PowerThrottlingOff",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\PriorityControl",
        "Win32PrioritySeparation",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\Remote Assistance",
        "fAllowToGetHelp",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management",
        "DisablePagingExecutive",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Power",
        "HiberbootEnabled",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server\WinStations\RDP-Tcp",
        "UserAuthentication",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Services\LanmanServer\Parameters",
        "AutoShareWks",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Services\LanmanServer\Parameters",
        "SMB1",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters",
        "TcpAckFrequency",
    ),
    (
        r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters",
        "TCPNoDelay",
    ),
];

/// Startup manager Run keys managed by `startup.rs` (values are per-application startup names).
pub const ALLOWED_STARTUP_RUN_KEYS: &[&str] = &[
    r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run",
    r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run_Disabled",
    r"HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
    r"HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run_Disabled",
    r"HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
    r"HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run_Disabled",
];

/// All Windows service names managed by `catalog.rs` (`services` and `aggressive` tweaks).
pub const ALLOWED_SERVICE_NAMES: &[&str] = &[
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
    "SysMain",
    "WSearch",
    "WerSvc",
    "PcaSvc",
];

/// All BCD element names managed by `catalog.rs` (`timerres` tweak).
pub const ALLOWED_BCD_ELEMENTS: &[&str] = &["disabledynamictick"];

/// Canonicalizes a registry path into `HKCU:\<subpath>` or `HKLM:\<subpath>`.
/// Returns `None` if the hive is unsupported or the subpath is empty/malformed.
pub fn canonicalize_registry_path(path: &str) -> Option<String> {
    if path.contains('\0') {
        return None;
    }

    let normalized = normalize_registry_path(path)?;
    if normalized.subpath.is_empty() || normalized.subpath.contains("\\\\") {
        return None;
    }

    Some(format!(
        "{}{}",
        normalized.hive.canonical_prefix(),
        normalized.subpath
    ))
}

/// Returns true iff `canon_path` is exactly
/// `HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{<GUID>}`.
fn is_tcpip_interface_path(canon_path: &str) -> bool {
    let Some(rest) = strip_ascii_prefix_ci(
        canon_path,
        r"HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\",
    ) else {
        return false;
    };
    rest.strip_prefix('{')
        .and_then(|r| r.strip_suffix('}'))
        .is_some_and(crate::is_valid_guid)
}

/// Returns true iff `(path, value_name)` is explicitly permitted by the tweak catalog
/// or belongs to the managed Startup Run keys with a valid non-empty value name.
pub fn is_allowed_registry_target(path: &str, value_name: &str) -> bool {
    if value_name.contains('\0') {
        return false;
    }
    let Some(canon_path) = canonicalize_registry_path(path) else {
        return false;
    };

    if ALLOWED_REGISTRY_ENTRIES
        .iter()
        .any(|&(allowed_path, allowed_name)| {
            canon_path.eq_ignore_ascii_case(allowed_path)
                && value_name.eq_ignore_ascii_case(allowed_name)
        })
    {
        return true;
    }

    // Per-adapter TCP tuning written by the `gaming_nic` tweak
    if (value_name.eq_ignore_ascii_case("TcpAckFrequency")
        || value_name.eq_ignore_ascii_case("TCPNoDelay"))
        && is_tcpip_interface_path(&canon_path)
    {
        return true;
    }

    // Startup manager Run / Run_Disabled keys allow per-application value names
    if !value_name.is_empty()
        && ALLOWED_STARTUP_RUN_KEYS
            .iter()
            .any(|&run_key| canon_path.eq_ignore_ascii_case(run_key))
    {
        return true;
    }

    false
}

/// Returns true iff `name` is a catalog-managed Windows service name.
pub fn is_allowed_service_name(name: &str) -> bool {
    ALLOWED_SERVICE_NAMES
        .iter()
        .any(|&allowed| name.eq_ignore_ascii_case(allowed))
}

/// Returns true iff `name` is a catalog-managed BCD element name.
pub fn is_allowed_bcd_element(name: &str) -> bool {
    ALLOWED_BCD_ELEMENTS
        .iter()
        .any(|&allowed| name.eq_ignore_ascii_case(allowed))
}

/// Returns true iff `(server_address, doh_template)` matches a known preset DoH provider
/// in `crate::network::DNS_PROVIDERS`.
pub fn is_allowed_doh_entry(server_address: &str, doh_template: &str, exists: bool) -> bool {
    let provider = crate::network::DNS_PROVIDERS.iter().find(|p| {
        server_address.eq_ignore_ascii_case(p.primary_ipv4)
            || server_address.eq_ignore_ascii_case(p.secondary_ipv4)
            || p.primary_ipv6
                .is_some_and(|v6| server_address.eq_ignore_ascii_case(v6))
    });

    let Some(provider) = provider else {
        return false;
    };

    if exists || !doh_template.is_empty() {
        doh_template.eq_ignore_ascii_case(provider.doh_template)
    } else {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_canonicalize_registry_path_aliases_and_validation() {
        for alias in [
            r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            r"HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection\",
            r"HKLM:/SOFTWARE/Policies/Microsoft/Windows/DataCollection/",
            r"Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection\",
            r"Microsoft.PowerShell.Core\Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
        ] {
            assert_eq!(
                canonicalize_registry_path(alias).as_deref(),
                Some(r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection")
            );
        }

        for alias in [
            r"HKCU:\Control Panel\Desktop",
            r"HKCU\Control Panel\Desktop\",
            r"HKEY_CURRENT_USER\Control Panel\Desktop",
            r"HKCU:/Control Panel/Desktop/",
        ] {
            assert_eq!(
                canonicalize_registry_path(alias).as_deref(),
                Some(r"HKCU:\Control Panel\Desktop")
            );
        }

        // Validation guardrails preserved: NUL bytes, bare roots / empty subpaths, double backslashes, unsupported hives
        assert!(canonicalize_registry_path("HKCU:\\Software\\Bad\0Key").is_none());
        assert!(canonicalize_registry_path("HKCU:").is_none());
        assert!(canonicalize_registry_path("HKCU").is_none());
        assert!(canonicalize_registry_path(r"HKCU:\").is_none());
        assert!(canonicalize_registry_path("HKEY_LOCAL_MACHINE").is_none());
        assert!(canonicalize_registry_path(r"HKLM:\Software\\Double").is_none());
        assert!(canonicalize_registry_path(r"HKCR:\.exe").is_none());
    }
}
