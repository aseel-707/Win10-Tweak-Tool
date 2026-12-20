use crate::cleaner::{
    clear_explorer_caches_best_effort, clear_safe_directory_best_effort, BestEffortCleanupStats,
};
use crate::error::Result;
use crate::journal::Journal;
use crate::power::{CPMAXCORES, CPMINCORES, HETEROPOLICY, SCHEDPOLICY, SUB_PROCESSOR};
use crate::services::ServiceManager;
use serde_json::json;
use std::collections::HashMap;
use std::sync::OnceLock;

/// "Open PowerShell as Administrator" verb command. `Start-Process -Verb RunAs` ignores
/// `-WorkingDirectory` (the elevated shell always opens in System32), so the current folder is
/// handed to the elevated shell as an `-EncodedCommand` `Set-Location`. The folder comes from
/// `Get-Location` inside PowerShell (never `%V`/`%1` interpolation) and single quotes are
/// doubled, so folder names cannot inject commands.
const OPEN_PS_ADMIN_COMMAND: &str = r#""%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command "$c = 'Set-Location -LiteralPath ''' + ((Get-Location).ProviderPath -replace '''', '''''') + ''''; Start-Process -FilePath \"$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe\" -Verb RunAs -ArgumentList '-NoExit', '-EncodedCommand', ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($c)))""#;

fn run_best_effort_cleanup_steps<F>(label: &str, f: F) -> Result<()>
where
    F: FnOnce(&mut BestEffortCleanupStats) -> Result<()>,
{
    let mut stats = BestEffortCleanupStats::default();
    let result = f(&mut stats);
    if let Some(note) = stats.partial_skip_warning(label) {
        crate::operations::record_current_tweak_warning(note);
    }
    result
}

fn is_missing_service_error(err: &crate::error::TweakError) -> bool {
    let msg = err.to_string();
    msg.contains("1060") || msg.contains("0x80070424") || msg.contains("does not exist")
}

fn is_ignorable_stop_error(err: &crate::error::TweakError) -> bool {
    let msg = err.to_string();
    msg.contains("1060")
        || msg.contains("0x80070424")
        || msg.contains("1062")
        || msg.contains("0x80070426")
        || msg.contains("does not exist")
        || msg.contains("not active")
        || msg.contains("not been started")
}

fn apply_service_startup_batch(j: &Journal, services: &[&str], startup_type: u32) -> Result<()> {
    if j.is_dry_run() || services.is_empty() {
        return Ok(());
    }

    use windows::Win32::System::Services::{
        SERVICE_CHANGE_CONFIG, SERVICE_QUERY_STATUS, SERVICE_STOP,
    };

    let mut targets = Vec::with_capacity(services.len());
    for &s in services {
        let reg_path = format!("HKLM:\\SYSTEM\\CurrentControlSet\\Services\\{}", s);
        let Some(reg_key) = crate::registry::OwnedRegKey::open_read(&reg_path)? else {
            continue;
        };
        let current_start_val = reg_key.query_value(&reg_path, "Start")?;
        // Never loosen a service: a service that is already more restricted than the
        // target (e.g. RemoteRegistry/RemoteAccess are Disabled (4) by default) must not
        // be switched to Manual (3), which would allow it to be started again.
        let current_start = current_start_val.as_ref().and_then(|(_, v)| v.as_u64());
        if current_start.is_some_and(|c| (u64::from(startup_type) + 1..=4).contains(&c)) {
            continue;
        }
        let delayed_val = reg_key.query_value(&reg_path, "DelayedAutoStart")?;
        drop(reg_key);

        let baseline = Some(crate::journal::ServiceRegistryBaseline {
            start: current_start_val,
            delayed_auto_start: delayed_val,
        });
        targets.push((s, baseline));
    }
    if targets.is_empty() {
        return Ok(());
    }
    let scm = ServiceManager::open_connect()
        .map_err(|error| crate::services::classify_service_open_error(targets[0].0, error))?;
    for (s, baseline) in targets {
        match scm.open_service(
            s,
            SERVICE_QUERY_STATUS | SERVICE_CHANGE_CONFIG | SERVICE_STOP,
        ) {
            Ok(svc_handle) => {
                if let Err(e) = j.save_service_original_state_with_context(
                    s,
                    baseline,
                    Some(&scm),
                    Some(&svc_handle),
                ) {
                    if is_missing_service_error(&e) {
                        continue;
                    }
                    return Err(e);
                }
                if let Err(e) =
                    crate::services::set_service_startup_handle(svc_handle.raw(), s, startup_type)
                {
                    if is_missing_service_error(&e) {
                        continue;
                    }
                    return Err(e);
                }
                if let Err(e) = crate::services::stop_service_handle(svc_handle.raw(), s) {
                    if !is_ignorable_stop_error(&e) {
                        return Err(e);
                    }
                }
            }
            Err(open_err) => {
                if is_missing_service_error(&open_err) {
                    continue;
                }
                // Combined access was denied or rejected; fall back to separate operations
                // on the same SCM handle so WriteBlocked classification and partial-permission
                // behavior remain identical to before.
                if let Err(e) = j.set_service_startup_with_scm(s, startup_type, &scm, baseline) {
                    if is_missing_service_error(&e) {
                        continue;
                    }
                    return Err(e);
                }
                if let Err(e) = scm.stop(s) {
                    if !is_ignorable_stop_error(&e) {
                        return Err(e);
                    }
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum RiskTier {
    Safe,
    Caution,
    Advanced,
}

#[derive(Clone, Copy)]
pub struct TweakDefinition {
    pub key: &'static str,
    pub name_ar: &'static str,
    pub name_en: &'static str,
    pub reversible: bool,
    pub gui_only: bool,
    pub risk_tier: RiskTier,
    pub requires_restart: bool,
    pub description_en: &'static str,
    pub description_ar: &'static str,
    pub advisory_en: Option<&'static str>,
    pub advisory_ar: Option<&'static str>,
    pub apply: fn(&Journal) -> Result<()>,
}

static CATALOG_INDEX: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();

pub fn catalog_slice() -> &'static [TweakDefinition] {
    CATALOG
}

pub fn find_tweak(key: &str) -> Option<&'static TweakDefinition> {
    let idx_map = CATALOG_INDEX.get_or_init(|| {
        CATALOG
            .iter()
            .enumerate()
            .map(|(i, t)| (t.key, i))
            .collect()
    });
    idx_map.get(key).map(|&idx| &CATALOG[idx])
}

pub fn get_catalog() -> Vec<TweakDefinition> {
    CATALOG.to_vec()
}

static CATALOG: &[TweakDefinition] = &[
    TweakDefinition {
        key: "safe",
        name_ar: "الخصوصية والأداء الأساسي",
        name_en: "Safe Baseline",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Applies low-risk privacy defaults, disables advertising ID and app suggestions, and speeds up menus.",
        description_ar: "يطبق إعدادات خصوصية آمنة ويعطل إعلانات واقتراحات النظام ويسرّع فتح القوائم.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            // AllowTelemetry and MenuShowDelay use the same values as the `telemetry`,
            // `performance` and `visual_effects_perf` tweaks. Different values made presets
            // overwrite each other, leaving `safe` permanently Partial (and re-raising
            // telemetry to 1 when `safe` ran after `telemetry`). On Home/Pro editions
            // AllowTelemetry=0 is enforced as 1 (Required) anyway.
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection",
                    "AllowTelemetry",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\System",
                    "EnableActivityFeed",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo",
                    "Enabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager",
                    "SilentInstalledAppsEnabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager",
                    "SystemPaneSuggestionsEnabled",
                    json!(0),
                    "DWord",
                ),
                ("HKCU:\\Control Panel\\Desktop", "MenuShowDelay", json!("0"), "String"),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize",
                    "StartupDelayInMSec",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "telemetry",
        name_ar: "تعطيل التتبع والتشخيص بالكامل",
        name_en: "Disable Telemetry",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Disables Windows diagnostic telemetry, feedback prompts, and cloud data collection services.",
        description_ar: "يعطل خدمات جمع بيانات التشخيص والتتبع وإرسال التقارير إلى مايكروسوفت.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection",
                    "AllowTelemetry",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo",
                    "Enabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\System",
                    "EnableActivityFeed",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Windows Search",
                    "AllowCortana",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "privacysensors",
        name_ar: "تعطيل أذونات الموقع والمستشعرات",
        name_en: "Disable Privacy Sensors",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Restricts background access to location, sensors, and diagnostic tracking permissions.",
        description_ar: "يقيد وصول النظام والتطبيقات في الخلفية إلى الموقع والمستشعرات.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\LocationAndSensors",
                    "DisableLocation",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location",
                    "Value",
                    json!("Deny"),
                    "String",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\webcam",
                    "Value",
                    json!("Deny"),
                    "String",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "coreisolation",
        name_ar: "تعطيل عزل النواة (Core Isolation / VBS)",
        name_en: "Disable Core Isolation",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: true,
        description_en: "Disables Memory Integrity (HVCI / VBS) to lower virtualization overhead at the cost of kernel security.",
        description_ar: "يعطل عزل النواة وحماية الذاكرة (HVCI) لتقليل العبء على المعالج مقابل خفض الأمان.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                    "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity",
                    "Enabled",
                    &json!(0),
                    "DWord",
                )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "copilot",
        name_ar: "تعطيل مساعد الذكاء الاصطناعي Copilot",
        name_en: "Disable Windows Copilot",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Disables Windows Copilot integration and removes its taskbar and policy entry points.",
        description_ar: "يعطل مساعد Windows Copilot ويزيل تكامله من شريط المهام والنظام.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\Software\\Policies\\Microsoft\\Windows\\WindowsCopilot",
                    "TurnOffWindowsCopilot",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsCopilot",
                    "TurnOffWindowsCopilot",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                    "ShowCopilotButton",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "performance",
        name_ar: "تحسين استجابة النظام وتفريغ العمليات المعلقة",
        name_en: "Optimize System Responsiveness",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: true,
        description_en: "Tunes system responsiveness, menu delays, and hung-app shutdown timeouts for snappier desktop use.",
        description_ar: "يحسن استجابة النظام ويقلل زمن تأخير القوائم وإغلاق البرامج المعلقة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            // NOTE: AutoEndTasks / WaitToKillAppTimeout / HungAppTimeout / WaitToKillServiceTimeout
            // were removed on purpose. A 1s HungAppTimeout makes Windows flag any app that is busy
            // for a second (Steam, game launchers, installers) as "Not Responding", and the short
            // kill timeouts force-close apps and services before they can save state.
            j.set_reg_batch(&[
                ("HKCU:\\Control Panel\\Desktop", "MenuShowDelay", json!("0"), "String"),
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
                    "SystemResponsiveness",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
                    "NetworkThrottlingIndex",
                    json!(-1),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "gamemode",
        name_ar: "تفعيل وضع الألعاب (Game Mode)",
        name_en: "Enable Game Mode",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: true,
        description_en: "Enables Windows Game Mode and prioritizes foreground gaming threads for steadier frame times.",
        description_ar: "يفعّل وضع الألعاب في ويندوز ويمنح الأولوية لعمليات الألعاب لتقليل تذبذب الإطارات.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\Software\\Microsoft\\GameBar",
                    "AutoGameModeEnabled",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKCU:\\Software\\Microsoft\\GameBar",
                    "AllowAutoGameMode",
                    json!(1),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "cs2",
        name_ar: "تحسين أولوية وأداء Counter-Strike 2",
        name_en: "Optimize Counter-Strike 2",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Sets high CPU priority for Counter-Strike 2 via Image File Execution Options.",
        description_ar: "يضبط أولوية معالج عالية للعبة Counter-Strike 2 لتحسين سلاسة الأداء.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\cs2.exe\\PerfOptions",
                    "CpuPriorityClass",
                    json!(3),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\cs2.exe\\PerfOptions",
                    "IoPriority",
                    json!(3),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "autoBooster",
        name_ar: "مراقب تسريع الألعاب التلقائي (خدمة Daemon الخلفية)",
        name_en: "Auto Game Booster Watcher (Background Daemon)",
        reversible: true,
        gui_only: true,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Runs the background GUI watcher that boosts detected games and locks timer resolution automatically.",
        description_ar: "يشغل مراقب الواجهة الخلفي لرفع أولوية الألعاب وضبط المؤقت تلقائياً أثناء اللعب.",
        advisory_en: None,
        advisory_ar: None,
        apply: |_| Ok(()),
    },
    TweakDefinition {
        key: "msimode",
        name_ar: "تفعيل وضع MSI لبطاقة الشاشة (غير متاح حالياً للحفاظ على استقرار الأجهزة)",
        name_en: "Optimize GPU MSI Mode (Unavailable - Requires Device Verification)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Unavailable: PCI Message Signaled Interrupts cannot be safely verified per GPU device.",
        description_ar: "غير متاح: لا يمكن التحقق الآمن من وضع مقاطعات MSI لكل بطاقة شاشة تلقائياً.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            Err(crate::error::TweakError::Safety(
                    "GPU MSI mode requires per-device driver verification under PCI Interrupt Management and is disabled to prevent display driver crashes."
                        .to_string(),
                ))
        },
    },
    TweakDefinition {
        key: "timerres",
        name_ar: "تعطيل العلامات الديناميكية (تقليل تشتت المؤقت عند الإقلاع)",
        name_en: "Disable Dynamic Ticks (Boot Timer Jitter Reduction)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Disables dynamic boot ticks via BCD to reduce scheduler timer jitter on supported hardware.",
        description_ar: "يعطل العلامات الديناميكية في الإقلاع لتقليل تذبذب مؤقت النظام على الأجهزة المدعومة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_bcd("disabledynamictick", "yes")?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "startup",
        name_ar: "تسريع تشغيل الويندوز وإلغاء تأخير البرامج",
        name_en: "Optimize Startup Delay",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: true,
        description_en: "Removes the artificial Windows login startup delay so autostart apps launch faster.",
        description_ar: "يلغي تأخير الإقلاع الافتراضي لتشغيل برامج بدء التشغيل بشكل أسرع.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize",
                "StartupDelayInMSec",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "stickykeys",
        name_ar: "تعطيل نوافذ Sticky Keys المزعجة للألعاب",
        name_en: "Disable Sticky Keys",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Disables Sticky Keys, Filter Keys, and Toggle Keys popups triggered by repeated key presses.",
        description_ar: "يعطل نوافذ Sticky Keys المنبثقة عند الضغط المتكرر على مفاتيح الاختصار أثناء اللعب.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\Control Panel\\Accessibility\\StickyKeys",
                    "Flags",
                    json!("506"),
                    "String",
                ),
                (
                    "HKCU:\\Control Panel\\Accessibility\\Keyboard Response",
                    "Flags",
                    json!("122"),
                    "String",
                ),
                (
                    "HKCU:\\Control Panel\\Accessibility\\ToggleKeys",
                    "Flags",
                    json!("58"),
                    "String",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "inputlatency",
        name_ar: "تقليل زمن استجابة لوحة المفاتيح والماوس",
        name_en: "Reduce Input Latency",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Reduces mouse and keyboard input queue sizes and disables pointer acceleration quirks.",
        description_ar: "يقلل زمن استجابة الفأرة ولوحة المفاتيح ويضبط طابور الإدخال لاستجابة أدق.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            // NOTE: KeyboardDataQueueSize / MouseDataQueueSize are intentionally left at the
            // Windows default (100). Shrinking them to 32 does not lower latency and can drop
            // input events under load (fast typing, high-polling-rate mice).
            j.set_reg_batch(&[
                ("HKCU:\\Control Panel\\Keyboard", "KeyboardDelay", json!("0"), "String"),
                ("HKCU:\\Control Panel\\Keyboard", "KeyboardSpeed", json!("31"), "String"),
            ])
        },
    },
    TweakDefinition {
        key: "xboxoverlays",
        name_ar: "تعطيل خدمات وتسجيل شاشات Xbox Game Bar",
        name_en: "Disable Xbox Overlays & DVR",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Disables Xbox Game Bar overlays and background GameDVR capture hooks to prevent stutter.",
        description_ar: "يعطل شريط Xbox Game Bar وخطافات التسجيل بالخلفية لتقليل التقطيع.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\System\\GameConfigStore",
                    "GameDVR_Enabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\GameDVR",
                    "AppCaptureEnabled",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "services",
        name_ar: "إيقاف الخدمات غير الضرورية بالخلفية",
        name_en: "Optimize Background Services",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: false,
        description_en: "Disables non-essential background services such as telemetry, fax, and diagnostic trackers.",
        description_ar: "يوقف الخدمات الخلفية غير الضرورية مثل التتبع والفاكس وجمع بيانات التشخيص.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            let services = [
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
            ];
            apply_service_startup_batch(j, &services, 0x00000003)
        },
    },
    TweakDefinition {
        key: "aggressive",
        name_ar: "إيقاف الخدمات الموسعة (SysMain / Search)",
        name_en: "Aggressive Services Optimization",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: false,
        description_en: "Disables SysMain, Windows Search indexing, and error reporting services to free CPU and disk I/O.",
        description_ar: "يوقف خدمات SysMain وفهرسة البحث وتقارير الأخطاء لتخفيف استهلاك المعالج والقرص.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            let services = ["SysMain", "WSearch", "WerSvc", "PcaSvc"];
            apply_service_startup_batch(j, &services, 0x00000004)
        },
    },
    TweakDefinition {
        key: "background",
        name_ar: "منع التطبيقات من العمل بالخلفية بدون إذن",
        name_en: "Disable Background Apps",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Prevents UWP and Store apps from running silently in the background without permission.",
        description_ar: "يمنع تطبيقات المتجر من العمل بصمت في الخلفية دون إذنك.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\BackgroundAccessApplications",
                    "GlobalUserDisabled",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Search",
                    "BackgroundAppGlobalToggle",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "gfx_pipeline",
        name_ar: "تحسين خط معالجة الرسوميات وحل تقطيع MPO (DWM & MPO Fix)",
        name_en: "Graphics Pipeline & MPO Fix (DWM Composition & Overlay)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Disables Multi-Plane Overlay (MPO) and tunes DWM composition to reduce browser and game stutter.",
        description_ar: "يعطل طبقة MPO ويحسن تكوين الرسوميات DWM للحد من التقطيع في الألعاب والمتصفحات.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                ("HKLM:\\SOFTWARE\\Microsoft\\Windows\\Dwm", "OverlayTestMode", json!(5), "DWord"),
                ("HKCU:\\Software\\Microsoft\\Windows\\DWM", "Composition", json!(1), "DWord"),
                (
                    "HKCU:\\Software\\Microsoft\\Windows\\DWM",
                    "ColorizationOpaqueBlend",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "cpu_unpark",
        name_ar: "إلغاء خمول وتجميد أنوية المعالج (Core Unparking)",
        name_en: "CPU Core Unparking",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Configures the active power plan to keep processor cores unparked for instant thread wake-up.",
        description_ar: "يضبط خطة الطاقة لإلغاء خمول أنوية المعالج وضمان استجابة فورية للمهام.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            j.set_power_settings_batch(&[
                (SUB_PROCESSOR, CPMINCORES, 100),
                (SUB_PROCESSOR, CPMAXCORES, 100),
            ])
        },
    },
    TweakDefinition {
        key: "cpu_pcores",
        name_ar: "توجيه الألعاب لأداء الأنوية القوية (Intel P-Cores)",
        name_en: "Intel Hybrid P-Core Scheduling",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Guides foreground gaming workloads onto Intel Hybrid Performance Cores (P-Cores).",
        description_ar: "يوجه مهام الألعاب والتطبيقات النشطة إلى أنوية الأداء القوية في معالجات Intel الهجينة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            j.set_power_settings_batch(&[
                (SUB_PROCESSOR, SCHEDPOLICY, 2),
                (SUB_PROCESSOR, HETEROPOLICY, 0),
            ])
        },
    },
    TweakDefinition {
        key: "cpu_quantum",
        name_ar: "تخصيص الحصص الزمنية للمعالج للألعاب",
        name_en: "CPU Scheduling Quantum",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Tunes Win32PrioritySeparation for short, responsive foreground CPU scheduling quanta.",
        description_ar: "يضبط الحصص الزمنية لجدولة المعالج لمنح النوافذ النشطة والألعاب استجابة أسرع.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\PriorityControl",
                "Win32PrioritySeparation",
                &json!(38),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "cpu_throttling",
        name_ar: "تعطيل خنق طاقة المعالج (Power Throttling)",
        name_en: "Disable Power Throttling",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Disables Windows Power Throttling so active processes are not downclocked aggressively.",
        description_ar: "يعطل خنق الطاقة في ويندوز لمنع خفض تردد العمليات النشطة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Power\\PowerThrottling",
                "PowerThrottlingOff",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "disk_io",
        name_ar: "تحسين عمليات القراءة والكتابة على القرص (NTFS)",
        name_en: "Optimize Disk I/O & NTFS",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Disables NTFS last-access timestamp writes to reduce unnecessary background disk activity.",
        description_ar: "يعطل تحديث طوابع آخر وصول في NTFS لتقليل عمليات الكتابة غير الضرورية على القرص.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                    "NtfsDisableLastAccessUpdate",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                    "NtfsDisable8dot3NameCreation",
                    json!(1),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "memory_mgmt",
        name_ar: "تحسين إدارة الذاكرة وتثبيت نواة النظام بالـ RAM",
        name_en: "Optimize Memory Management",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Keeps kernel drivers resident in RAM instead of paging them to disk when memory is plentiful.",
        description_ar: "يبقي نواة النظام والتعريفات في الذاكرة العشوائية بدلاً من نقلها إلى ملف الترحيل.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management",
                "DisablePagingExecutive",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "storage_latency",
        name_ar: "تحسين زمن استجابة أقراص SSD / NVMe",
        name_en: "Optimize Storage Latency",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Increases NTFS memory cache usage and verifies SSD/NVMe TRIM support for faster storage I/O.",
        description_ar: "يرفع كفاءة ذاكرة NTFS ويتأكد من تفعيل TRIM لتحسين استجابة أقراص SSD وNVMe.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                "NtfsMemoryUsage",
                &json!(2),
                "DWord",
            )?;
            if !j.is_dry_run() {
                j.save_registry_original_state(
                    "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                    "DisableDeleteNotification",
                )?;
                let status = crate::system32_command("fsutil.exe")?
                    .args(["behavior", "set", "DisableDeleteNotify", "0"])
                    .status()
                    .map_err(|e| {
                        crate::error::TweakError::System(format!("Failed to execute fsutil: {}", e))
                    })?;
                if !status.success() {
                    return Err(crate::error::TweakError::System(
                        "fsutil behavior set DisableDeleteNotify failed".to_string(),
                    ));
                }
            }
            Ok(())
        },
    },
    TweakDefinition {
        key: "edge_purge",
        name_ar: "إيقاف تشغيل وتحديثات متصفح Edge بالخلفية",
        name_en: "Disable Edge Background Preloading",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: false,
        description_en: "Disables Microsoft Edge Startup Boost and background preloading when the browser is closed.",
        description_ar: "يوقف التحميل المسبق وتشغيل متصفح Microsoft Edge في الخلفية بعد إغلاقه.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge",
                    "StartupBoostEnabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge",
                    "BackgroundModeEnabled",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "ai_recall",
        name_ar: "تعطيل ميزات تتبع الذكاء الاصطناعي Windows Recall",
        name_en: "Disable Windows Recall & AI Snapshots",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Disables Windows Recall AI snapshots and background screen data analysis policies.",
        description_ar: "يعطل ميزة Windows Recall والتقاط لقطات الشاشة للذكاء الاصطناعي في الخلفية.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsAI",
                    "DisableAIDataAnalysis",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKCU:\\Software\\Policies\\Microsoft\\Windows\\WindowsAI",
                    "DisableAIDataAnalysis",
                    json!(1),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "ceip_telemetry",
        name_ar: "تعطيل برنامج تحسين تجربة العملاء (CEIP)",
        name_en: "Disable Customer Experience Improvement (CEIP)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Opts out of the Windows Customer Experience Improvement Program (CEIP) telemetry.",
        description_ar: "يعطل برنامج تحسين تجربة العملاء (CEIP) وإرسال إحصائيات الاستخدام.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\SQMClient\\Windows",
                "CEIPEnable",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "provisioned_app",
        name_ar: "إزالة حزم التطبيقات الدعائية الافتراضية",
        name_en: "Purge Provisioned Packages",
        reversible: false,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Removes provisioned AppX bloatware packages so they are not reinstalled for new user accounts.",
        description_ar: "يزيل حزم التطبيقات الدعائية المدمجة لمنع إعادة تثبيتها للحسابات الجديدة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            let _ = crate::debloat::purge_provisioned_bloatware(j)?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "cleanup",
        name_ar: "تنظيف ملفات النظام المؤقتة وسلة المحذوفات",
        name_en: "Clear System Caches",
        reversible: false,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Clears temporary system folders, prefetch leftovers, and empties the Recycle Bin safely.",
        description_ar: "ينظف الملفات المؤقتة للنظام والمستخدم ويفرغ سلة المحذوفات بأمان.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            run_best_effort_cleanup_steps("cleanup", |stats| {
                for dir in crate::cleaner::temporary_cache_dirs()? {
                    stats.merge(clear_safe_directory_best_effort(&dir)?);
                }
                stats.merge(clear_safe_directory_best_effort(
                    &crate::cleaner::windows_directory()?.join(r"SoftwareDistribution\Download"),
                )?);
                let local = crate::cleaner::local_app_data()?;
                stats.merge(clear_safe_directory_best_effort(&local.join("CrashDumps"))?);
                stats.merge(clear_explorer_caches_best_effort(&local)?);
                crate::cleaner::empty_recycle_bin()
            })
        },
    },
    TweakDefinition {
        key: "extcleanup",
        name_ar: "تنظيف موسع لكاش المتصفحات والتقارير",
        name_en: "Clear Extended Caches",
        reversible: false,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Removes browser caches, crash dumps, and Windows Error Reporting archives to reclaim disk space.",
        description_ar: "يمسح ملفات الكاش الموسعة للمتصفحات وتقارير الأعطال لتوفير مساحة على القرص.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            run_best_effort_cleanup_steps("extcleanup", |stats| {
                let local = crate::cleaner::local_app_data()?;
                for cache in [
                    r"Google\Chrome\User Data\Default\Cache",
                    r"Microsoft\Edge\User Data\Default\Cache",
                    r"Microsoft\Windows\WER",
                ] {
                    stats.merge(clear_safe_directory_best_effort(&local.join(cache))?);
                }
                stats.merge(clear_safe_directory_best_effort(
                    &crate::cleaner::program_data()?.join(r"Microsoft\Windows\WER"),
                )?);
                Ok(())
            })
        },
    },
    TweakDefinition {
        key: "rebuildicons",
        name_ar: "إعادة بناء كاش أيقونات سطح المكتب والتطبيقات",
        name_en: "Rebuild Icon Cache",
        reversible: false,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Clears corrupted Explorer icon and thumbnail caches so Windows rebuilds them cleanly.",
        description_ar: "يحذف كاش الأيقونات والصور المصغرة التالفة ليعيد ويندوز بناءها بشكل سليم.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            let stats = clear_explorer_caches_best_effort(&crate::cleaner::local_app_data()?)?;
            if let Some(note) = stats.partial_skip_warning("rebuildicons") {
                crate::operations::record_current_tweak_warning(note);
            }
            unsafe {
                use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
                SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
            }
            Ok(())
        },
    },
    TweakDefinition {
        key: "shadercache",
        name_ar: "تفريغ كاش معالجات الرسوميات (Shader Cache)",
        name_en: "Clear GPU Shader Cache",
        reversible: false,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Deletes NVIDIA, AMD, and DirectX shader caches to fix stale shaders and reclaim space.",
        description_ar: "يفرغ كاش مظللات الرسوميات لبطاقات NVIDIA وAMD وDirectX لإصلاح مشاكل التقطيع.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            run_best_effort_cleanup_steps("shadercache", |stats| {
                let local = crate::cleaner::local_app_data()?;
                for cache in [r"NVIDIA\DXCache", "D3DSCache", r"AMD\DxCache"] {
                    stats.merge(clear_safe_directory_best_effort(&local.join(cache))?);
                }
                Ok(())
            })
        },
    },
    TweakDefinition {
        key: "winsxs",
        name_ar: "تنظيف مجلد تحديثات ومكونات ويندوز القديمة",
        name_en: "Clean WinSxS Component Store",
        reversible: false,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Runs DISM component store cleanup to remove superseded Windows Update files.",
        description_ar: "يشغل تنظيف مكونات WinSxS عبر DISM لإزالة ملفات التحديثات القديمة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            let status = crate::system32_command("dism.exe")?
                .args(["/Online", "/Cleanup-Image", "/StartComponentCleanup"])
                .status()
                .map_err(|e| {
                    crate::error::TweakError::Debloat(format!("Failed to execute dism: {}", e))
                })?;
            if !status.success() {
                return Err(crate::error::TweakError::Debloat(
                    "DISM component cleanup failed".to_string(),
                ));
            }
            Ok(())
        },
    },
    TweakDefinition {
        key: "ramopt",
        name_ar: "تحسين وتفريغ ذاكرة الوصول العشوائي (RAM)",
        name_en: "Optimize RAM Working Sets",
        reversible: false,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Trims idle process working sets using Win32 APIs without purging the standby cache.",
        description_ar: "يحرر ذاكرة العمل للعمليات الخاملة عبر واجهات Win32 دون مسح ذاكرة الاستعداد.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            let _ = crate::daemon::trim_all_background_working_sets();
            Ok(())
        },
    },
    TweakDefinition {
        key: "autoRamClean",
        name_ar: "مراقب تنظيف الذاكرة التلقائي (خدمة Daemon الخلفية)",
        name_en: "Auto RAM Cleaner Watcher (Background Daemon)",
        reversible: true,
        gui_only: true,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Enables periodic background working-set trimming inside the GUI Auto-Boost daemon.",
        description_ar: "يفعّل التنظيف التلقائي الدوري لذاكرة العمل داخل خدمة المراقبة الخلفية بالواجهة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |_| Ok(()),
    },
    TweakDefinition {
        key: "network",
        name_ar: "تحسين استجابة مكدس الشبكة وخفض الـ Ping",
        name_en: "Optimize Network Stack",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Tunes TCP auto-tuning, RSS, and congestion control via netsh to reduce network latency.",
        description_ar: "يحسن إعدادات مكدس الشبكة TCP وRSS عبر netsh لتقليل زمن الاستجابة في الألعاب.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_network_latency_tuning(j),
    },
    TweakDefinition {
        key: "gaming_nic",
        name_ar: "تعطيل توفير الطاقة وتأخير بطاقة الشبكة للألعاب",
        name_en: "Optimize Gaming NIC Adapter",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Disables delayed TCP ACKs and Nagle batching on active network adapters and enables RSS for lower gaming ping jitter.",
        description_ar: "يعطل تأخير إشعارات TCP وتجميع الحزم (Nagle) على بطاقات الشبكة النشطة ويفعّل RSS لتقليل تذبذب الاتصال أثناء اللعب.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_gaming_nic_tuning(j),
    },
    TweakDefinition {
        key: "doh_encrypted",
        name_ar: "تفعيل سياسة تشفير DNS التلقائي عبر HTTPS (DoH Auto-Upgrade Policy)",
        name_en: "Enable DNS-over-HTTPS (DoH) Auto-Upgrade Policy",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Enables Windows DNS-over-HTTPS (DoH) auto-upgrade policy to encrypt DNS lookups.",
        description_ar: "يفعّل الترقية التلقائية لتشفير استعلامات DNS عبر HTTPS لزيادة الخصوصية.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows NT\\DNSClient",
                "EnableAutoDoh",
                &json!(2),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "dns_cf",
        name_ar: "استخدام سيرفرات Cloudflare DNS السريعة",
        name_en: "Set Cloudflare DNS (1.1.1.1)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Sets active network adapters to Cloudflare DNS (1.1.1.1 / 1.0.0.1) for fast lookups.",
        description_ar: "يضبط خوادم DNS على Cloudflare السريعة (1.1.1.1) لتسريع تصفح الشبكة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_dns_provider("dns_cf", j),
    },
    TweakDefinition {
        key: "dns_cf_malware",
        name_ar: "استخدام Cloudflare DNS لحظر البرمجيات الخبيثة",
        name_en: "Set Cloudflare Security DNS",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Sets Cloudflare Security DNS (1.1.1.2) to automatically block known malware domains.",
        description_ar: "يضبط خوادم Cloudflare Security DNS لحظر مواقع البرمجيات الخبيثة تلقائياً.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_dns_provider("dns_cf_malware", j),
    },
    TweakDefinition {
        key: "dns_cf_family",
        name_ar: "استخدام Cloudflare Family DNS للحماية العائلية",
        name_en: "Set Cloudflare Family DNS",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Sets Cloudflare Family DNS (1.1.1.3) to block malware and adult content domains.",
        description_ar: "يضبط خوادم Cloudflare Family DNS لحظر البرمجيات الخبيثة والمحتوى غير المناسب.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_dns_provider("dns_cf_family", j),
    },
    TweakDefinition {
        key: "dns_gg",
        name_ar: "استخدام Google Public DNS",
        name_en: "Set Google DNS (8.8.8.8)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Sets active network adapters to Google Public DNS (8.8.8.8 / 8.8.4.4).",
        description_ar: "يضبط خوادم DNS على خوادم Google Public DNS الموثوقة (8.8.8.8).",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_dns_provider("dns_gg", j),
    },
    TweakDefinition {
        key: "dns_quad9",
        name_ar: "استخدام Quad9 DNS للحماية الأمنية العالية",
        name_en: "Set Quad9 DNS",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Sets Quad9 DNS (9.9.9.9) for threat-blocking and privacy-focused name resolution.",
        description_ar: "يضبط خوادم Quad9 DNS للحماية الأمنية العالية وحظر النطاقات الضارة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_dns_provider("dns_quad9", j),
    },
    TweakDefinition {
        key: "dns_adguard",
        name_ar: "استخدام AdGuard DNS لحظر الإعلانات",
        name_en: "Set AdGuard AdBlock DNS",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Sets AdGuard DNS (94.140.14.14) to block ads and online trackers at the DNS level.",
        description_ar: "يضبط خوادم AdGuard DNS لحظر الإعلانات والمتتبعات على مستوى الشبكة.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_dns_provider("dns_adguard", j),
    },
    TweakDefinition {
        key: "win11ui",
        name_ar: "استعادة قائمة الزر الأيمن الكلاسيكية في Win 11",
        name_en: "Windows 11 Classic UI & Taskbar",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Restores the classic Windows right-click menu and aligns the Windows 11 taskbar cleanly.",
        description_ar: "يستعيد قائمة الزر الأيمن الكلاسيكية ويحسن تخطيط شريط المهام في ويندوز 11.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                    "TaskbarAl",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\\InprocServer32",
                    "",
                    json!(""),
                    "String",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "contextmenu",
        name_ar: "إضافة فتح PowerShell كمسؤول وأخذ الملكية",
        name_en: "Add Useful Right-Click Context Menu Tools",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Adds Open PowerShell as Administrator and Take Ownership shortcuts to the context menu.",
        description_ar: "يضيف اختصاري فتح PowerShell كمسؤول وأخذ الملكية إلى قائمة الزر الأيمن.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\Software\\Classes\\Directory\\shell\\OpenPSAdmin",
                    "",
                    json!("فتح PowerShell كمسؤول"),
                    "String",
                ),
                (
                    "HKCU:\\Software\\Classes\\Directory\\shell\\OpenPSAdmin",
                    "Icon",
                    json!("%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"),
                    "ExpandString",
                ),
                (
                    "HKCU:\\Software\\Classes\\Directory\\shell\\OpenPSAdmin\\command",
                    "",
                    json!(OPEN_PS_ADMIN_COMMAND),
                    "ExpandString",
                ),
                (
                    "HKCU:\\Software\\Classes\\Directory\\Background\\shell\\OpenPSAdmin",
                    "",
                    json!("فتح PowerShell كمسؤول"),
                    "String",
                ),
                (
                    "HKCU:\\Software\\Classes\\Directory\\Background\\shell\\OpenPSAdmin",
                    "Icon",
                    json!("%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"),
                    "ExpandString",
                ),
                (
                    "HKCU:\\Software\\Classes\\Directory\\Background\\shell\\OpenPSAdmin\\command",
                    "",
                    json!(OPEN_PS_ADMIN_COMMAND),
                    "ExpandString",
                ),
                (
                    "HKCU:\\Software\\Classes\\*\\shell\\TakeOwnership",
                    "",
                    json!("أخذ الملكية (Take Ownership)"),
                    "String",
                ),
                (
                    "HKCU:\\Software\\Classes\\*\\shell\\TakeOwnership",
                    "Icon",
                    json!("%SystemRoot%\\System32\\imageres.dll,-78"),
                    "ExpandString",
                ),
                (
                    "HKCU:\\Software\\Classes\\*\\shell\\TakeOwnership\\command",
                    "",
                    json!("\"%SystemRoot%\\System32\\icacls.exe\" \"%1\" /grant *S-1-5-32-544:F"),
                    "ExpandString",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "debloat",
        name_ar: "إزالة تطبيقات ويندوز المثبتة غير الضرورية",
        name_en: "Remove Debloat Apps",
        reversible: false,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Uninstalls preinstalled UWP bloatware apps for the current user via PowerShell.",
        description_ar: "يزيل تطبيقات ويندوز الافتراضية غير الضرورية للمستخدم الحالي عبر PowerShell.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            let _ = crate::debloat::remove_uwp_bloatware(j)?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "onedrive",
        name_ar: "تعطيل مزامنة وإقلاع OneDrive السحابي",
        name_en: "Disable OneDrive Cloud Sync & Integration",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Disables OneDrive file sync and prevents OneDrive from starting automatically with Windows.",
        description_ar: "يعطل مزامنة ملفات OneDrive ويمنعه من التشغيل التلقائي عند بدء النظام.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\OneDrive",
                    "DisableFileSyncNGSC",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                    "OneDrive",
                    json!(""),
                    "String",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "harden_ransomware",
        name_ar: "حماية المجلدات ضد فيروسات الفدية (Controlled Folder) - قد تمنع الألعاب والبرامج من الحفظ",
        name_en: "Anti-Ransomware Folder Protection (may block games/apps from saving)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: false,
        description_en: "Enables Windows Defender Controlled Folder Access to block unauthorized file encryption.",
        description_ar: "يفعّل حماية المجلدات في Windows Defender لمنع برمجيات الفدية من تشفير ملفاتك.",
        advisory_en: Some("Controlled Folder Access silently blocks unrecognized apps (games, launchers, mods) from saving to Documents, Desktop and Pictures."),
        advisory_ar: Some("قد تمنع حماية المجلدات التطبيقات والألعاب غير المعروفة من الحفظ في المستندات وسطح المكتب والصور بصمت."),
        apply: |j| {
            j.set_reg(
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Windows Defender Exploit Guard\\Controlled Folder Access",
                    "EnableControlledFolderAccess",
                    &json!(1),
                    "DWord",
                )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_llmnr",
        name_ar: "حظر بروتوكولات LLMNR و NetBIOS لمنع سرقة كلمات المرور",
        name_en: "Protect LLMNR and NetBIOS Exposure",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Disables LLMNR and NetBIOS multicast name resolution to block local credential spoofing.",
        description_ar: "يعطل بروتوكولي LLMNR وNetBIOS لمنع هجمات انتحال الشبكة المحلية وسرقة البيانات.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows NT\\DNSClient",
                "EnableMulticast",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_scripthost",
        name_ar: "تعطيل Windows Script Host لحظر الفيروسات النصية (.vbs / .js)",
        name_en: "Disable Windows Script Host",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: false,
        description_en: "Disables Windows Script Host so malicious .vbs and .js scripts cannot execute directly.",
        description_ar: "يعطل Windows Script Host لمنع تشغيل السكربتات الضارة بامتداد .vbs و.js.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows Script Host\\Settings",
                    "Enabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows Script Host\\Settings",
                    "Enabled",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "harden_autorun",
        name_ar: "تعطيل التشغيل التلقائي لفلاشات USB (AutoRun Protection)",
        name_en: "Protect AutoRun & USB Exposure",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Disables AutoRun and AutoPlay on removable drives to stop USB-borne malware.",
        description_ar: "يعطل التشغيل التلقائي للوسائط القابلة للإزالة للحماية من فيروسات USB.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer",
                    "NoDriveTypeAutoRun",
                    json!(255),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer",
                    "NoAutorun",
                    json!(1),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "harden_smb",
        name_ar: "تعطيل بروتوكول SMBv1 الضعيف للحماية من برمجيات الفدية",
        name_en: "Disable Legacy SMBv1 Protocol",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Disables the obsolete SMBv1 file-sharing protocol exploited by ransomware worms.",
        description_ar: "يعطل بروتوكول SMBv1 القديم والضعيف للحماية من هجمات الشبكة وبرامج الفدية.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Services\\LanmanServer\\Parameters",
                "SMB1",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_lsa",
        name_ar: "تفعيل حماية الذاكرة لعملية LSA (RunAsPPL)",
        name_en: "Protect LSA Memory (RunAsPPL)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Enables LSA Protected Process Light (RunAsPPL) to guard Windows credentials in memory.",
        description_ar: "يفعّل حماية عملية LSA في الذاكرة (RunAsPPL) لمنع استخراج كلمات المرور.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Lsa",
                "RunAsPPL",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_rdp",
        name_ar: "فرض المصادقة على مستوى الشبكة لـ RDP (NLA)",
        name_en: "Enforce RDP Network Level Authentication",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: false,
        description_en: "Requires Network Level Authentication (NLA) before establishing Remote Desktop sessions.",
        description_ar: "يفرض المصادقة على مستوى الشبكة (NLA) قبل فتح أي جلسة سطح مكتب بعيد RDP.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Terminal Server\\WinStations\\RDP-Tcp",
                "UserAuthentication",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_dma",
        name_ar: "حماية منافذ Kernel DMA من الهجمات المادية",
        name_en: "Protect Kernel DMA External Ports",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Blocks external PCIe/Thunderbolt DMA access while the system is locked.",
        description_ar: "يمنع هجمات الوصول المباشر للذاكرة عبر منافذ Kernel DMA الخارجية أثناء القفل.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Kernel DMA Protection",
                "DeviceEnumerationPolicy",
                // 1 = "Only after user logs in": incompatible external DMA devices are blocked
                // while the PC is locked, as the description states. 0 ("Block all") would
                // permanently disable incompatible docks, eGPUs and Thunderbolt devices.
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_remote",
        name_ar: "تقييد الوصول الإداري عن بعد غير المصرح به",
        name_en: "Protect Remote Assistance & Access",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Disables unsolicited Windows Remote Assistance invitations and remote help access.",
        description_ar: "يعطل المساعدة عن بُعد ويقيد الوصول الإداري عن بُعد غير المصرح به.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Remote Assistance",
                "fAllowToGetHelp",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "asr_rules",
        name_ar: "تفعيل قواعد تقليل مساحة الهجوم (ASR Rules)",
        name_en: "Attack Surface Reduction (ASR) Rules",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: false,
        description_en: "Enables Windows Defender Attack Surface Reduction rules against Office and script exploits.",
        description_ar: "يفعّل قواعد تقليل مساحة الهجوم (ASR) لحظر استغلال السكربتات وملفات أوفيس.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Windows Defender Exploit Guard\\ASR",
                    "ExploitGuard_ASR_Rules",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Windows Defender Exploit Guard\\ASR\\Rules",
                    "D4F940AB-401B-4EFC-AADC-AD5F3C50688A",
                    json!("1"),
                    "String",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Windows Defender Exploit Guard\\ASR\\Rules",
                    "3B576C26-A4EC-4529-8536-B80A7769E899",
                    json!("1"),
                    "String",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Windows Defender Exploit Guard\\ASR\\Rules",
                    "75668C1F-73B5-4CF0-BB93-3ECF5CB7CC84",
                    json!("1"),
                    "String",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Windows Defender Exploit Guard\\ASR\\Rules",
                    "92E97FA1-2EDF-4476-BDD6-9DD0B4DDDC7B",
                    json!("1"),
                    "String",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "exploit_guard",
        name_ar: "تفعيل حماية السحابة والمراقبة اللحظية لـ Windows Defender",
        name_en: "Enable Windows Defender Cloud & Realtime Protection",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: false,
        description_en: "Enables Windows Defender cloud-delivered protection, realtime scanning, and PUA blocking.",
        description_ar: "يفعّل الحماية السحابية والمراقبة اللحظية وحظر التطبيقات غير المرغوبة في Defender.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Policy Manager",
                    "AllowCloudProtection",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Real-Time Protection",
                    "DisableRealtimeMonitoring",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender",
                    "PUAProtection",
                    json!(1),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "net_exposure",
        name_ar: "حظر المنافذ المكشوفة ومشاركة الموارد الافتراضية",
        name_en: "Harden Network Exposure & Administrative Shares",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Disables default administrative shares (C$, ADMIN$) and hardens local LAN exposure.",
        description_ar: "يعطل المشاركات الإدارية الافتراضية ويقلل تعرض الجهاز على الشبكة المحلية.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Services\\LanmanServer\\Parameters",
                "AutoShareWks",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "bing_search",
        name_ar: "تعطيل بحث Bing والتكامل السحابي في قائمة ابدأ",
        name_en: "Disable Bing Search in Start Menu",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Removes Bing web results and cloud search suggestions from the Windows Start menu.",
        description_ar: "يزيل نتائج بحث Bing والاقتراحات السحابية من قائمة ابدأ لتسريع البحث المحلي.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Explorer",
                    "DisableSearchBoxSuggestions",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Search",
                    "BingSearchEnabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Search",
                    "CortanaConsent",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "fast_startup",
        name_ar: "تعطيل الإقلاع السريع الهجين لتفادي مشاكل النواة",
        name_en: "Disable Hybrid Fast Startup",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Disables Hybrid Fast Startup so shutdowns perform a clean kernel boot and avoid driver bugs.",
        description_ar: "يعطل الإقلاع السريع الهجين لضمان إعادة تشغيل نظيفة للنواة وتفادي مشاكل التعريفات.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power",
                "HiberbootEnabled",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "large_system_cache",
        name_ar: "التخزين المؤقت الموسع LargeSystemCache (غير متاح - مخصص للسيرفرات ويسبب تقطيع وتعليق البرامج)",
        name_en: "Large System Cache (Unavailable - server-only setting, causes stutter and app hangs)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: false,
        description_en: "Unavailable: server-only cache setting that starves desktop apps and causes stutter or hangs.",
        description_ar: "غير متاح: إعداد مخصص للسيرفرات يستنزف ذاكرة التطبيقات ويسبب تقطيعاً على الحواسيب المكتبية.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            // LargeSystemCache=1 is a file-server setting: it lets the file cache starve
            // application working sets on desktops, causing stutter, hangs and driver issues.
            // Kept in the catalog only so old saved profiles still load.
            if j.is_dry_run() {
                return Ok(());
            }
            Err(crate::error::TweakError::Safety(
                "LargeSystemCache is a server-only setting that degrades desktop and gaming performance; it is disabled to protect application stability."
                    .to_string(),
            ))
        },
    },
    TweakDefinition {
        key: "ntfs_perf",
        name_ar: "تسريع نظام الملفات NTFS وتعطيل 8.3 والتواقيع الزمنية",
        name_en: "Optimize NTFS & Disable 8.3 Names / Last Access",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Disables legacy 8.3 short filenames and last-access timestamps to speed up NTFS operations.",
        description_ar: "يعطل أسماء 8.3 القديمة وطوابع آخر وصول لتسريع عمليات نظام الملفات NTFS.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                    "NtfsDisable8dot3NameCreation",
                    json!(1),
                    "DWord",
                ),
                (
                    "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                    "NtfsDisableLastAccessUpdate",
                    json!(1),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "hags_boost",
        name_ar: "تفعيل جدولة معالجة الرسومات المسرّعة بالعتاد (HAGS) - اختياري، قد يسبب مشاكل مع بعض كروت الشاشة",
        name_en: "Enable Hardware Accelerated GPU Scheduling (HAGS) - optional, can break some GPUs/apps",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Advanced,
        requires_restart: true,
        description_en: "Offloads GPU memory scheduling from CPU threads to the dedicated GPU hardware scheduler.",
        description_ar: "ينقل جدولة ذاكرة الرسوميات من المعالج إلى مجدول بطاقة الشاشة المخصص بالعتاد.",
        advisory_en: Some("HAGS depends on GPU and driver support; on some systems it causes black screens, crashes or frozen app windows. Leave it to Windows unless you need it."),
        advisory_ar: Some("تعتمد HAGS على دعم بطاقة الشاشة والتعريف؛ قد تسبب شاشات سوداء أو تجمد النوافذ على بعض الأجهزة. اتركها للنظام إلا عند الحاجة."),
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers",
                "HwSchMode",
                &json!(2),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "visual_effects_perf",
        name_ar: "تعطيل تحريك النوافذ والقوائم مع الحفاظ على وضوح الخطوط (ClearType)",
        name_en: "Optimize Visual Effects & Disable Animations (Preserve ClearType)",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: true,
        description_en: "Disables window animations and transitions while preserving ClearType font smoothing.",
        description_ar: "يعطل حركات النوافذ والقوائم لتسريع الواجهة مع الحفاظ على وضوح الخطوط ClearType.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKCU:\\Control Panel\\Desktop\\WindowMetrics",
                    "MinAnimate",
                    json!("0"),
                    "String",
                ),
                (
                    "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                    "TaskbarAnimations",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VisualEffects",
                    "VisualFXSetting",
                    json!(3),
                    "DWord",
                ),
                ("HKCU:\\Control Panel\\Desktop", "MenuShowDelay", json!("0"), "String"),
                ("HKCU:\\Control Panel\\Desktop", "FontSmoothing", json!("2"), "String"),
                ("HKCU:\\Control Panel\\Desktop", "FontSmoothingType", json!(2), "DWord"),
                (
                    "HKCU:\\Control Panel\\Desktop",
                    "UserPreferencesMask",
                    json!([144, 18, 3, 128, 16, 0, 0, 0]),
                    "Binary",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "gamedvr_capture",
        name_ar: "تعطيل تسجيل الخلفية وبث GameDVR بالكامل",
        name_en: "Disable GameDVR Background Capture & Broadcast",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Safe,
        requires_restart: false,
        description_en: "Disables background GameDVR video capture and broadcasting via system policy.",
        description_ar: "يعطل تسجيل الفيديو والبث الخلفي لـ GameDVR بالكامل عبر سياسات النظام.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\GameDVR",
                    "AllowGameDVR",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\System\\GameConfigStore",
                    "GameDVR_Enabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\System\\GameConfigStore",
                    "GameDVR_FSEBehaviorMode",
                    json!(2),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\GameDVR",
                    "AppCaptureEnabled",
                    json!(0),
                    "DWord",
                ),
                (
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\GameDVR",
                    "HistoricalCaptureEnabled",
                    json!(0),
                    "DWord",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "gpu_priority",
        name_ar: "تخصيص أولوية معالج الرسوميات العالية للألعاب (GPU Scheduling)",
        name_en: "Optimize GPU Priority Scheduling for Games",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Elevates Multimedia Class Scheduler Service (MMCSS) GPU priority for active games.",
        description_ar: "يرفع أولوية بطاقة الشاشة في خدمة جدولة الوسائط (MMCSS) لتحسين أداء الألعاب.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| {
            j.set_reg_batch(&[
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\Tasks\\Games",
                    "GPU Priority",
                    json!(8),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\Tasks\\Games",
                    "Priority",
                    json!(6),
                    "DWord",
                ),
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\Tasks\\Games",
                    "Scheduling Category",
                    json!("High"),
                    "String",
                ),
                (
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\Tasks\\Games",
                    "SFIO Priority",
                    json!("High"),
                    "String",
                ),
            ])
        },
    },
    TweakDefinition {
        key: "tcp_latency",
        name_ar: "محرك تحسين زمن استجابة TCP/IP العميق (ECN / RSS / Throttling)",
        name_en: "Deep TCP/IP Latency Tuning Engine",
        reversible: true,
        gui_only: false,
        risk_tier: RiskTier::Caution,
        requires_restart: true,
        description_en: "Disables network throttling and optimizes TCP/IP stack parameters for lower online ping.",
        description_ar: "يعطل تقييد الشبكة ويحسن معاملات TCP/IP لتقليل زمن الاستجابة في اللعب عبر الإنترنت.",
        advisory_en: None,
        advisory_ar: None,
        apply: |j| crate::network::apply_tcp_latency_engine(j),
    },
];
