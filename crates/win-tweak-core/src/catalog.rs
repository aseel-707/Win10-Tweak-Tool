use crate::cleaner::clear_safe_directory;
use crate::error::Result;
use crate::journal::Journal;
use crate::power::{CPMAXCORES, CPMINCORES, HETEROPOLICY, SCHEDPOLICY, SUB_PROCESSOR};
use crate::services::ServiceManager;
use serde_json::json;
use std::collections::HashMap;
use std::sync::OnceLock;

fn apply_service_startup_batch(j: &Journal, services: &[&str], startup_type: u32) -> Result<()> {
    for &s in services {
        let reg_path = format!("HKLM:\\SYSTEM\\CurrentControlSet\\Services\\{}", s);
        if !j.is_dry_run() && !crate::registry::reg_get_raw_with_key_status(&reg_path, "Start")?.0 {
            continue;
        }
        if let Err(e) = j.set_service_startup(s, startup_type) {
            let msg = e.to_string();
            if msg.contains("1060") || msg.contains("0x80070424") || msg.contains("does not exist")
            {
                continue;
            }
            return Err(e);
        }
        if !j.is_dry_run() {
            if let Err(e) = ServiceManager::stop_service(s) {
                let msg = e.to_string();
                if !msg.contains("1060")
                    && !msg.contains("0x80070424")
                    && !msg.contains("1062")
                    && !msg.contains("0x80070426")
                    && !msg.contains("does not exist")
                    && !msg.contains("not active")
                    && !msg.contains("not been started")
                {
                    return Err(e);
                }
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct TweakDefinition {
    pub key: &'static str,
    pub name_ar: &'static str,
    pub name_en: &'static str,
    pub reversible: bool,
    pub gui_only: bool,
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
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection",
                "AllowTelemetry",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\System",
                "EnableActivityFeed",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo",
                "Enabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager",
                "SilentInstalledAppsEnabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager",
                "SystemPaneSuggestionsEnabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Control Panel\\Desktop",
                "MenuShowDelay",
                &json!("100"),
                "String",
            )?;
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
        key: "telemetry",
        name_ar: "تعطيل التتبع والتشخيص بالكامل",
        name_en: "Disable Telemetry",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection",
                "AllowTelemetry",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo",
                "Enabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\System",
                "EnableActivityFeed",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Windows Search",
                "AllowCortana",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "privacysensors",
        name_ar: "تعطيل أذونات الموقع والمستشعرات",
        name_en: "Disable Privacy Sensors",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\LocationAndSensors",
                "DisableLocation",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location",
                    "Value",
                    &json!("Deny"),
                    "String",
                )?;
            j.set_reg(
                    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\webcam",
                    "Value",
                    &json!("Deny"),
                    "String",
                )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "coreisolation",
        name_ar: "تعطيل عزل النواة (Core Isolation / VBS)",
        name_en: "Disable Core Isolation",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKCU:\\Software\\Policies\\Microsoft\\Windows\\WindowsCopilot",
                "TurnOffWindowsCopilot",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsCopilot",
                "TurnOffWindowsCopilot",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                "ShowCopilotButton",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "performance",
        name_ar: "تحسين استجابة النظام وتفريغ العمليات المعلقة",
        name_en: "Optimize System Responsiveness",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKCU:\\Control Panel\\Desktop",
                "MenuShowDelay",
                &json!("0"),
                "String",
            )?;
            // NOTE: AutoEndTasks / WaitToKillAppTimeout / HungAppTimeout / WaitToKillServiceTimeout
            // were removed on purpose. A 1s HungAppTimeout makes Windows flag any app that is busy
            // for a second (Steam, game launchers, installers) as "Not Responding", and the short
            // kill timeouts force-close apps and services before they can save state.
            j.set_reg(
                "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
                "SystemResponsiveness",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile",
                "NetworkThrottlingIndex",
                &json!(-1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "gamemode",
        name_ar: "تفعيل وضع الألعاب (Game Mode)",
        name_en: "Enable Game Mode",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\GameBar",
                "AutoGameModeEnabled",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\GameBar",
                "AllowAutoGameMode",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "cs2",
        name_ar: "تحسين أولوية وأداء Counter-Strike 2",
        name_en: "Optimize Counter-Strike 2",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\cs2.exe\\PerfOptions",
                    "CpuPriorityClass",
                    &json!(3),
                    "DWord",
                )?;
            j.set_reg(
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\cs2.exe\\PerfOptions",
                    "IoPriority",
                    &json!(3),
                    "DWord",
                )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "autoBooster",
        name_ar: "مراقب تسريع الألعاب التلقائي (خدمة Daemon الخلفية)",
        name_en: "Auto Game Booster Watcher (Background Daemon)",
        reversible: true,
        gui_only: true,
        apply: |_| Ok(()),
    },
    TweakDefinition {
        key: "msimode",
        name_ar: "تفعيل وضع MSI لبطاقة الشاشة (غير متاح حالياً للحفاظ على استقرار الأجهزة)",
        name_en: "Optimize GPU MSI Mode (Unavailable - Requires Device Verification)",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKCU:\\Control Panel\\Accessibility\\StickyKeys",
                "Flags",
                &json!("506"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Control Panel\\Accessibility\\Keyboard Response",
                "Flags",
                &json!("122"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Control Panel\\Accessibility\\ToggleKeys",
                "Flags",
                &json!("58"),
                "String",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "inputlatency",
        name_ar: "تقليل زمن استجابة لوحة المفاتيح والماوس",
        name_en: "Reduce Input Latency",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKCU:\\Control Panel\\Keyboard",
                "KeyboardDelay",
                &json!("0"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Control Panel\\Keyboard",
                "KeyboardSpeed",
                &json!("31"),
                "String",
            )?;
            // NOTE: KeyboardDataQueueSize / MouseDataQueueSize are intentionally left at the
            // Windows default (100). Shrinking them to 32 does not lower latency and can drop
            // input events under load (fast typing, high-polling-rate mice).
            Ok(())
        },
    },
    TweakDefinition {
        key: "xboxoverlays",
        name_ar: "تعطيل خدمات وتسجيل شاشات Xbox Game Bar",
        name_en: "Disable Xbox Overlays & DVR",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKCU:\\System\\GameConfigStore",
                "GameDVR_Enabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\GameDVR",
                "AppCaptureEnabled",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "services",
        name_ar: "إيقاف الخدمات غير الضرورية بالخلفية",
        name_en: "Optimize Background Services",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\BackgroundAccessApplications",
                "GlobalUserDisabled",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Search",
                "BackgroundAppGlobalToggle",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "gfx_pipeline",
        name_ar: "تحسين خط معالجة الرسوميات وحل تقطيع MPO (DWM & MPO Fix)",
        name_en: "Graphics Pipeline & MPO Fix (DWM Composition & Overlay)",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Microsoft\\Windows\\Dwm",
                "OverlayTestMode",
                &json!(5),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\DWM",
                "Composition",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\DWM",
                "ColorizationOpaqueBlend",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "cpu_unpark",
        name_ar: "إلغاء خمول وتجميد أنوية المعالج (Core Unparking)",
        name_en: "CPU Core Unparking",
        reversible: true,
        gui_only: false,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            j.set_power_setting(SUB_PROCESSOR, CPMINCORES, 100)?;
            j.set_power_setting(SUB_PROCESSOR, CPMAXCORES, 100)?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "cpu_pcores",
        name_ar: "توجيه الألعاب لأداء الأنوية القوية (Intel P-Cores)",
        name_en: "Intel Hybrid P-Core Scheduling",
        reversible: true,
        gui_only: false,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            j.set_power_setting(SUB_PROCESSOR, SCHEDPOLICY, 2)?;
            j.set_power_setting(SUB_PROCESSOR, HETEROPOLICY, 0)?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "cpu_quantum",
        name_ar: "تخصيص الحصص الزمنية للمعالج للألعاب",
        name_en: "CPU Scheduling Quantum",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                "NtfsDisableLastAccessUpdate",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                "NtfsDisable8dot3NameCreation",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "memory_mgmt",
        name_ar: "تحسين إدارة الذاكرة وتثبيت نواة النظام بالـ RAM",
        name_en: "Optimize Memory Management",
        reversible: true,
        gui_only: false,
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
        reversible: false,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                "NtfsMemoryUsage",
                &json!(2),
                "DWord",
            )?;
            if !j.is_dry_run() {
                let fsutil = crate::get_system32_exe("fsutil.exe")?;
                let status = std::process::Command::new(fsutil)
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
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge",
                "StartupBoostEnabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Edge",
                "BackgroundModeEnabled",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "ai_recall",
        name_ar: "تعطيل ميزات تتبع الذكاء الاصطناعي Windows Recall",
        name_en: "Disable Windows Recall & AI Snapshots",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsAI",
                "DisableAIDataAnalysis",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Policies\\Microsoft\\Windows\\WindowsAI",
                "DisableAIDataAnalysis",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "ceip_telemetry",
        name_ar: "تعطيل برنامج تحسين تجربة العملاء (CEIP)",
        name_en: "Disable Customer Experience Improvement (CEIP)",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            for dir in crate::cleaner::temporary_cache_dirs()? {
                clear_safe_directory(&dir)?;
            }
            clear_safe_directory(
                &crate::cleaner::windows_directory()?.join(r"SoftwareDistribution\Download"),
            )?;
            let local = crate::cleaner::local_app_data()?;
            clear_safe_directory(&local.join("CrashDumps"))?;
            crate::cleaner::clear_explorer_caches(&local)?;
            crate::cleaner::empty_recycle_bin()
        },
    },
    TweakDefinition {
        key: "extcleanup",
        name_ar: "تنظيف موسع لكاش المتصفحات والتقارير",
        name_en: "Clear Extended Caches",
        reversible: false,
        gui_only: false,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            let local = crate::cleaner::local_app_data()?;
            for cache in [
                r"Google\Chrome\User Data\Default\Cache",
                r"Microsoft\Edge\User Data\Default\Cache",
                r"Microsoft\Windows\WER",
            ] {
                clear_safe_directory(&local.join(cache))?;
            }
            clear_safe_directory(&crate::cleaner::program_data()?.join(r"Microsoft\Windows\WER"))?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "rebuildicons",
        name_ar: "إعادة بناء كاش أيقونات سطح المكتب والتطبيقات",
        name_en: "Rebuild Icon Cache",
        reversible: false,
        gui_only: false,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            crate::cleaner::clear_explorer_caches(&crate::cleaner::local_app_data()?)?;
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
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            let local = crate::cleaner::local_app_data()?;
            for cache in [r"NVIDIA\DXCache", "D3DSCache", r"AMD\DxCache"] {
                clear_safe_directory(&local.join(cache))?;
            }
            Ok(())
        },
    },
    TweakDefinition {
        key: "winsxs",
        name_ar: "تنظيف مجلد تحديثات ومكونات ويندوز القديمة",
        name_en: "Clean WinSxS Component Store",
        reversible: false,
        gui_only: false,
        apply: |j| {
            if j.is_dry_run() {
                return Ok(());
            }
            let dism = crate::get_system32_exe("dism.exe")?;
            let status = std::process::Command::new(dism)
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
        apply: |_| Ok(()),
    },
    TweakDefinition {
        key: "network",
        name_ar: "تحسين استجابة مكدس الشبكة وخفض الـ Ping",
        name_en: "Optimize Network Stack",
        reversible: true,
        gui_only: false,
        apply: |j| crate::network::apply_network_latency_tuning(j),
    },
    TweakDefinition {
        key: "gaming_nic",
        name_ar: "تعطيل توفير الطاقة وتأخير بطاقة الشبكة للألعاب",
        name_en: "Optimize Gaming NIC Adapter",
        reversible: true,
        gui_only: false,
        apply: |j| crate::network::apply_gaming_nic_tuning(j),
    },
    TweakDefinition {
        key: "doh_encrypted",
        name_ar: "تفعيل سياسة تشفير DNS التلقائي عبر HTTPS (DoH Auto-Upgrade Policy)",
        name_en: "Enable DNS-over-HTTPS (DoH) Auto-Upgrade Policy",
        reversible: true,
        gui_only: false,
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
        apply: |j| crate::network::apply_dns_provider("dns_cf", j),
    },
    TweakDefinition {
        key: "dns_cf_malware",
        name_ar: "استخدام Cloudflare DNS لحظر البرمجيات الخبيثة",
        name_en: "Set Cloudflare Security DNS",
        reversible: true,
        gui_only: false,
        apply: |j| crate::network::apply_dns_provider("dns_cf_malware", j),
    },
    TweakDefinition {
        key: "dns_cf_family",
        name_ar: "استخدام Cloudflare Family DNS للحماية العائلية",
        name_en: "Set Cloudflare Family DNS",
        reversible: true,
        gui_only: false,
        apply: |j| crate::network::apply_dns_provider("dns_cf_family", j),
    },
    TweakDefinition {
        key: "dns_gg",
        name_ar: "استخدام Google Public DNS",
        name_en: "Set Google DNS (8.8.8.8)",
        reversible: true,
        gui_only: false,
        apply: |j| crate::network::apply_dns_provider("dns_gg", j),
    },
    TweakDefinition {
        key: "dns_quad9",
        name_ar: "استخدام Quad9 DNS للحماية الأمنية العالية",
        name_en: "Set Quad9 DNS",
        reversible: true,
        gui_only: false,
        apply: |j| crate::network::apply_dns_provider("dns_quad9", j),
    },
    TweakDefinition {
        key: "dns_adguard",
        name_ar: "استخدام AdGuard DNS لحظر الإعلانات",
        name_en: "Set AdGuard AdBlock DNS",
        reversible: true,
        gui_only: false,
        apply: |j| crate::network::apply_dns_provider("dns_adguard", j),
    },
    TweakDefinition {
        key: "win11ui",
        name_ar: "استعادة قائمة الزر الأيمن الكلاسيكية في Win 11",
        name_en: "Windows 11 Classic UI & Taskbar",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                "TaskbarAl",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                    "HKCU:\\Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\\InprocServer32",
                    "",
                    &json!(""),
                    "String",
                )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "contextmenu",
        name_ar: "إضافة فتح PowerShell كمسؤول وأخذ الملكية",
        name_en: "Add Useful Right-Click Context Menu Tools",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKCU:\\Software\\Classes\\Directory\\shell\\OpenPSAdmin",
                "",
                &json!("فتح PowerShell كمسؤول"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Classes\\Directory\\shell\\OpenPSAdmin",
                "Icon",
                &json!("%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"),
                "ExpandString",
            )?;
            j.set_reg(
                    "HKCU:\\Software\\Classes\\Directory\\shell\\OpenPSAdmin\\command",
                    "",
                    &json!("\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -Command \"Start-Process -FilePath \\\"$env:SystemRoot\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\\\" -WorkingDirectory (Get-Location).Path -ArgumentList '-NoExit' -Verb RunAs\""),
                    "ExpandString",
                )?;
            j.set_reg(
                "HKCU:\\Software\\Classes\\Directory\\Background\\shell\\OpenPSAdmin",
                "",
                &json!("فتح PowerShell كمسؤول"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Classes\\Directory\\Background\\shell\\OpenPSAdmin",
                "Icon",
                &json!("%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"),
                "ExpandString",
            )?;
            j.set_reg(
                    "HKCU:\\Software\\Classes\\Directory\\Background\\shell\\OpenPSAdmin\\command",
                    "",
                    &json!("\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -Command \"Start-Process -FilePath \\\"$env:SystemRoot\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\\\" -WorkingDirectory (Get-Location).Path -ArgumentList '-NoExit' -Verb RunAs\""),
                    "ExpandString",
                )?;
            j.set_reg(
                "HKCU:\\Software\\Classes\\*\\shell\\TakeOwnership",
                "",
                &json!("أخذ الملكية (Take Ownership)"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Classes\\*\\shell\\TakeOwnership",
                "Icon",
                &json!("%SystemRoot%\\System32\\imageres.dll,-78"),
                "ExpandString",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Classes\\*\\shell\\TakeOwnership\\command",
                "",
                &json!("\"%SystemRoot%\\System32\\icacls.exe\" \"%1\" /grant *S-1-5-32-544:F"),
                "ExpandString",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "debloat",
        name_ar: "إزالة تطبيقات ويندوز المثبتة غير الضرورية",
        name_en: "Remove Debloat Apps",
        reversible: false,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\OneDrive",
                "DisableFileSyncNGSC",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                "OneDrive",
                &json!(""),
                "String",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_ransomware",
        name_ar: "حماية المجلدات ضد فيروسات الفدية (Controlled Folder) - قد تمنع الألعاب والبرامج من الحفظ",
        name_en: "Anti-Ransomware Folder Protection (may block games/apps from saving)",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Microsoft\\Windows Script Host\\Settings",
                "Enabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows Script Host\\Settings",
                "Enabled",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_autorun",
        name_ar: "تعطيل التشغيل التلقائي لفلاشات USB (AutoRun Protection)",
        name_en: "Protect AutoRun & USB Exposure",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer",
                "NoDriveTypeAutoRun",
                &json!(255),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer",
                "NoAutorun",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "harden_smb",
        name_ar: "تعطيل بروتوكول SMBv1 الضعيف للحماية من برمجيات الفدية",
        name_en: "Disable Legacy SMBv1 Protocol",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Kernel DMA Protection",
                "DeviceEnumerationPolicy",
                &json!(0),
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
        apply: |j| {
            j.set_reg(
                    "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Windows Defender Exploit Guard\\ASR",
                    "ExploitGuard_ASR_Rules",
                    &json!(1),
                    "DWord",
                )?;
            let asr_guids = [
                "D4F940AB-401B-4EFC-AADC-AD5F3C50688A",
                "3B576C26-A4EC-4529-8536-B80A7769E899",
                "75668C1F-73B5-4CF0-BB93-3ECF5CB7CC84",
                "92E97FA1-2EDF-4476-BDD6-9DD0B4DDDC7B",
            ];
            for guid in asr_guids {
                j.set_reg(
                        "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Windows Defender Exploit Guard\\ASR\\Rules",
                        guid,
                        &json!("1"),
                        "String",
                    )?;
            }
            Ok(())
        },
    },
    TweakDefinition {
        key: "exploit_guard",
        name_ar: "تفعيل حماية السحابة والمراقبة اللحظية لـ Windows Defender",
        name_en: "Enable Windows Defender Cloud & Realtime Protection",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Policy Manager",
                "AllowCloudProtection",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Real-Time Protection",
                "DisableRealtimeMonitoring",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "net_exposure",
        name_ar: "حظر المنافذ المكشوفة ومشاركة الموارد الافتراضية",
        name_en: "Harden Network Exposure & Administrative Shares",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKCU:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Explorer",
                "DisableSearchBoxSuggestions",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Search",
                "BingSearchEnabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Search",
                "CortanaConsent",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "fast_startup",
        name_ar: "تعطيل الإقلاع السريع الهجين لتفادي مشاكل النواة",
        name_en: "Disable Hybrid Fast Startup",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                "NtfsDisable8dot3NameCreation",
                &json!(1),
                "DWord",
            )?;
            j.set_reg(
                "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
                "NtfsDisableLastAccessUpdate",
                &json!(1),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "hags_boost",
        name_ar: "تفعيل جدولة معالجة الرسومات المسرّعة بالعتاد (HAGS) - اختياري، قد يسبب مشاكل مع بعض كروت الشاشة",
        name_en: "Enable Hardware Accelerated GPU Scheduling (HAGS) - optional, can break some GPUs/apps",
        reversible: true,
        gui_only: false,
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
        apply: |j| {
            j.set_reg(
                "HKCU:\\Control Panel\\Desktop\\WindowMetrics",
                "MinAnimate",
                &json!("0"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced",
                "TaskbarAnimations",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VisualEffects",
                "VisualFXSetting",
                &json!(3),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Control Panel\\Desktop",
                "MenuShowDelay",
                &json!("0"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Control Panel\\Desktop",
                "FontSmoothing",
                &json!("2"),
                "String",
            )?;
            j.set_reg(
                "HKCU:\\Control Panel\\Desktop",
                "FontSmoothingType",
                &json!(2),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\Control Panel\\Desktop",
                "UserPreferencesMask",
                &json!([144, 18, 3, 128, 16, 0, 0, 0]),
                "Binary",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "gamedvr_capture",
        name_ar: "تعطيل تسجيل الخلفية وبث GameDVR بالكامل",
        name_en: "Disable GameDVR Background Capture & Broadcast",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\GameDVR",
                "AllowGameDVR",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\System\\GameConfigStore",
                "GameDVR_Enabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\System\\GameConfigStore",
                "GameDVR_FSEBehaviorMode",
                &json!(2),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\GameDVR",
                "AppCaptureEnabled",
                &json!(0),
                "DWord",
            )?;
            j.set_reg(
                "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\GameDVR",
                "HistoricalCaptureEnabled",
                &json!(0),
                "DWord",
            )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "gpu_priority",
        name_ar: "تخصيص أولوية معالج الرسوميات العالية للألعاب (GPU Scheduling)",
        name_en: "Optimize GPU Priority Scheduling for Games",
        reversible: true,
        gui_only: false,
        apply: |j| {
            j.set_reg(
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\Tasks\\Games",
                    "GPU Priority",
                    &json!(8),
                    "DWord",
                )?;
            j.set_reg(
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\Tasks\\Games",
                    "Priority",
                    &json!(6),
                    "DWord",
                )?;
            j.set_reg(
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\Tasks\\Games",
                    "Scheduling Category",
                    &json!("High"),
                    "String",
                )?;
            j.set_reg(
                    "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\Tasks\\Games",
                    "SFIO Priority",
                    &json!("High"),
                    "String",
                )?;
            Ok(())
        },
    },
    TweakDefinition {
        key: "tcp_latency",
        name_ar: "محرك تحسين زمن استجابة TCP/IP العميق (ECN / RSS / Throttling)",
        name_en: "Deep TCP/IP Latency Tuning Engine",
        reversible: true,
        gui_only: false,
        apply: |j| crate::network::apply_tcp_latency_engine(j),
    },
];
