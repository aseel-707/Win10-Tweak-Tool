use crate::error::{Result, TweakError};
use crate::hardware::get_hardware_diagnostics;
use crate::services::{query_service_status, start_service, stop_service};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskHealthInfo {
    pub friendly_name: String,
    pub health_status: String,
    pub operational_status: String,
    pub is_healthy: bool,
}

/// Validates a WinGet package identifier (`^[A-Za-z0-9][A-Za-z0-9._+-]{2,127}$`, must contain `.` and no `..`).
pub fn is_valid_winget_app_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 3 || bytes.len() > 128 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    if !id.contains('.') || id.contains("..") {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}

pub fn get_winget_exe() -> Result<PathBuf> {
    use windows::core::HSTRING;
    use windows::Management::Deployment::PackageManager;
    let lookup_error =
        |e| TweakError::System(format!("Cannot locate Microsoft App Installer: {e}"));
    let packages = PackageManager::new()
        .map_err(lookup_error)?
        .FindPackagesByUserSecurityIdPackageFamilyName(
            &HSTRING::new(),
            &HSTRING::from("Microsoft.DesktopAppInstaller_8wekyb3d8bbwe"),
        )
        .map_err(lookup_error)?;
    let iter = packages.First().map_err(lookup_error)?;
    while iter.HasCurrent().map_err(lookup_error)? {
        let package = iter.Current().map_err(lookup_error)?;
        let location = package.InstalledPath().map_err(lookup_error)?;
        let path = PathBuf::from(location.to_os_string()).join("winget.exe");
        if path.is_absolute()
            && path.is_file()
            && !path.ancestors().any(crate::cleaner::is_reparse_point)
        {
            return Ok(path);
        }
        iter.MoveNext().map_err(lookup_error)?;
    }
    Err(TweakError::System(
        "WinGet is unavailable in the registered Microsoft App Installer package.".into(),
    ))
}

pub fn test_winget_available() -> bool {
    let Ok(winget) = get_winget_exe() else {
        return false;
    };
    let mut cmd = Command::new(winget);
    cmd.arg("--version");
    match cmd.output() {
        Ok(out) => out.status.success(),
        Err(_) => false,
    }
}

pub fn install_visual_cpp_all_in_one() -> Result<String> {
    let packages = [
        "Microsoft.VCRedist.2005.x86",
        "Microsoft.VCRedist.2005.x64",
        "Microsoft.VCRedist.2008.x86",
        "Microsoft.VCRedist.2008.x64",
        "Microsoft.VCRedist.2010.x86",
        "Microsoft.VCRedist.2010.x64",
        "Microsoft.VCRedist.2012.x86",
        "Microsoft.VCRedist.2012.x64",
        "Microsoft.VCRedist.2013.x86",
        "Microsoft.VCRedist.2013.x64",
        "Microsoft.VCRedist.2015+.x86",
        "Microsoft.VCRedist.2015+.x64",
    ];

    install_selected_winget_apps(&packages.map(str::to_string))
}

pub fn install_directx_runtimes() -> Result<String> {
    install_selected_winget_apps(&["Microsoft.DirectX".to_string()])
}

pub fn install_selected_winget_apps(app_ids: &[String]) -> Result<String> {
    if app_ids.is_empty() {
        return Err(TweakError::Safety(
            "No application IDs provided.".to_string(),
        ));
    }
    for id in app_ids {
        if !is_valid_winget_app_id(id) {
            return Err(TweakError::Safety(format!(
                "Invalid WinGet application ID: '{}'",
                id
            )));
        }
    }
    let winget = get_winget_exe()?;
    let mut failures = Vec::new();
    for id in app_ids {
        let status = Command::new(&winget)
            .args([
                "install",
                "--exact",
                "--id",
                id,
                "--disable-interactivity",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
            ])
            .output();
        if let Err(err) = winget_outcome(status) {
            failures.push(format!("{id}: {err}"));
        }
    }
    if !failures.is_empty() {
        return Err(TweakError::System(format!(
            "{} of {} application(s) failed: {}",
            failures.len(),
            app_ids.len(),
            failures.join("; ")
        )));
    }
    Ok(format!(
        "All {} application(s) are installed.",
        app_ids.len()
    ))
}

fn winget_outcome(result: std::io::Result<std::process::Output>) -> Result<bool> {
    let output = result?;
    if output.status.code().map(|code| code as u32) == Some(0x8A15002B) {
        return Ok(false); // APPINSTALLER_CLI_ERROR_UPDATE_NOT_APPLICABLE
    }
    check_output("WinGet", &output)?;
    Ok(true)
}

fn check_output(label: &str, output: &std::process::Output) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    Err(TweakError::System(format!(
        "{label} failed ({}): {detail}",
        output.status
    )))
}

pub fn upgrade_all_winget_apps() -> Result<String> {
    let output = Command::new(get_winget_exe()?)
        .args([
            "upgrade",
            "--all",
            "--include-unknown",
            "--disable-interactivity",
            "--silent",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ])
        .output();
    Ok(if winget_outcome(output)? {
        "Winget applications upgraded successfully."
    } else {
        "No applicable application updates."
    }
    .to_string())
}

pub fn repair_microsoft_store() -> Result<String> {
    let wsreset = crate::get_system32_exe("wsreset.exe")?;
    let ps = crate::get_system32_exe("powershell.exe")?;
    check_output("wsreset", &Command::new(wsreset).arg("-i").output()?)?;
    let script = r#"$ErrorActionPreference = 'Stop'; $packages = @(Get-AppxPackage -AllUsers -Name Microsoft.WindowsStore); if (!$packages.Count) { throw 'Windows Store package not found' }; foreach ($pkg in $packages) { Add-AppxPackage -DisableDevelopmentMode -Register (Join-Path $pkg.InstallLocation AppXManifest.xml) }"#;
    check_output(
        "Store registration",
        &Command::new(ps)
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output()?,
    )?;
    Ok("Microsoft Store reset and package re-registration completed successfully.".into())
}

fn while_services_stopped(
    services: &[&str],
    query: impl Fn(&str) -> Result<String>,
    stop: impl Fn(&str) -> Result<()>,
    start: impl Fn(&str) -> Result<()>,
    action: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut running = Vec::new();
    for &name in services {
        if crate::services::service_was_running(name, &query(name)?)? {
            running.push(name);
        }
    }
    let mut attempted = Vec::new();
    let mut errors = Vec::new();
    for name in running {
        attempted.push(name); // A stop request may have reached SCM before a timeout.
        if let Err(e) = stop(name) {
            errors.push(format!("Stopping {name}: {e}"));
            break;
        }
    }
    if errors.is_empty() {
        if let Err(e) = action() {
            errors.push(e.to_string());
        }
    }
    for name in attempted.into_iter().rev() {
        if let Err(e) = start(name) {
            errors.push(format!("Restarting {name}: {e}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(TweakError::System(errors.join("; ")))
    }
}

pub fn repair_windows_update() -> Result<String> {
    let cache = crate::cleaner::windows_directory()?.join(r"SoftwareDistribution\Download");
    while_services_stopped(
        &["wuauserv", "cryptSvc", "bits", "msiserver"],
        query_service_status,
        stop_service,
        start_service,
        || crate::cleaner::clear_safe_directory(&cache).map(|_| ()),
    )?;
    Ok("Windows Update services and download cache reset successfully.".into())
}

pub fn repair_audio_and_network() -> Result<String> {
    let netsh = crate::get_system32_exe("netsh.exe")?;
    let ipconfig = crate::get_system32_exe("ipconfig.exe")?;
    while_services_stopped(
        &["Audiosrv", "AudioEndpointBuilder"],
        query_service_status,
        stop_service,
        start_service,
        || {
            check_output(
                "netsh int ip reset",
                &Command::new(&netsh).args(["int", "ip", "reset"]).output()?,
            )?;
            check_output(
                "netsh winsock reset",
                &Command::new(&netsh).args(["winsock", "reset"]).output()?,
            )?;
            check_output(
                "ipconfig /flushdns",
                &Command::new(ipconfig).arg("/flushdns").output()?,
            )
        },
    )?;
    Ok("Audio services restarted and network stack reset completed successfully (restart recommended).".into())
}

pub trait SpoolerServiceController {
    fn is_running(&mut self) -> Result<bool>;
    fn stop(&mut self) -> Result<()>;
    fn start(&mut self) -> Result<()>;
}

pub struct SystemSpoolerController;

impl SpoolerServiceController for SystemSpoolerController {
    fn is_running(&mut self) -> Result<bool> {
        crate::services::service_was_running("Spooler", &query_service_status("Spooler")?)
    }
    fn stop(&mut self) -> Result<()> {
        stop_service("Spooler")
    }
    fn start(&mut self) -> Result<()> {
        start_service("Spooler")
    }
}

pub fn repair_spooler_with_controller<C: SpoolerServiceController>(
    ctrl: &mut C,
    target_spool_dir: Option<&Path>,
    system_root: Option<&Path>,
) -> Result<String> {
    let sysroot = match system_root {
        Some(path) => path.to_path_buf(),
        None => crate::cleaner::windows_directory()?,
    };
    let was_running = ctrl.is_running()?;

    if was_running {
        ctrl.stop().map_err(|e| {
            TweakError::System(format!("Failed to stop print spooler service: {}", e))
        })?;
    }

    let mut clear_error: Option<String> = None;
    let mut files_cleared = 0;

    let print_queue = match target_spool_dir {
        Some(p) => p.to_path_buf(),
        None => sysroot.join("System32\\spool\\PRINTERS"),
    };

    if print_queue.is_dir() {
        let clean_res =
            crate::cleaner::clear_spool_queue_with_stats_with_root(&print_queue, &sysroot);
        match clean_res {
            Ok(stats) => {
                files_cleared = stats.files_removed;
                // Consider files_failed > 0 or dirs_failed > 0 as failure even if errors is empty!
                if stats.files_failed > 0 || stats.dirs_failed > 0 || !stats.errors.is_empty() {
                    let mut details = Vec::new();
                    if stats.files_failed > 0 {
                        details.push(format!("{} files failed to delete", stats.files_failed));
                    }
                    if stats.dirs_failed > 0 {
                        details.push(format!(
                            "{} directories failed to delete",
                            stats.dirs_failed
                        ));
                    }
                    if !stats.errors.is_empty() {
                        details.push(format!("errors: [{}]", stats.errors.join("; ")));
                    }
                    clear_error = Some(format!(
                        "Print spooler queue cleanup failed or was incomplete: {}",
                        details.join(", ")
                    ));
                }
            }
            Err(e) => {
                clear_error = Some(format!("Failed to clear printer spool queue: {}", e));
            }
        }
    } else {
        clear_error = Some(format!(
            "Printer spool queue directory does not exist: {:?}",
            print_queue
        ));
    }

    // Always restore Spooler if it was running, regardless of whether cleanup succeeded or failed
    let restart_err = if was_running {
        ctrl.start()
            .err()
            .map(|e| format!("Failed to restart Spooler service: {}", e))
    } else {
        None
    };

    if let Some(err) = clear_error {
        let extra = restart_err.map(|r| format!("; {}", r)).unwrap_or_default();
        return Err(TweakError::System(format!("{}{}", err, extra)));
    }

    if let Some(err) = restart_err {
        return Err(TweakError::System(err));
    }

    Ok(format!(
        "Print spooler queue cleared successfully ({} file(s) removed) and service state restored.",
        files_cleared
    ))
}

pub fn repair_spooler() -> Result<String> {
    let mut ctrl = SystemSpoolerController;
    repair_spooler_with_controller(&mut ctrl, None, None)
}

pub fn repair_system_files() -> Result<String> {
    let dism = crate::get_system32_exe("dism.exe")?;
    let sfc = crate::get_system32_exe("sfc.exe")?;

    let dism_output = Command::new(&dism)
        .args(["/online", "/cleanup-image", "/restorehealth"])
        .output()
        .map_err(|e| TweakError::System(format!("Failed to execute DISM: {}", e)))?;

    if !dism_output.status.success() {
        let err = String::from_utf8_lossy(&dism_output.stderr);
        let out = String::from_utf8_lossy(&dism_output.stdout);
        let detail = if !err.trim().is_empty() {
            err.trim()
        } else {
            out.trim()
        };
        return Err(TweakError::System(format!(
            "DISM /online /cleanup-image /restorehealth failed (exit code {:?}): {}",
            dism_output.status.code(),
            detail
        )));
    }

    let sfc_output = Command::new(&sfc)
        .arg("/scannow")
        .output()
        .map_err(|e| TweakError::System(format!("Failed to execute SFC: {}", e)))?;

    if !sfc_output.status.success() {
        let err = String::from_utf8_lossy(&sfc_output.stderr);
        let out = String::from_utf8_lossy(&sfc_output.stdout);
        let detail = if !err.trim().is_empty() {
            err.trim()
        } else {
            out.trim()
        };
        return Err(TweakError::System(format!(
            "SFC /scannow failed (exit code {:?}): {}",
            sfc_output.status.code(),
            detail
        )));
    }

    Ok("System file repair (DISM & SFC) completed successfully.".to_string())
}

pub fn test_disk_health() -> Result<Vec<DiskHealthInfo>> {
    let ps = crate::get_system32_exe("powershell.exe")?;
    let cmd = r#"$ErrorActionPreference='Stop'; [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $disks = @(Get-PhysicalDisk | Select-Object FriendlyName, @{n='HealthStatus';e={[string]$_.HealthStatus}}, @{n='OperationalStatus';e={$_.OperationalStatus -join ', '}}); ConvertTo-Json -InputObject $disks -Compress"#;
    let output = Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-Command", cmd])
        .output()?;
    check_output("Get-PhysicalDisk", &output)?;
    parse_disk_health(&output.stdout)
}

fn parse_disk_health(json: &[u8]) -> Result<Vec<DiskHealthInfo>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Disk {
        friendly_name: String,
        health_status: String,
        operational_status: String,
    }
    let disks: Vec<Disk> = serde_json::from_slice(json)?;
    if disks.is_empty() {
        return Err(TweakError::System("No physical disks reported.".into()));
    }
    Ok(disks
        .into_iter()
        .map(|d| DiskHealthInfo {
            is_healthy: d.health_status.eq_ignore_ascii_case("Healthy"),
            friendly_name: d.friendly_name,
            health_status: d.health_status,
            operational_status: d.operational_status,
        })
        .collect())
}

/// Escapes HTML special characters to prevent markup/script injection in exported reports.
pub fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn validate_and_prepare_report_dir(output_dir: &Path) -> Result<PathBuf> {
    if output_dir.to_string_lossy().contains('\0') {
        return Err(TweakError::Safety(
            "Report output directory must not contain NUL bytes".to_string(),
        ));
    }
    if output_dir
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(TweakError::Safety(format!(
            "Path traversal '..' is prohibited in report output directory: {:?}",
            output_dir
        )));
    }
    if crate::cleaner::is_reparse_point(output_dir) {
        return Err(TweakError::Safety(format!(
            "Refusing to write report into reparse point / symlink directory: {:?}",
            output_dir
        )));
    }
    let mut anc = output_dir.parent();
    while let Some(a) = anc {
        if crate::cleaner::is_reparse_point(a) {
            return Err(TweakError::Safety(format!(
                "Refusing to write report when ancestor {:?} is a reparse point / symlink",
                a
            )));
        }
        anc = a.parent();
    }

    std::fs::create_dir_all(output_dir)
        .map_err(|e| TweakError::Safety(format!("Cannot create reports directory: {}", e)))?;

    let canon = dunce::canonicalize(output_dir)
        .map_err(|e| TweakError::Safety(format!("Cannot canonicalize reports directory: {}", e)))?;
    if crate::cleaner::is_reparse_point(&canon) {
        return Err(TweakError::Safety(format!(
            "Report directory resolved to a reparse point: {:?}",
            canon
        )));
    }
    Ok(canon)
}

fn write_report_file_no_overwrite(
    dir: &Path,
    prefix: &str,
    ext: &str,
    content: &[u8],
) -> Result<PathBuf> {
    use std::io::Write;
    let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let primary = dir.join(format!("{}_{}.{}", prefix, timestamp, ext));

    let try_create = |path: &Path| -> std::io::Result<()> {
        if crate::cleaner::is_reparse_point(path) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "Refusing to overwrite reparse point",
            ));
        }
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        f.write_all(content)?;
        Ok(())
    };

    match try_create(&primary) {
        Ok(()) => Ok(primary),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let unique = dir.join(format!(
                "{}_{}_{}.{}",
                prefix,
                timestamp,
                uuid::Uuid::new_v4().simple(),
                ext
            ));
            try_create(&unique).map_err(|err| {
                TweakError::Safety(format!("Failed to write report file {:?}: {}", unique, err))
            })?;
            Ok(unique)
        }
        Err(e) => Err(TweakError::Safety(format!(
            "Failed to write report file {:?}: {}",
            primary, e
        ))),
    }
}

/// Writes a plain-text system report in English (`english = true`) or Arabic.
pub fn export_system_report(output_dir: &Path, english: bool) -> Result<PathBuf> {
    let diag = get_hardware_diagnostics();
    let safe_dir = validate_and_prepare_report_dir(output_dir)?;
    let t = |ar: &'static str, en: &'static str| if english { en } else { ar };
    let (xmp, trim, hags, rec) = if english {
        (
            &diag.xmp_status_en,
            &diag.trim_status_en,
            &diag.hags_status_en,
            &diag.recommendation.name_en,
        )
    } else {
        (
            &diag.xmp_status_ar,
            &diag.trim_status_ar,
            &diag.hags_status_ar,
            &diag.recommendation.name_ar,
        )
    };

    let mut report = String::new();
    report.push_str(
        "================================================================================\n",
    );
    report.push_str(&format!(
        "       {} - WINDOWS 10 & 11 TWEAK TOOL {}\n",
        t("تقرير تشخيص وتحسين النظام", "System Diagnostics Report"),
        env!("CARGO_PKG_VERSION")
    ));
    report.push_str(&format!(
        "       {}: {}\n",
        t("تاريخ التقرير", "Report date"),
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
    ));
    report.push_str(
        "================================================================================\n\n",
    );

    report.push_str(t("[1. مواصفات العتاد والمعالج]\n", "[1. Hardware & CPU]\n"));
    report.push_str(&format!(
        "  {} : {}\n",
        t("المعالج (CPU)", "CPU          "),
        diag.cpu_name
    ));
    report.push_str(&format!(
        "  {} : {}\n",
        t("كرت الشاشة   ", "GPU          "),
        diag.gpu_name
    ));
    report.push_str(&format!(
        "  {} : {:.1} GB ({})\n",
        t("الذاكرة (RAM)", "Memory (RAM) "),
        diag.total_ram_gb,
        diag.channel_mode
    ));
    report.push_str(&format!(
        "  {} : {}\n",
        t("حالة XMP/EXPO", "XMP/EXPO     "),
        xmp
    ));
    report.push_str(&format!(
        "  {} : {}\n",
        t("حالة TRIM    ", "TRIM         "),
        trim
    ));
    report.push_str(&format!(
        "  {} : {}\n\n",
        t("حالة HAGS    ", "HAGS         "),
        hags
    ));

    report.push_str(t(
        "[2. تفاصيل المعمارية والنظام]\n",
        "[2. Architecture & System Details]\n",
    ));
    for detail in &diag.details {
        report.push_str(&format!("  - {}\n", detail));
    }
    report.push_str(&format!(
        "\n{}: {}\n",
        t("الوضع الموصى به", "Recommended preset"),
        rec
    ));
    report.push_str(
        "================================================================================\n",
    );

    write_report_file_no_overwrite(&safe_dir, "SystemReport", "txt", report.as_bytes())
}

/// Writes an HTML benchmark report in English (`english = true`, LTR) or Arabic (RTL).
pub fn export_html_benchmark_report(output_dir: &Path, english: bool) -> Result<PathBuf> {
    let diag = get_hardware_diagnostics();
    let safe_dir = validate_and_prepare_report_dir(output_dir)?;
    let t = |ar: &'static str, en: &'static str| if english { en } else { ar };
    let (lang, dir) = if english {
        ("en", "ltr")
    } else {
        ("ar", "rtl")
    };
    let (trim, hags, xmp, rec) = if english {
        (
            &diag.trim_status_en,
            &diag.hags_status_en,
            &diag.xmp_status_en,
            &diag.recommendation.name_en,
        )
    } else {
        (
            &diag.trim_status_ar,
            &diag.hags_status_ar,
            &diag.xmp_status_ar,
            &diag.recommendation.name_ar,
        )
    };

    let ver = env!("CARGO_PKG_VERSION");
    let title = t(
        "تقرير أداء وتحسين النظام",
        "System Performance & Optimization Report",
    );
    let heading = t(
        "تقرير تحسين واستجابة النظام",
        "System Optimization & Responsiveness Report",
    );
    let date_label = t("تاريخ التقرير", "Report date");
    let metrics_title = t("مؤشرات العتاد الأساسية", "Hardware Metrics");
    let cpu_label = t("المعالج (CPU)", "Processor (CPU)");
    let gpu_label = t("كرت الشاشة (GPU)", "Graphics (GPU)");
    let ram_label = t("حجم وقنوات الذاكرة (RAM)", "Memory size & channels (RAM)");
    let diag_title = t(
        "تشخيص الاستجابة والتسريع العتادي",
        "Responsiveness & Hardware Acceleration",
    );
    let trim_label = t("حالة TRIM لوحدات التخزين", "Storage TRIM status");
    let hags_label = t("حالة جدولة الرسومات HAGS", "GPU scheduling (HAGS)");
    let xmp_label = t("ملف XMP/EXPO لسرعة الرام", "RAM XMP/EXPO profile");
    let rec_label = t("الوضع الموصى به لجهازك", "Recommended preset for this PC");
    let details_title = t("التفاصيل الفنية للنظام", "Technical System Details");
    let html = format!(
        r#"<!DOCTYPE html>
<html lang="{lang}" dir="{dir}">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>{title} - Windows Tweak Tool {ver}</title>
    <style>
        :root {{
            --bg-page: #0d1117;
            --bg-container: #161b22;
            --bg-card: #21262d;
            --border-color: #6e7681;
            --text-primary: #f0f6fc;
            --text-secondary: #c9d1d9;
            --text-muted: #8b949e;
            --accent-heading: #10b981;
            --badge-bg: #10b98122;
            --badge-text: #10b981;
            --badge-border: #10b981;
            --value-color: #58a6ff;
        }}
        @media (prefers-color-scheme: light) {{
            :root {{
                --bg-page: #f6f8fa;
                --bg-container: #ffffff;
                --bg-card: #f6f8fa;
                --border-color: #6e7781;
                --text-primary: #1f2328;
                --text-secondary: #24292f;
                --text-muted: #57606a;
                --accent-heading: #047857;
                --badge-bg: #ecfdf5;
                --badge-text: #065f46;
                --badge-border: #047857;
                --value-color: #0969da;
            }}
        }}
        *, *::before, *::after {{ box-sizing: border-box; }}
        body {{ font-family: 'Segoe UI', Tahoma, Geneva, Verdana, sans-serif; background-color: var(--bg-page); color: var(--text-primary); margin: 0; padding: 24px; direction: {dir}; }}
        .container {{ max-width: 960px; margin: 0 auto; background: var(--bg-container); border-radius: 12px; padding: 32px; border: 1px solid var(--border-color); }}
        .header {{ display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 12px; border-bottom: 1px solid var(--border-color); padding-bottom: 20px; }}
        h1 {{ color: var(--accent-heading); margin: 0; font-size: 24px; overflow-wrap: anywhere; }}
        .report-date {{ color: var(--text-muted); margin: 4px 0 0 0; }}
        .badge {{ background: var(--badge-bg); color: var(--badge-text); border: 1px solid var(--badge-border); padding: 4px 12px; border-radius: 20px; font-weight: bold; font-size: 13px; }}
        .metrics-grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(min(220px, 100%), 1fr)); gap: 16px; margin: 16px 0 24px 0; box-sizing: border-box; }}
        .card {{ background: var(--bg-card); border-radius: 8px; padding: 16px; border: 1px solid var(--border-color); min-width: 0; }}
        .card-title {{ color: var(--text-muted); font-size: 13px; margin-bottom: 8px; overflow-wrap: anywhere; }}
        .card-value {{ color: var(--value-color); font-size: 20px; font-weight: bold; margin: 0; overflow-wrap: anywhere; }}
        .section-title {{ color: var(--text-primary); font-size: 18px; margin: 24px 0 12px 0; border-bottom: 1px solid var(--border-color); padding-bottom: 8px; }}
        ul {{ line-height: 1.8; color: var(--text-secondary); }}
        li {{ overflow-wrap: anywhere; }}
        @media (max-width: 640px) {{
            body {{ padding: 16px 8px; }}
            .container {{ padding: 16px; }}
            ul {{ padding-inline-start: 20px; }}
        }}
        @media (forced-colors: active) {{
            .container, .card, .badge {{ border: 1px solid CanvasText; }}
            .header, .section-title {{ border-bottom: 1px solid CanvasText; }}
        }}
    </style>
</head>
<body>
    <div class="container">
        <header class="header">
            <div>
                <h1>{heading} - Windows Tweak Tool</h1>
                <p class="report-date">{date_label}: {}</p>
            </div>
            <span class="badge">Windows 10/11 v{ver}</span>
        </header>

        <main>
            <section aria-labelledby="hardware-metrics-heading">
                <h2 id="hardware-metrics-heading" class="section-title">{metrics_title}</h2>
                <dl class="metrics-grid">
                    <div class="card">
                        <dt class="card-title">{cpu_label}</dt>
                        <dd class="card-value">{}</dd>
                    </div>
                    <div class="card">
                        <dt class="card-title">{gpu_label}</dt>
                        <dd class="card-value">{}</dd>
                    </div>
                    <div class="card">
                        <dt class="card-title">{ram_label}</dt>
                        <dd class="card-value">{:.1} GB ({})</dd>
                    </div>
                </dl>
            </section>

            <section aria-labelledby="diagnostics-heading">
                <h2 id="diagnostics-heading" class="section-title">{diag_title}</h2>
                <ul>
                    <li><strong>{trim_label}:</strong> {}</li>
                    <li><strong>{hags_label}:</strong> {}</li>
                    <li><strong>{xmp_label}:</strong> {}</li>
                    <li><strong>{rec_label}:</strong> {}</li>
                </ul>
            </section>

            <section aria-labelledby="details-heading">
                <h2 id="details-heading" class="section-title">{details_title}</h2>
                <ul>
                    {}
                </ul>
            </section>
        </main>
    </div>
</body>
</html>"#,
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        html_escape(&diag.cpu_name),
        html_escape(&diag.gpu_name),
        diag.total_ram_gb,
        html_escape(&diag.channel_mode),
        html_escape(trim),
        html_escape(hags),
        html_escape(xmp),
        html_escape(rec),
        diag.details
            .iter()
            .map(|d| format!("<li>{}</li>", html_escape(d)))
            .collect::<Vec<_>>()
            .join("\n                    ")
    );

    write_report_file_no_overwrite(&safe_dir, "TweakReport", "html", html.as_bytes())
}

#[cfg(test)]
mod maintenance_result_tests {
    use super::*;
    use std::cell::RefCell;
    use std::os::windows::process::ExitStatusExt;

    #[test]
    fn service_query_must_finish_before_stopping_anything() {
        for status in ["Paused", "StopPending", "Unknown"] {
            let result = while_services_stopped(
                &["first", "second"],
                |name| Ok(if name == "first" { "Running" } else { status }.into()),
                |_| panic!("stop called"),
                |_| panic!("start called"),
                || panic!("action called"),
            );
            assert!(result.unwrap_err().to_string().contains(status));
        }
    }

    #[test]
    fn cleanup_and_restart_errors_are_both_reported() {
        let calls = RefCell::new(Vec::new());
        let result = while_services_stopped(
            &["A", "B", "C"],
            |s| Ok(if s == "B" { "Stopped" } else { "Running" }.into()),
            |s| {
                calls.borrow_mut().push(format!("stop {s}"));
                Ok(())
            },
            |s| {
                calls.borrow_mut().push(format!("start {s}"));
                if s == "C" {
                    Err(TweakError::Service("restart failed".into()))
                } else {
                    Ok(())
                }
            },
            || Err(TweakError::Safety("file locked".into())),
        );
        assert_eq!(*calls.borrow(), ["stop A", "stop C", "start C", "start A"]);
        let error = result.unwrap_err().to_string();
        assert!(error.contains("file locked") && error.contains("restart failed"));
    }

    #[test]
    fn winget_distinguishes_success_no_updates_and_partial_failure() {
        let output = |code| {
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(code),
                stdout: b"package result".to_vec(),
                stderr: vec![],
            })
        };
        assert!(winget_outcome(output(0)).unwrap());
        assert!(!winget_outcome(output(0x8A15002B)).unwrap());
        assert!(winget_outcome(output(0x8A15002C))
            .unwrap_err()
            .to_string()
            .contains("package result"));
    }

    #[test]
    fn disk_health_requires_valid_nonempty_records() {
        for data in ["[]", "null", "invalid", "[{}]"] {
            assert!(parse_disk_health(data.as_bytes()).is_err());
        }
        let disks = parse_disk_health(
            br#"[{"FriendlyName":"SSD","HealthStatus":"Healthy","OperationalStatus":"OK"}]"#,
        )
        .unwrap();
        assert!(disks[0].is_healthy);
        assert_eq!(disks[0].operational_status, "OK");
    }
}
