use crate::error::{Result, TweakError};
use crate::journal::Journal;
use crate::models::AppxSnapshotEntry;
use serde::{Deserialize, Serialize};
use std::process::Command;

pub const SAFE_DEBLOAT_PATTERNS: &[&str] = &[
    "Microsoft.BingNews",
    "Microsoft.BingWeather",
    "Microsoft.BingFinance",
    "Microsoft.BingSports",
    "Microsoft.GetHelp",
    "Microsoft.Getstarted",
    "Microsoft.MicrosoftSolitaireCollection",
    "Microsoft.People",
    "Microsoft.SkypeApp",
    "Microsoft.Todos",
    "Microsoft.YourPhone",
    "Microsoft.ZuneMusic",
    "Microsoft.ZuneVideo",
    "Microsoft.549981C3F5F10", // Cortana
    "Microsoft.WindowsFeedbackHub",
    "Microsoft.MicrosoftOfficeHub",
    "Clipchamp.Clipchamp",
    "Disney",
    "Disney.37853FC22B2CE",
    "SpotifyAB.SpotifyMusic",
    "Netflix",
    "4DF9E0F8.Netflix",
    "TikTok",
    "King.com.CandyCrush",
    "king.com.CandyCrushSaga",
    "king.com.CandyCrushSodaSaga",
];

pub const PROTECTED_APPX_PATTERNS: &[&str] = &[
    "Microsoft.WindowsStore",
    "Microsoft.StorePurchaseApp",
    "Microsoft.WindowsCalculator",
    "Microsoft.WindowsTerminal",
    "Microsoft.DesktopAppInstaller",
    "Microsoft.Windows.Photos",
    "Microsoft.ScreenSketch",
    "Microsoft.SecHealthUI",
    "Microsoft.VCLibs",
    "Microsoft.NET",
    "Microsoft.UI.Xaml",
    "Microsoft.Windows.ShellExperienceHost",
    "Microsoft.Windows.StartMenuExperienceHost",
    "Microsoft.Windows.CloudExperienceHost",
    "Microsoft.Windows.ContentDeliveryManager",
    "Microsoft.Windows.OOBENetworkCaptivePortal",
    "Microsoft.Windows.Search",
    "Microsoft.WindowsNotepad",
    "Microsoft.AAD.BrokerPlugin",
    "Microsoft.AccountsControl",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct UwpPackageInfo {
    pub name: String,
    pub package_full_name: String,
    pub package_family_name: String,
    pub install_location: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProvisionedPackageInfo {
    pub display_name: String,
    pub package_name: String,
}

const PROTECTED_APPX_PATTERNS_LOWER: &[&str] = &[
    "microsoft.windowsstore",
    "microsoft.storepurchaseapp",
    "microsoft.windowscalculator",
    "microsoft.windowsterminal",
    "microsoft.desktopappinstaller",
    "microsoft.windows.photos",
    "microsoft.screensketch",
    "microsoft.sechealthui",
    "microsoft.vclibs",
    "microsoft.net",
    "microsoft.ui.xaml",
    "microsoft.windows.shellexperiencehost",
    "microsoft.windows.startmenuexperiencehost",
    "microsoft.windows.cloudexperiencehost",
    "microsoft.windows.contentdeliverymanager",
    "microsoft.windows.oobenetworkcaptiveportal",
    "microsoft.windows.search",
    "microsoft.windowsnotepad",
    "microsoft.aad.brokerplugin",
    "microsoft.accountscontrol",
];

/// Checks whether a package is permitted to be removed
pub fn is_safe_to_remove(package_name: &str) -> bool {
    let lower = package_name.to_ascii_lowercase();

    // Guard: Must not match any protected OS package
    for protected in PROTECTED_APPX_PATTERNS_LOWER {
        if lower.contains(protected) {
            return false;
        }
    }

    let identity = package_name.split('_').next().unwrap_or(package_name);
    SAFE_DEBLOAT_PATTERNS
        .iter()
        .any(|name| identity.eq_ignore_ascii_case(name))
}

/// Enumerates installed UWP AppX packages on the system
pub fn list_installed_uwp_packages() -> Vec<UwpPackageInfo> {
    installed_packages_checked().unwrap_or_default()
}

pub fn installed_packages_checked() -> Result<Vec<UwpPackageInfo>> {
    query_packages("Get-AppxPackage -ErrorAction Stop | Select-Object Name, PackageFullName, PackageFamilyName, InstallLocation")
}

pub fn list_provisioned_packages() -> Vec<ProvisionedPackageInfo> {
    provisioned_packages_checked().unwrap_or_default()
}

fn provisioned_packages_checked() -> Result<Vec<ProvisionedPackageInfo>> {
    query_packages("Get-AppxProvisionedPackage -Online -ErrorAction Stop | Select-Object DisplayName, PackageName")
}

fn query_packages<T: serde::de::DeserializeOwned>(query: &str) -> Result<Vec<T>> {
    let script = format!("[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $items = @({query}); ConvertTo-Json -Compress -InputObject $items");
    let output = Command::new(crate::get_system32_exe("powershell.exe")?)
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()?;
    if !output.status.success() {
        return Err(TweakError::Debloat(format!(
            "Package enumeration failed: {}",
            format_cmd_failure(&output)
        )));
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn format_cmd_failure(out: &std::process::Output) -> String {
    let err = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let detail = if !err.trim().is_empty() {
        err.trim()
    } else {
        stdout.trim()
    };
    format!("exit code {:?}: {}", out.status.code(), detail)
}

/// Safely removes consumer bloatware UWP packages and records rollback metadata in Journal
pub fn remove_uwp_bloatware(journal: &Journal) -> Result<Vec<String>> {
    if journal.is_dry_run() {
        return Ok(Vec::new());
    }
    let installed = installed_packages_checked()?;
    let mut candidates: Vec<UwpPackageInfo> = Vec::new();
    let mut errors = Vec::new();

    for pkg in installed {
        if is_safe_to_remove(&pkg.name) || is_safe_to_remove(&pkg.package_full_name) {
            if !crate::is_valid_appx_name(&pkg.package_full_name) {
                errors.push(format!(
                    "{}: rejected invalid AppX full name '{}'",
                    pkg.name, pkg.package_full_name
                ));
                continue;
            }
            let manifest_path = pkg
                .install_location
                .as_ref()
                .map(|p| format!("{}\\AppxManifest.xml", p));

            // Record in journal snapshot BEFORE removing
            journal.save_appx_original_state(
                &pkg.package_full_name,
                &pkg.package_family_name,
                false,
                manifest_path,
            )?;
            candidates.push(pkg);
        }
    }

    if candidates.is_empty() {
        if !errors.is_empty() {
            return Err(TweakError::Debloat(format!(
                "Failed to remove {} UWP package(s): {}",
                errors.len(),
                errors.join("; ")
            )));
        }
        return Ok(Vec::new());
    }

    // Batch package removals in a single PowerShell invocation passing validated names via env var (zero interpolation)
    let pkg_list = candidates
        .iter()
        .map(|p| p.package_full_name.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let ps = crate::get_system32_exe("powershell.exe")?;
    let ps_script = "$pkgs = $env:WTT_APPX_LIST -split \"`n\" | Where-Object { $_ -ne '' }; foreach ($p in $pkgs) { try { Remove-AppxPackage -Package $p -ErrorAction Stop; Write-Output \"OK:$p\" } catch { Write-Output \"ERR:$p|$($_.Exception.Message)\" } }";
    let output = Command::new(ps)
        .env("WTT_APPX_LIST", &pkg_list)
        .args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
        .output()
        .map_err(|e| TweakError::Debloat(format!("Failed to execute powershell: {}", e)))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut ok_full_names = std::collections::HashSet::new();
    let mut err_by_full_name = std::collections::HashMap::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(pkg_full) = trimmed.strip_prefix("OK:") {
            ok_full_names.insert(pkg_full.to_string());
        } else if let Some(rest) = trimmed.strip_prefix("ERR:") {
            if let Some((pkg_full, msg)) = rest.split_once('|') {
                err_by_full_name.insert(pkg_full.to_string(), msg.to_string());
            }
        }
    }

    let mut removed = Vec::new();
    for pkg in candidates {
        if ok_full_names.contains(&pkg.package_full_name) {
            removed.push(pkg.name);
        } else if let Some(msg) = err_by_full_name.get(&pkg.package_full_name) {
            errors.push(format!("{}: {}", pkg.name, msg));
        } else {
            errors.push(format!("{}: {}", pkg.name, format_cmd_failure(&output)));
        }
    }

    if !errors.is_empty() {
        return Err(TweakError::Debloat(format!(
            "Failed to remove {} UWP package(s): {}",
            errors.len(),
            errors.join("; ")
        )));
    }

    Ok(removed)
}

/// Safely removes provisioned bloatware packages from the Windows image via DISM boundary
pub fn purge_provisioned_bloatware(journal: &Journal) -> Result<Vec<String>> {
    if journal.is_dry_run() {
        return Ok(Vec::new());
    }
    let provisioned = provisioned_packages_checked()?;
    let mut purged = Vec::new();
    let mut errors = Vec::new();

    for pkg in provisioned {
        if is_safe_to_remove(&pkg.display_name) || is_safe_to_remove(&pkg.package_name) {
            if !crate::is_valid_appx_name(&pkg.package_name) {
                errors.push(format!(
                    "{}: rejected invalid provisioned AppX package name",
                    pkg.package_name
                ));
                continue;
            }

            // Record in journal snapshot
            journal.save_appx_original_state(&pkg.package_name, &pkg.display_name, true, None)?;

            // Use DISM boundary command with separated arguments and trusted path
            let dism = crate::get_system32_exe("dism.exe")?;
            let dism_out = Command::new(dism)
                .args([
                    "/Online",
                    "/NoRestart",
                    "/Remove-ProvisionedAppxPackage",
                    &format!("/PackageName:{}", pkg.package_name),
                ])
                .output();

            let dism_err = match dism_out {
                Ok(out) if out.status.success() => {
                    purged.push(pkg.display_name);
                    continue;
                }
                Ok(out) => format!("DISM {}", format_cmd_failure(&out)),
                Err(e) => format!("DISM spawn error: {}", e),
            };

            // Fallback to PowerShell Remove-AppxProvisionedPackage passing name via env var
            let ps_res = match crate::get_system32_exe("powershell.exe") {
                Ok(ps) => Command::new(ps)
                    .env("WTT_PKG", &pkg.package_name)
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        "Remove-AppxProvisionedPackage -Online -PackageName $env:WTT_PKG -ErrorAction Stop",
                    ])
                    .output()
                    .map_err(|e| format!("PowerShell spawn error: {}", e)),
                Err(e) => Err(e.to_string()),
            };

            match ps_res {
                Ok(out) if out.status.success() => {
                    purged.push(pkg.display_name);
                }
                Ok(out) => {
                    errors.push(format!(
                        "{}: {}; PowerShell {}",
                        pkg.package_name,
                        dism_err,
                        format_cmd_failure(&out)
                    ));
                }
                Err(ps_err) => {
                    errors.push(format!("{}: {}; {}", pkg.package_name, dism_err, ps_err));
                }
            }
        }
    }

    if !errors.is_empty() {
        return Err(TweakError::Debloat(format!(
            "Failed to purge {} provisioned package(s): {}",
            errors.len(),
            errors.join("; ")
        )));
    }

    Ok(purged)
}

/// Reinstalls or registers a previously removed AppX package for rollback
pub fn restore_appx_package(entry: &AppxSnapshotEntry) -> Result<()> {
    if entry.is_provisioned {
        return Err(TweakError::Debloat(format!(
            "Provisioned package removal is irreversible: {} has no documented offline image restoration source",
            entry.package_name
        )));
    }

    if let Some(manifest) = &entry.manifest_path {
        let manifest_path = std::path::Path::new(manifest);
        if !crate::is_safe_appx_manifest_path(manifest_path) {
            return Err(TweakError::Safety(format!(
                "Refusing unsafe AppX manifest path during rollback: {}",
                manifest
            )));
        }
        let ps = crate::get_system32_exe("powershell.exe")?;
        let status = Command::new(ps)
            .env("WTT_MANIFEST", manifest)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-AppxPackage -DisableDevelopmentMode -Register $env:WTT_MANIFEST -ErrorAction Stop",
            ])
            .status();

        if let Ok(s) = status {
            if s.success() {
                return Ok(());
            }
        }
    }

    // Fallback: Register by package family name
    if !entry.package_family_name.is_empty() {
        if !crate::is_valid_appx_name(&entry.package_family_name) {
            return Err(TweakError::Safety(format!(
                "Refusing invalid AppX package family name during rollback: {}",
                entry.package_family_name
            )));
        }
        let ps = crate::get_system32_exe("powershell.exe")?;
        let status = Command::new(ps)
            .env("WTT_FAMILY", &entry.package_family_name)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-AppxPackage -RegisterByFamilyName -MainPackage $env:WTT_FAMILY -ErrorAction Stop",
            ])
            .status();

        if let Ok(s) = status {
            if s.success() {
                return Ok(());
            }
        }
    }

    Err(TweakError::Debloat(format!(
        "Failed to reinstall or register package {}",
        entry.package_name
    )))
}
