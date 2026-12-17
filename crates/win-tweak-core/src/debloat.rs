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
pub fn installed_packages_checked() -> Result<Vec<UwpPackageInfo>> {
    query_packages("Get-AppxPackage -ErrorAction Stop | Select-Object Name, PackageFullName, PackageFamilyName, InstallLocation")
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

#[derive(Debug, Default, PartialEq, Eq)]
struct BatchCommandResults {
    ok: std::collections::HashSet<String>,
    err: std::collections::HashMap<String, String>,
}

fn parse_batch_output(stdout: &str) -> BatchCommandResults {
    let mut results = BatchCommandResults::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(key) = trimmed.strip_prefix("OK:") {
            if !key.is_empty() {
                results.ok.insert(key.to_string());
            }
        } else if let Some(rest) = trimmed.strip_prefix("ERR:") {
            if let Some((key, msg)) = rest.split_once('|') {
                if !key.is_empty() {
                    results.err.insert(key.to_string(), msg.trim().to_string());
                }
            }
        }
    }
    results
}

fn partition_provisioned_candidates(
    provisioned: Vec<ProvisionedPackageInfo>,
) -> (Vec<ProvisionedPackageInfo>, Vec<String>) {
    let mut candidates = Vec::new();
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
            candidates.push(pkg);
        }
    }

    (candidates, errors)
}

const PROVISIONED_PURGE_PS_SCRIPT: &str = "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $pkgs = $env:WTT_PROVISIONED_LIST -split \"`n\" | Where-Object { $_ -ne '' }; foreach ($p in $pkgs) { try { Remove-AppxProvisionedPackage -Online -PackageName $p -ErrorAction Stop | Out-Null; Write-Output \"OK:$p\" } catch { $msg = ($_.Exception.Message -replace '[\\r\\n]+', ' ').Trim(); Write-Output \"ERR:$p|$msg\" } }";

fn purge_provisioned_bloatware_with<FList, FPs, FDism>(
    journal: &Journal,
    list_provisioned: FList,
    run_ps_batch: FPs,
    mut run_dism_single: FDism,
) -> Result<Vec<String>>
where
    FList: FnOnce() -> Result<Vec<ProvisionedPackageInfo>>,
    FPs: FnOnce(&str) -> (BatchCommandResults, String),
    FDism: FnMut(&str) -> std::result::Result<(), String>,
{
    if journal.is_dry_run() {
        return Ok(Vec::new());
    }
    let provisioned = list_provisioned()?;
    let (candidates, mut errors) = partition_provisioned_candidates(provisioned);

    if candidates.is_empty() {
        if !errors.is_empty() {
            return Err(TweakError::Debloat(format!(
                "Failed to purge {} provisioned package(s): {}",
                errors.len(),
                errors.join("; ")
            )));
        }
        return Ok(Vec::new());
    }

    use crate::models::ProvisionedRemovalOutcome;
    for pkg in &candidates {
        journal.record_provisioned_removal(
            &pkg.package_name,
            &pkg.display_name,
            ProvisionedRemovalOutcome::AttemptedUnknown,
        )?;
    }

    // Batch provisioned removals in a single PowerShell invocation via env var (zero interpolation)
    let pkg_list = candidates
        .iter()
        .map(|p| p.package_name.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let (batch_results, ps_fallback_summary) = run_ps_batch(&pkg_list);

    let mut purged = Vec::new();
    for pkg in candidates {
        if batch_results.ok.contains(&pkg.package_name) {
            journal.record_provisioned_removal(
                &pkg.package_name,
                &pkg.display_name,
                ProvisionedRemovalOutcome::ConfirmedRemoved,
            )?;
            purged.push(pkg.display_name);
            continue;
        }

        let ps_err = batch_results
            .err
            .get(&pkg.package_name)
            .filter(|m| !m.is_empty())
            .map(|m| format!("PowerShell: {}", m))
            .unwrap_or_else(|| ps_fallback_summary.clone());

        // Fallback to DISM only for failed packages
        match run_dism_single(&pkg.package_name) {
            Ok(()) => {
                journal.record_provisioned_removal(
                    &pkg.package_name,
                    &pkg.display_name,
                    ProvisionedRemovalOutcome::ConfirmedRemoved,
                )?;
                purged.push(pkg.display_name);
            }
            Err(dism_err) => {
                errors.push(format!("{}: {}; {}", pkg.package_name, ps_err, dism_err));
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

/// Safely removes provisioned bloatware packages from the Windows image in a single batched PowerShell invocation,
/// falling back to DISM only for failed packages.
pub fn purge_provisioned_bloatware(journal: &Journal) -> Result<Vec<String>> {
    purge_provisioned_bloatware_with(
        journal,
        provisioned_packages_checked,
        |pkg_list| {
            let ps_exec = match crate::get_system32_exe("powershell.exe") {
                Ok(ps) => Command::new(ps)
                    .env("WTT_PROVISIONED_LIST", pkg_list)
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        PROVISIONED_PURGE_PS_SCRIPT,
                    ])
                    .output()
                    .map_err(|e| format!("PowerShell spawn error: {}", e)),
                Err(e) => Err(e.to_string()),
            };

            match ps_exec {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let parsed = parse_batch_output(&stdout);
                    let summary = format!("PowerShell {}", format_cmd_failure(&out));
                    (parsed, summary)
                }
                Err(err) => (BatchCommandResults::default(), err),
            }
        },
        |package_name| {
            let dism_res = match crate::get_system32_exe("dism.exe") {
                Ok(dism) => Command::new(dism)
                    .args([
                        "/Online",
                        "/NoRestart",
                        "/Remove-ProvisionedAppxPackage",
                        &format!("/PackageName:{}", package_name),
                    ])
                    .output()
                    .map_err(|e| format!("DISM spawn error: {}", e)),
                Err(e) => Err(e.to_string()),
            };

            match dism_res {
                Ok(out) if out.status.success() => Ok(()),
                Ok(out) => Err(format!("DISM {}", format_cmd_failure(&out))),
                Err(dism_err) => Err(dism_err),
            }
        },
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct AppxRestoreBatchItem {
    idx: usize,
    manifest: Option<String>,
    family: Option<String>,
}

fn prepare_appx_restore_batch<F>(
    entries: &[AppxSnapshotEntry],
    is_safe_manifest: F,
) -> (Vec<Option<Result<()>>>, Vec<AppxRestoreBatchItem>)
where
    F: Fn(&std::path::Path) -> bool,
{
    let mut results: Vec<Option<Result<()>>> = (0..entries.len()).map(|_| None).collect();
    let mut runnable = Vec::new();

    for (idx, entry) in entries.iter().enumerate() {
        if entry.is_provisioned {
            results[idx] = Some(Err(TweakError::Debloat(format!(
                "Provisioned package removal is irreversible: {} has no documented offline image restoration source",
                entry.package_name
            ))));
            continue;
        }

        let validated_manifest = match &entry.manifest_path {
            Some(manifest) => {
                if !is_safe_manifest(std::path::Path::new(manifest)) {
                    results[idx] = Some(Err(TweakError::Safety(format!(
                        "Refusing unsafe AppX manifest path during rollback: {}",
                        manifest
                    ))));
                    continue;
                }
                Some(manifest.clone())
            }
            None => None,
        };

        let validated_family = if entry.package_family_name.is_empty() {
            None
        } else if crate::is_valid_appx_name(&entry.package_family_name) {
            Some(entry.package_family_name.clone())
        } else if validated_manifest.is_some() {
            // Never pass an invalid family name to PowerShell; rely on manifest restore and
            // preserve its actual failure reason if it fails.
            None
        } else {
            results[idx] = Some(Err(TweakError::Safety(format!(
                "Refusing invalid AppX package family name during rollback: {}",
                entry.package_family_name
            ))));
            continue;
        };

        if validated_manifest.is_none() && validated_family.is_none() {
            results[idx] = Some(Err(TweakError::Debloat(format!(
                "Failed to reinstall or register package {}",
                entry.package_name
            ))));
            continue;
        }

        runnable.push(AppxRestoreBatchItem {
            idx,
            manifest: validated_manifest,
            family: validated_family,
        });
    }

    (results, runnable)
}

fn resolve_appx_restore_results(
    entries: &[AppxSnapshotEntry],
    mut results: Vec<Option<Result<()>>>,
    runnable: &[AppxRestoreBatchItem],
    batch_results: &BatchCommandResults,
    fallback_err: Option<&str>,
) -> Vec<Result<()>> {
    for item in runnable {
        let idx = item.idx;
        let entry = &entries[idx];
        let key = idx.to_string();

        if batch_results.ok.contains(&key) {
            results[idx] = Some(Ok(()));
        } else if let Some(msg) = batch_results.err.get(&key).filter(|m| !m.is_empty()) {
            results[idx] = Some(Err(TweakError::Debloat(format!(
                "Failed to reinstall or register package {}: {}",
                entry.package_name, msg
            ))));
        } else if let Some(err) = fallback_err.filter(|e| !e.is_empty()) {
            results[idx] = Some(Err(TweakError::Debloat(format!(
                "Failed to reinstall or register package {}: {}",
                entry.package_name, err
            ))));
        } else {
            results[idx] = Some(Err(TweakError::Debloat(format!(
                "Failed to reinstall or register package {}",
                entry.package_name
            ))));
        }
    }

    results
        .into_iter()
        .enumerate()
        .map(|(idx, r)| {
            r.unwrap_or_else(|| {
                Err(TweakError::Debloat(format!(
                    "Failed to reinstall or register package {}",
                    entries[idx].package_name
                )))
            })
        })
        .collect()
}

const APPX_RESTORE_PS_SCRIPT: &str = "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $items = @($env:WTT_APPX_RESTORE_JSON | ConvertFrom-Json); foreach ($item in $items) { $restored = $false; $lastErr = ''; if ($null -ne $item.manifest -and $item.manifest -ne '') { try { Add-AppxPackage -DisableDevelopmentMode -Register $item.manifest -ErrorAction Stop | Out-Null; $restored = $true } catch { $lastErr = ($_.Exception.Message -replace '[\\r\\n]+', ' ').Trim() } } if (-not $restored -and $null -ne $item.family -and $item.family -ne '') { try { Add-AppxPackage -RegisterByFamilyName -MainPackage $item.family -ErrorAction Stop | Out-Null; $restored = $true } catch { $lastErr = ($_.Exception.Message -replace '[\\r\\n]+', ' ').Trim() } } if ($restored) { Write-Output \"OK:$($item.idx)\" } else { Write-Output \"ERR:$($item.idx)|$lastErr\" } }";

/// Reinstalls or registers a batch of previously removed AppX packages in a single PowerShell invocation.
/// Pre-validates `is_provisioned`, manifest paths, and package family names in Rust before spawning any subprocess.
pub fn restore_appx_packages(entries: &[AppxSnapshotEntry]) -> Vec<Result<()>> {
    if entries.is_empty() {
        return Vec::new();
    }

    let (results, runnable) =
        prepare_appx_restore_batch(entries, crate::is_safe_appx_manifest_path);

    if runnable.is_empty() {
        return resolve_appx_restore_results(
            entries,
            results,
            &runnable,
            &BatchCommandResults::default(),
            None,
        );
    }

    let json_payload = match serde_json::to_string(&runnable) {
        Ok(json) => json,
        Err(e) => {
            let msg = format!("Failed to serialize AppX restore batch: {}", e);
            return resolve_appx_restore_results(
                entries,
                results,
                &runnable,
                &BatchCommandResults::default(),
                Some(&msg),
            );
        }
    };

    let ps = match crate::get_system32_exe("powershell.exe") {
        Ok(ps) => ps,
        Err(e) => {
            let msg = e.to_string();
            return resolve_appx_restore_results(
                entries,
                results,
                &runnable,
                &BatchCommandResults::default(),
                Some(&msg),
            );
        }
    };

    let output = match Command::new(ps)
        .env("WTT_APPX_RESTORE_JSON", &json_payload)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            APPX_RESTORE_PS_SCRIPT,
        ])
        .output()
    {
        Ok(out) => out,
        Err(e) => {
            let msg = format!("PowerShell spawn error: {}", e);
            return resolve_appx_restore_results(
                entries,
                results,
                &runnable,
                &BatchCommandResults::default(),
                Some(&msg),
            );
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let batch_results = parse_batch_output(&stdout);
    let fallback_err = if output.status.success() {
        None
    } else {
        Some(format_cmd_failure(&output))
    };

    resolve_appx_restore_results(
        entries,
        results,
        &runnable,
        &batch_results,
        fallback_err.as_deref(),
    )
}

/// Reinstalls or registers a previously removed AppX package for rollback
pub fn restore_appx_package(entry: &AppxSnapshotEntry) -> Result<()> {
    restore_appx_packages(std::slice::from_ref(entry))
        .into_iter()
        .next()
        .unwrap_or_else(|| {
            Err(TweakError::Debloat(format!(
                "Failed to reinstall or register package {}",
                entry.package_name
            )))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_batch_output_handles_ok_err_crlf_and_noise() {
        let stdout = "\r\n  noise line\r\nOK:Pkg.One_1.0\r\nERR:Pkg.Two_1.0|Access denied | code 5\r\nERR:MalformedNoPipe\r\nOK:\r\nERR:|missing key\r\nOK:0\r\nERR:1|Not found\r\n";
        let parsed = parse_batch_output(stdout);

        assert!(parsed.ok.contains("Pkg.One_1.0"));
        assert!(parsed.ok.contains("0"));
        assert_eq!(parsed.ok.len(), 2);

        assert_eq!(
            parsed.err.get("Pkg.Two_1.0").map(String::as_str),
            Some("Access denied | code 5")
        );
        assert_eq!(parsed.err.get("1").map(String::as_str), Some("Not found"));
        assert_eq!(parsed.err.len(), 2);
    }

    #[test]
    fn test_partition_provisioned_candidates_filters_safe_protected_and_invalid() {
        let provisioned = vec![
            ProvisionedPackageInfo {
                display_name: "Microsoft.BingNews".to_string(),
                package_name: "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe".to_string(),
            },
            ProvisionedPackageInfo {
                display_name: "Microsoft.WindowsStore".to_string(),
                package_name: "Microsoft.WindowsStore_1.0_neutral_~_8wekyb3d8bbwe".to_string(),
            },
            ProvisionedPackageInfo {
                display_name: "Microsoft.BingWeather".to_string(),
                package_name: "Microsoft.BingWeather; calc".to_string(),
            },
            ProvisionedPackageInfo {
                display_name: "Contoso.EnterpriseApp".to_string(),
                package_name: "Contoso.EnterpriseApp_1.0".to_string(),
            },
        ];

        let (candidates, errors) = partition_provisioned_candidates(provisioned);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].display_name, "Microsoft.BingNews");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("rejected invalid provisioned AppX package name"));
    }

    #[test]
    fn test_restore_appx_packages_empty_slice_returns_empty() {
        assert!(restore_appx_packages(&[]).is_empty());
    }

    #[test]
    fn test_restore_appx_packages_prevalidates_provisioned_unsafe_manifest_and_invalid_family() {
        let entries = vec![
            AppxSnapshotEntry {
                package_name: "Microsoft.BingNews".to_string(),
                package_family_name: "Microsoft.BingNews_8wekyb3d8bbwe".to_string(),
                manifest_path: None,
                is_provisioned: true,
                owners: vec!["provisioned_app".to_string()],
            },
            AppxSnapshotEntry {
                package_name: "Microsoft.BingWeather".to_string(),
                package_family_name: "Microsoft.BingWeather_8wekyb3d8bbwe".to_string(),
                manifest_path: Some(r"C:\Temp\AppxManifest.xml".to_string()),
                is_provisioned: false,
                owners: vec!["debloat".to_string()],
            },
            AppxSnapshotEntry {
                package_name: "Microsoft.People".to_string(),
                package_family_name: "Bad;FamilyName".to_string(),
                manifest_path: None,
                is_provisioned: false,
                owners: vec!["debloat".to_string()],
            },
            AppxSnapshotEntry {
                package_name: "Microsoft.Todos".to_string(),
                package_family_name: String::new(),
                manifest_path: None,
                is_provisioned: false,
                owners: vec!["debloat".to_string()],
            },
        ];

        // None of these are runnable, so no PowerShell process is spawned.
        let results = restore_appx_packages(&entries);
        assert_eq!(results.len(), 4);
        assert!(matches!(results[0], Err(TweakError::Debloat(_))));
        assert!(results[0]
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("irreversible"));
        assert!(matches!(results[1], Err(TweakError::Safety(_))));
        assert!(results[1]
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("unsafe AppX manifest path"));
        assert!(matches!(results[2], Err(TweakError::Safety(_))));
        assert!(results[2]
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("invalid AppX package family name"));
        assert!(matches!(results[3], Err(TweakError::Debloat(_))));
    }

    #[test]
    fn test_prepare_and_resolve_invalid_fallback_family_never_sent_to_powershell() {
        let entries = vec![
            AppxSnapshotEntry {
                package_name: "Microsoft.BingNews".to_string(),
                package_family_name: "Bad;FamilyName".to_string(),
                manifest_path: Some(
                    r"C:\Program Files\WindowsApps\News\AppxManifest.xml".to_string(),
                ),
                is_provisioned: false,
                owners: vec!["debloat".to_string()],
            },
            AppxSnapshotEntry {
                package_name: "Microsoft.BingWeather".to_string(),
                package_family_name: "Bad'Family2".to_string(),
                manifest_path: Some(
                    r"C:\Program Files\WindowsApps\Weather\AppxManifest.xml".to_string(),
                ),
                is_provisioned: false,
                owners: vec!["debloat".to_string()],
            },
        ];

        let (pre_results, runnable) = prepare_appx_restore_batch(&entries, |_| true);
        assert_eq!(runnable.len(), 2);
        // Invalid family names must be stripped from the PowerShell JSON payload
        assert_eq!(runnable[0].family, None);
        assert_eq!(runnable[1].family, None);

        // Simulate entry 0 manifest succeeding and entry 1 manifest failing:
        // entry 1 must preserve the actual manifest failure reason rather than
        // replacing it with the invalid family name error.
        let batch = parse_batch_output("OK:0\nERR:1|Manifest missing\n");
        let final_results =
            resolve_appx_restore_results(&entries, pre_results, &runnable, &batch, None);
        assert!(final_results[0].is_ok());
        assert!(matches!(final_results[1], Err(TweakError::Debloat(_))));
        let err_msg = final_results[1].as_ref().unwrap_err().to_string();
        assert!(err_msg.contains("Manifest missing"));
        assert!(!err_msg.contains("invalid AppX package family name"));

        // Fallback PowerShell error must also be preserved rather than overwritten
        let (pre_results_fb, runnable_fb) = prepare_appx_restore_batch(&entries, |_| true);
        let fb_results = resolve_appx_restore_results(
            &entries,
            pre_results_fb,
            &runnable_fb,
            &BatchCommandResults::default(),
            Some("PowerShell spawn error: access denied"),
        );
        for res in fb_results {
            assert!(matches!(res, Err(TweakError::Debloat(_))));
            let msg = res.unwrap_err().to_string();
            assert!(msg.contains("PowerShell spawn error: access denied"));
            assert!(!msg.contains("invalid AppX package family name"));
        }
    }

    #[test]
    fn test_provisioned_batch_cannot_run_without_a_durable_attempt() {
        let tmp = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
        let result = purge_provisioned_bloatware_with(
            &journal,
            || {
                Ok(vec![ProvisionedPackageInfo {
                    display_name: "Microsoft.BingNews".to_string(),
                    package_name: "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe".to_string(),
                }])
            },
            |_| panic!("no PowerShell call is permitted without journaling"),
            |_| panic!("no DISM call is permitted without journaling"),
        );
        assert!(matches!(result, Err(TweakError::Journal(_))));
    }

    #[test]
    fn test_purge_provisioned_bloatware_keeps_failed_attempts_unconfirmed() {
        let tmp = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
        let snap_path = journal
            .start_snapshot(&["provisioned_app".to_string()])
            .unwrap();
        journal.set_current_key(Some("provisioned_app".to_string()));

        let res = purge_provisioned_bloatware_with(
            &journal,
            || {
                Ok(vec![
                    ProvisionedPackageInfo {
                        display_name: "Microsoft.BingNews".to_string(),
                        package_name: "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe"
                            .to_string(),
                    },
                    ProvisionedPackageInfo {
                        display_name: "Microsoft.BingWeather".to_string(),
                        package_name: "Microsoft.BingWeather_4.55.0_neutral_~_8wekyb3d8bbwe"
                            .to_string(),
                    },
                ])
            },
            |_| {
                (
                    parse_batch_output(
                        "ERR:Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe|Access denied\n\
                         ERR:Microsoft.BingWeather_4.55.0_neutral_~_8wekyb3d8bbwe|Access denied\n",
                    ),
                    "PowerShell failed".to_string(),
                )
            },
            |_| Err("DISM exit code 5".to_string()),
        );

        assert!(matches!(res, Err(TweakError::Debloat(_))));
        journal
            .complete_snapshot("CompletedWithErrors", &[])
            .unwrap();

        let snap: crate::models::Snapshot =
            serde_json::from_str(&std::fs::read_to_string(&snap_path).unwrap()).unwrap();
        assert_eq!(snap.appx.len(), 2);
        assert_eq!(snap.provisioned_removal_outcomes.len(), 2);
        assert!(snap.provisioned_removal_outcomes.values().all(|outcome| {
            *outcome == crate::models::ProvisionedRemovalOutcome::AttemptedUnknown
        }));
    }

    #[test]
    fn test_purge_provisioned_bloatware_confirms_only_positive_results() {
        let tmp = tempfile::tempdir().unwrap();
        let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();
        let snap_path = journal
            .start_snapshot(&["provisioned_app".to_string()])
            .unwrap();
        journal.set_current_key(Some("provisioned_app".to_string()));

        let ps_ok_pkg = "Microsoft.BingNews_4.55.0_neutral_~_8wekyb3d8bbwe";
        let dism_ok_pkg = "Microsoft.BingWeather_4.55.0_neutral_~_8wekyb3d8bbwe";
        let both_fail_pkg = "Microsoft.People_10.0.0_neutral_~_8wekyb3d8bbwe";

        let res = purge_provisioned_bloatware_with(
            &journal,
            || {
                Ok(vec![
                    ProvisionedPackageInfo {
                        display_name: "Microsoft.BingNews".to_string(),
                        package_name: ps_ok_pkg.to_string(),
                    },
                    ProvisionedPackageInfo {
                        display_name: "Microsoft.BingWeather".to_string(),
                        package_name: dism_ok_pkg.to_string(),
                    },
                    ProvisionedPackageInfo {
                        display_name: "Microsoft.People".to_string(),
                        package_name: both_fail_pkg.to_string(),
                    },
                ])
            },
            |_| {
                (
                    parse_batch_output(&format!(
                        "OK:{ps_ok_pkg}\nERR:{dism_ok_pkg}|PS failed\nERR:{both_fail_pkg}|PS failed\n"
                    )),
                    "PowerShell failed".to_string(),
                )
            },
            |pkg| {
                if pkg == dism_ok_pkg {
                    Ok(())
                } else {
                    Err("DISM failed".to_string())
                }
            },
        );

        assert!(matches!(res, Err(TweakError::Debloat(_))));
        journal
            .complete_snapshot("CompletedWithErrors", &[])
            .unwrap();

        let snap: crate::models::Snapshot =
            serde_json::from_str(&std::fs::read_to_string(&snap_path).unwrap()).unwrap();
        assert_eq!(snap.appx.len(), 3);
        assert!(snap
            .appx
            .get(ps_ok_pkg)
            .is_some_and(|e| e.is_provisioned && e.owners == vec!["provisioned_app"]));
        assert!(snap
            .appx
            .get(dism_ok_pkg)
            .is_some_and(|e| e.is_provisioned && e.owners == vec!["provisioned_app"]));
        use crate::models::ProvisionedRemovalOutcome::{AttemptedUnknown, ConfirmedRemoved};
        assert_eq!(
            snap.provisioned_removal_outcomes[&ps_ok_pkg.to_ascii_lowercase()],
            ConfirmedRemoved
        );
        assert_eq!(
            snap.provisioned_removal_outcomes[&dism_ok_pkg.to_ascii_lowercase()],
            ConfirmedRemoved
        );
        assert_eq!(
            snap.provisioned_removal_outcomes[&both_fail_pkg.to_ascii_lowercase()],
            AttemptedUnknown
        );
    }
}
