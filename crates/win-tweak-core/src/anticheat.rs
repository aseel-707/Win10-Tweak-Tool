use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};

const SYSTEM_CODEINTEGRITY_INFORMATION: u32 = 103;
const SYSTEM_DMA_GUARD_POLICY_INFORMATION: u32 = 202;

const CODEINTEGRITY_OPTION_ENABLED: u32 = 0x0000_0001;
const CODEINTEGRITY_OPTION_TESTSIGN: u32 = 0x0000_0002;
const CODEINTEGRITY_OPTION_DEBUGMODE_ENABLED: u32 = 0x0000_0080;
const CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED: u32 = 0x0000_0400;

#[repr(C)]
struct SystemCodeIntegrityInformation {
    length: u32,
    code_integrity_options: u32,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryTimerResolution(
        maximum_resolution: *mut u32,
        minimum_resolution: *mut u32,
        current_resolution: *mut u32,
    ) -> i32;
    fn NtSetTimerResolution(
        desired_resolution: u32,
        set_resolution: u8,
        current_resolution: *mut u32,
    ) -> i32;
    fn NtQuerySystemInformation(
        system_information_class: u32,
        system_information: *mut core::ffi::c_void,
        system_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ComplianceStatus {
    Compliant,
    Warning,
    NonCompliant,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AntiCheatCheckItem {
    pub id: String,
    pub name: String,
    pub status: ComplianceStatus,
    pub current_value: String,
    #[serde(default)]
    pub current_value_ar: String,
    pub requirement: String,
    #[serde(default)]
    pub requirement_ar: String,
    pub details_ar: String,
    pub details_en: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AntiCheatComplianceReport {
    pub is_safe_to_play: bool,
    pub is_fully_compliant: bool,
    pub compliance_score: u32,
    pub supported_anticheats: Vec<String>,
    pub checks: Vec<AntiCheatCheckItem>,
    pub summary_ar: String,
    pub summary_en: String,
    #[serde(default)]
    pub disclaimer_en: String,
    #[serde(default)]
    pub disclaimer_ar: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimerResolutionInfo {
    pub min_resolution_ms: f64,
    pub max_resolution_ms: f64,
    pub current_resolution_ms: f64,
    pub is_high_resolution: bool,
}

static NEXT_TIMER_LOCK_ID: AtomicU64 = AtomicU64::new(1);
static ACTIVE_TIMER_LOCKS: OnceLock<Mutex<Vec<(u64, u32)>>> = OnceLock::new();

fn active_timer_locks() -> &'static Mutex<Vec<(u64, u32)>> {
    ACTIVE_TIMER_LOCKS.get_or_init(|| Mutex::new(Vec::new()))
}

/// RAII lock guard to enforce steady timer resolution (e.g. 0.5ms - 1.0ms)
pub struct TimerResolutionLock {
    lock_id: u64,
    desired_100ns: u32,
    nt_active: bool,
    mm_period: Option<u32>,
}

impl TimerResolutionLock {
    pub fn new(period_ms: f64) -> Self {
        let sanitized_ms = if period_ms.is_finite() {
            period_ms.clamp(0.5, 15.625)
        } else {
            0.5
        };
        let desired_100ns = (sanitized_ms * 10_000.0).round() as u32;
        let lock_id = NEXT_TIMER_LOCK_ID.fetch_add(1, Ordering::Relaxed);

        let nt_active = {
            let mut locks = active_timer_locks()
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            locks.push((lock_id, desired_100ns));
            let finest_100ns = locks.iter().map(|&(_, d)| d).min().unwrap_or(desired_100ns);

            let mut current = 0u32;
            let mut status = unsafe { NtSetTimerResolution(finest_100ns, 1, &mut current) };
            if status < 0 {
                let info = query_timer_resolution();
                let hw_min_100ns = (info.min_resolution_ms * 10_000.0).round().max(5000.0) as u32;
                if hw_min_100ns > finest_100ns {
                    status = unsafe { NtSetTimerResolution(hw_min_100ns, 1, &mut current) };
                }
            }
            status >= 0
        };

        let mm_period = if sanitized_ms <= 1.05 {
            let res = unsafe { timeBeginPeriod(1) };
            if res == 0 {
                Some(1)
            } else {
                None
            }
        } else if sanitized_ms < 15.0 {
            let ms = (sanitized_ms.round() as u32).clamp(1, 14);
            let res = unsafe { timeBeginPeriod(ms) };
            if res == 0 {
                Some(ms)
            } else {
                None
            }
        } else {
            None
        };

        Self {
            lock_id,
            desired_100ns,
            nt_active,
            mm_period,
        }
    }

    pub fn is_active(&self) -> bool {
        self.nt_active || self.mm_period.is_some()
    }

    pub fn desired_ms(&self) -> f64 {
        self.desired_100ns as f64 / 10_000.0
    }
}

impl Drop for TimerResolutionLock {
    fn drop(&mut self) {
        if let Some(ms) = self.mm_period {
            unsafe {
                timeEndPeriod(ms);
            }
        }

        let mut locks = active_timer_locks()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        locks.retain(|&(id, _)| id != self.lock_id);

        if self.nt_active {
            let mut current = 0u32;
            if let Some(finest_remaining) = locks.iter().map(|&(_, d)| d).min() {
                unsafe {
                    let _ = NtSetTimerResolution(finest_remaining, 1, &mut current);
                }
            } else {
                unsafe {
                    let _ = NtSetTimerResolution(0, 0, &mut current);
                }
            }
        }
    }
}

/// Queries current Windows multimedia timer resolution in milliseconds
pub fn query_timer_resolution() -> TimerResolutionInfo {
    let mut arg1_res = 0u32;
    let mut arg2_res = 0u32;
    let mut cur_res = 0u32;

    let res = unsafe { NtQueryTimerResolution(&mut arg1_res, &mut arg2_res, &mut cur_res) };
    if res < 0 || cur_res == 0 {
        // Fallback default timer 15.625 ms
        return TimerResolutionInfo {
            min_resolution_ms: 0.5,
            max_resolution_ms: 15.625,
            current_resolution_ms: 15.625,
            is_high_resolution: false,
        };
    }

    let a_ms = arg1_res as f64 / 10_000.0;
    let b_ms = arg2_res as f64 / 10_000.0;
    let cur_ms = cur_res as f64 / 10_000.0;

    let finest_ms = a_ms.min(b_ms);
    let coarsest_ms = a_ms.max(b_ms);

    TimerResolutionInfo {
        min_resolution_ms: finest_ms,
        max_resolution_ms: coarsest_ms,
        current_resolution_ms: cur_ms,
        is_high_resolution: cur_ms <= 1.05,
    }
}

/// Locks steady multimedia timer resolution (default: 0.5ms)
pub fn lock_timer_resolution(period_ms: f64) -> Result<TimerResolutionLock> {
    Ok(TimerResolutionLock::new(period_ms))
}

/// Queries live Windows Kernel Code Integrity flags via NtQuerySystemInformation(103)
pub fn query_kernel_code_integrity_options() -> Option<u32> {
    let mut info = SystemCodeIntegrityInformation {
        length: std::mem::size_of::<SystemCodeIntegrityInformation>() as u32,
        code_integrity_options: 0,
    };
    let mut ret_len = 0u32;
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_CODEINTEGRITY_INFORMATION,
            (&mut info as *mut SystemCodeIntegrityInformation).cast(),
            info.length,
            &mut ret_len,
        )
    };
    if status >= 0 {
        Some(info.code_integrity_options)
    } else {
        None
    }
}

/// Queries live Windows Kernel DMA Protection (IOMMU DMA Guard) via NtQuerySystemInformation(202)
pub fn query_kernel_dma_guard_enabled() -> Option<bool> {
    let mut enabled: u8 = 0;
    let mut ret_len = 0u32;
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_DMA_GUARD_POLICY_INFORMATION,
            (&mut enabled as *mut u8).cast(),
            std::mem::size_of::<u8>() as u32,
            &mut ret_len,
        )
    };
    if status >= 0 {
        Some(enabled != 0)
    } else {
        None
    }
}

/// Parses Windows `SystemStartOptions` string into `(testsigning_active, dse_disabled)`
pub fn parse_system_start_options(options: &str) -> (bool, bool) {
    let mut testsigning = false;
    let mut dse_disabled = false;

    for raw_tok in options.split_whitespace() {
        let tok = raw_tok.trim_start_matches(['/', '-']).to_ascii_uppercase();
        if matches!(
            tok.as_str(),
            "TESTSIGNING"
                | "TESTSIGNING=ON"
                | "TESTSIGNING=YES"
                | "TESTSIGNING=1"
                | "TESTSIGNING=TRUE"
        ) {
            testsigning = true;
        }
        if matches!(
            tok.as_str(),
            "NOINTEGRITYCHECKS"
                | "NOINTEGRITYCHECKS=ON"
                | "NOINTEGRITYCHECKS=YES"
                | "NOINTEGRITYCHECKS=1"
                | "NOINTEGRITYCHECKS=TRUE"
                | "DISABLE_INTEGRITY_CHECKS"
                | "DISABLE_INTEGRITY_CHECKS=ON"
                | "DISABLE_INTEGRITY_CHECKS=YES"
                | "DISABLE_INTEGRITY_CHECKS=1"
                | "DISABLE_INTEGRITY_CHECKS=TRUE"
        ) {
            dse_disabled = true;
        }
    }

    (testsigning, dse_disabled)
}

/// Evaluates Kernel DMA Protection compliance from live hardware DMA Guard status
/// and the `DeviceEnumerationPolicy` Group Policy registry value.
///
/// Returns `(check_item, score_penalty)`:
/// - `dma_hw == true`: Compliant (0 penalty); hardware DMA Guard takes precedence.
/// - `dma_hw == false` and `Some(0)`: Compliant (0 penalty); block all incompatible external DMA devices.
/// - `dma_hw == false` and `Some(1)`: Compliant (0 penalty); block incompatible external DMA devices while locked.
/// - `dma_hw == false` and `Some(2)` / unexpected / `None`: Warning (10 penalty).
pub fn evaluate_kernel_dma_compliance(
    dma_hw: bool,
    policy_value: Option<u64>,
) -> (AntiCheatCheckItem, u32) {
    let (status, penalty, current_value, current_value_ar, details_ar, details_en) = if dma_hw {
        (
            ComplianceStatus::Compliant,
            0,
            "Protected (Kernel DMA Guard Active)",
            "محمي (حماية Kernel DMA Guard نشطة)",
            "حماية منافذ الذاكرة المباشرة DMA مفعّلة على مستوى النواة والعتاد (IOMMU).",
            "Kernel DMA Guard protection is active in OS/IOMMU, safeguarding against hardware memory leeches.",
        )
    } else {
        match policy_value {
            Some(0) => (
                ComplianceStatus::Compliant,
                0,
                "Policy Enforced (DeviceEnumerationPolicy=0, Block All)",
                "مفروض بالسياسة (DeviceEnumerationPolicy=0، حظر الكل)",
                "سياسة حظر جميع أجهزة DMA الخارجية غير المتوافقة (DeviceEnumerationPolicy=0) مفعّلة في النظام.",
                "Kernel DMA enumeration block-all policy (DeviceEnumerationPolicy=0) is enforced via Group Policy.",
            ),
            Some(1) => (
                ComplianceStatus::Compliant,
                0,
                "Policy Enforced (DeviceEnumerationPolicy=1, Block While Locked)",
                "مفروض بالسياسة (DeviceEnumerationPolicy=1، حظر أثناء القفل)",
                "سياسة حظر أجهزة DMA الخارجية غير المتوافقة أثناء القفل (DeviceEnumerationPolicy=1) مفعّلة في النظام.",
                "Kernel DMA enumeration policy (DeviceEnumerationPolicy=1) blocks incompatible external DMA devices while the system is locked.",
            ),
            _ => (
                ComplianceStatus::Warning,
                10,
                "Not Enforced / Legacy Ports",
                "غير مفروض / منافذ تقليدية",
                "حماية DMA غير مفعّلة. يوصى بتفعيل تجميد منافذ DMA الخارجية للأمان التنافسي.",
                "Kernel DMA protection is not enforced. Recommended for competitive security.",
            ),
        }
    };

    let item = AntiCheatCheckItem {
        id: "kernel_dma".to_string(),
        name: "Kernel DMA Protection".to_string(),
        status,
        current_value: current_value.to_string(),
        current_value_ar: current_value_ar.to_string(),
        requirement: "Recommended to block hardware PCIe DMA cheat leeches.".to_string(),
        requirement_ar: "موصى به لحظر أجهزة الغش المعتمدة على PCIe DMA.".to_string(),
        details_ar: details_ar.to_string(),
        details_en: details_en.to_string(),
    };

    (item, penalty)
}

/// Audits system configuration against leading esports Anti-Cheat engines
pub fn audit_anticheat_compliance() -> AntiCheatComplianceReport {
    audit_anticheat_compliance_with_bcd(&crate::bcd::SharedBcdSnapshot::new())
}

/// Audits system configuration using a shared `bcdedit.exe /enum {current}` snapshot
/// so elevated startup avoids running `bcdedit.exe` twice across worker threads.
pub fn audit_anticheat_compliance_with_bcd(
    bcd_snapshot: &crate::bcd::SharedBcdSnapshot,
) -> AntiCheatComplianceReport {
    let target_anticheats = vec![
        "Riot Vanguard (VALORANT / LoL)".to_string(),
        "Easy Anti-Cheat (Fortnite / Apex Legends)".to_string(),
        "BattlEye (Rainbow Six Siege / Destiny 2)".to_string(),
        "Ricochet (Call of Duty: Warzone / MW3)".to_string(),
    ];

    let mut checks = Vec::new();
    let mut score: u32 = 100;

    // 1. UEFI SecureBoot Audit
    let secure_boot_val = crate::registry::reg_get_raw(
        "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\SecureBoot\\State",
        "UEFISecureBootEnabled",
    );
    let (secure_boot_enabled, sb_known) = match secure_boot_val {
        Ok(Some((_, v))) => (v.as_u64().unwrap_or(0) == 1, true),
        Ok(None) => (false, false),
        Err(_) => (false, false),
    };

    let sys_caps = crate::hardware::get_hardware_profile().system;
    let sb_status = if !sb_known {
        ComplianceStatus::Unknown
    } else if secure_boot_enabled {
        ComplianceStatus::Compliant
    } else if sys_caps.is_windows_11 {
        score = score.saturating_sub(35);
        ComplianceStatus::NonCompliant
    } else {
        score = score.saturating_sub(15);
        ComplianceStatus::Warning
    };

    checks.push(AntiCheatCheckItem {
        id: "secure_boot".to_string(),
        name: "UEFI SecureBoot".to_string(),
        status: sb_status,
        current_value: if !sb_known {
            "Unknown (Unreadable state)".to_string()
        } else if secure_boot_enabled {
            "Enabled (1)".to_string()
        } else {
            "Disabled (0)".to_string()
        },
        current_value_ar: if !sb_known {
            "غير معروف (تعذرت قراءة الحالة)".to_string()
        } else if secure_boot_enabled {
            "مفعّل (1)".to_string()
        } else {
            "معطّل (0)".to_string()
        },
        requirement: "Required on Windows 11 (Riot Vanguard), Strongly Recommended on Windows 10"
            .to_string(),
        requirement_ar: "مطلوب على Windows 11 (Riot Vanguard)، وموصى به بشدة على Windows 10"
            .to_string(),
        details_ar: if !sb_known {
            "تعذر التحقق من حالة الإقلاع الآمن SecureBoot بدقة من السجل.".to_string()
        } else if secure_boot_enabled {
            "الإقلاع الآمن SecureBoot مفعّل ومتوافق مع متطلبات الألعاب.".to_string()
        } else {
            "الإقلاع الآمن معطّل. ألعاب مثل VALORANT ترفض التشغيل على Windows 11 بدون SecureBoot."
                .to_string()
        },
        details_en: if !sb_known {
            "SecureBoot state could not be conclusively determined from system registry."
                .to_string()
        } else if secure_boot_enabled {
            "SecureBoot is enabled and meets common game prerequisites.".to_string()
        } else {
            "SecureBoot is disabled. Riot Vanguard on Windows 11 strictly requires SecureBoot."
                .to_string()
        },
    });

    // 2. Testsigning & Driver Signature Enforcement (DSE) Audit
    // Primary: Live kernel Code Integrity state (locale-independent, works non-elevated)
    let ci_options = query_kernel_code_integrity_options();
    let mut testsigning_active = ci_options
        .map(|opts| (opts & CODEINTEGRITY_OPTION_TESTSIGN) != 0)
        .unwrap_or(false);
    let mut dse_disabled = ci_options
        .map(|opts| (opts & CODEINTEGRITY_OPTION_ENABLED) == 0)
        .unwrap_or(false);
    let kernel_debug_active = ci_options
        .map(|opts| (opts & CODEINTEGRITY_OPTION_DEBUGMODE_ENABLED) != 0)
        .unwrap_or(false);

    // Secondary: Boot SystemStartOptions registry tokens
    if let Ok(Some((_, val))) = crate::registry::reg_get_raw(
        "HKLM:\\SYSTEM\\CurrentControlSet\\Control",
        "SystemStartOptions",
    ) {
        if let Some(s) = val.as_str() {
            let (ts, dse) = parse_system_start_options(s);
            if ts {
                testsigning_active = true;
            }
            if dse {
                dse_disabled = true;
            }
        }
    }

    // Tertiary: BCD current entry (catches pending-reboot changes when elevated)
    if (!testsigning_active || !dse_disabled) && crate::is_elevated() {
        if let crate::bcd::BcdSnapshotOutcome::Ok(snapshot) = bcd_snapshot.get_or_query() {
            let text = snapshot.raw_stdout();
            for line in text.lines() {
                let trimmed = line.trim();
                let Some(ws_idx) = trimmed.find(char::is_whitespace) else {
                    continue;
                };
                let key = &trimmed[..ws_idx];
                let is_ts = key.eq_ignore_ascii_case("testsigning");
                let is_dse = !is_ts
                    && (key.eq_ignore_ascii_case("nointegritychecks")
                        || key.eq_ignore_ascii_case("disable_integrity_checks"));
                if !is_ts && !is_dse {
                    continue;
                }
                let val_trimmed = trimmed[ws_idx..].trim();
                let is_affirmative = val_trimmed.eq_ignore_ascii_case("yes")
                    || val_trimmed.eq_ignore_ascii_case("on")
                    || val_trimmed == "1"
                    || val_trimmed.eq_ignore_ascii_case("true")
                    || val_trimmed == "نعم"
                    || val_trimmed.eq_ignore_ascii_case("ja")
                    || val_trimmed.eq_ignore_ascii_case("oui")
                    || val_trimmed.eq_ignore_ascii_case("sí")
                    || val_trimmed.eq_ignore_ascii_case("si")
                    || val_trimmed.eq_ignore_ascii_case("sim")
                    || val_trimmed.eq_ignore_ascii_case("да");

                if is_ts && is_affirmative {
                    testsigning_active = true;
                } else if is_dse && is_affirmative {
                    dse_disabled = true;
                }
                if testsigning_active && dse_disabled {
                    break;
                }
            }
        }
    }

    let ts_status = if !testsigning_active {
        ComplianceStatus::Compliant
    } else {
        score = score.saturating_sub(50);
        ComplianceStatus::NonCompliant
    };

    checks.push(AntiCheatCheckItem {
        id: "testsigning".to_string(),
        name: "Testsigning Mode".to_string(),
        status: ts_status,
        current_value: if testsigning_active {
            "Active (Enabled)".to_string()
        } else {
            "Disabled (0 - Safe)".to_string()
        },
        current_value_ar: if testsigning_active {
            "نشط (مفعّل)".to_string()
        } else {
            "معطّل (0 - آمن)".to_string()
        },
        requirement: "Must be Disabled (0). All anti-cheat engines reject testsigning mode.".to_string(),
        requirement_ar: "يجب أن يكون معطّلاً (0). جميع محركات مكافحة الغش ترفض وضع توقيع الاختبار.".to_string(),
        details_ar: if !testsigning_active {
            "وضع توقيع الاختبار معطّل. بيئة النواة نقية ومحمية من حظر مكافحة الغش.".to_string()
        } else {
            "وضع الاختبار مفعّل (Testsigning). جميع برامج مكافحة الغش (EAC, Vanguard, BattlEye) تمنع تشغيل اللعبة فوراً.".to_string()
        },
        details_en: if !testsigning_active {
            "Testsigning is disabled. System integrity is compliant with all anti-cheat engines.".to_string()
        } else {
            "Testsigning is enabled! Anti-cheat engines (EAC, Vanguard, BattlEye) will strictly refuse to launch.".to_string()
        },
    });

    // 3. Driver Signature Enforcement (DSE / Integrity Checks)
    let dse_status = if !dse_disabled && !kernel_debug_active {
        ComplianceStatus::Compliant
    } else {
        score = score.saturating_sub(50);
        ComplianceStatus::NonCompliant
    };

    checks.push(AntiCheatCheckItem {
        id: "dse_integrity".to_string(),
        name: "Driver Signature Enforcement (DSE)".to_string(),
        status: dse_status,
        current_value: if dse_disabled {
            "Integrity Checks Disabled".to_string()
        } else if kernel_debug_active {
            "Kernel Debugger Active".to_string()
        } else {
            "Enforced (Active)".to_string()
        },
        current_value_ar: if dse_disabled {
            "فحص سلامة التعريفات معطّل".to_string()
        } else if kernel_debug_active {
            "مصحّح أخطاء النواة نشط".to_string()
        } else {
            "مفروض (نشط)".to_string()
        },
        requirement: "Must be Enforced. Unsigned driver bypasses or kernel debugging lead to immediate anti-cheat rejection.".to_string(),
        requirement_ar: "يجب أن يكون مفروضاً. تجاوز توقيع التعريفات أو تصحيح النواة يؤدي إلى رفض فوري من مكافحة الغش.".to_string(),
        details_ar: if dse_disabled {
            "تم تعطيل فحص توقيع التعريفات. هذا الإعداد يعرّض حسابات الألعاب للحظر الدائم.".to_string()
        } else if kernel_debug_active {
            "وضع تصحيح أخطاء النواة (Kernel Debug) مفعّل، وترفض أنظمة مكافحة الغش التشغيل معه.".to_string()
        } else {
            "فرض توقيع برامج التشغيل مفعّل والنظام يمنع تحميل برامج التشغيل غير الموثوقة.".to_string()
        },
        details_en: if dse_disabled {
            "Driver integrity checks are disabled! Games with kernel anti-cheat will trigger immediate bans.".to_string()
        } else if kernel_debug_active {
            "Kernel debugger mode is active! Anti-cheat drivers will block game launch.".to_string()
        } else {
            "Driver signature enforcement is fully active and compliant.".to_string()
        },
    });

    // 4. Kernel DMA Protection (IOMMU DMA Guard + Group Policy)
    let dma_hw = query_kernel_dma_guard_enabled().unwrap_or(false);
    let dma_policy_value = crate::registry::reg_get_raw(
        "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\Kernel DMA Protection",
        "DeviceEnumerationPolicy",
    )
    .ok()
    .flatten()
    .and_then(|(_, v)| v.as_u64());
    let (dma_item, dma_penalty) = evaluate_kernel_dma_compliance(dma_hw, dma_policy_value);
    score = score.saturating_sub(dma_penalty);
    checks.push(dma_item);

    // 5. Core Isolation / HVCI / VBS
    let hvci_kernel = ci_options
        .map(|opts| (opts & CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED) != 0)
        .unwrap_or(false);
    let hvci_reg_val = crate::registry::reg_get_raw(
        "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity",
        "Enabled",
    );
    let hvci_reg_enabled = match hvci_reg_val {
        Ok(Some((_, v))) => v.as_u64().unwrap_or(0) == 1,
        _ => false,
    };

    let hvci_status = if hvci_kernel {
        ComplianceStatus::Compliant
    } else if sys_caps.is_windows_11 && sys_caps.windows_build >= 26100 {
        // Windows 11 24H2+ Vanguard mandates active VBS/HVCI
        score = score.saturating_sub(20);
        ComplianceStatus::Warning
    } else {
        ComplianceStatus::Compliant
    };

    checks.push(AntiCheatCheckItem {
        id: "core_isolation_hvci".to_string(),
        name: "Hypervisor-Protected Code Integrity (HVCI)".to_string(),
        status: hvci_status,
        current_value: if hvci_kernel {
            "Enabled (Active in Kernel)".to_string()
        } else if hvci_reg_enabled {
            "Configured (Reboot Pending)".to_string()
        } else {
            "Disabled (0)".to_string()
        },
        current_value_ar: if hvci_kernel {
            "مفعّل (نشط في النواة)".to_string()
        } else if hvci_reg_enabled {
            "مُعدّ (بانتظار إعادة التشغيل)".to_string()
        } else {
            "معطّل (0)".to_string()
        },
        requirement: "Mandatory on Windows 11 24H2 for Riot Vanguard; optional on Win 10 for latency.".to_string(),
        requirement_ar: "إلزامي على Windows 11 24H2 لـ Riot Vanguard؛ واختياري على Windows 10 لتقليل زمن التأخير.".to_string(),
        details_ar: if hvci_kernel {
            "عزل النواة وسلامة كود Hypervisor مفعّلان ونشطان في النواة.".to_string()
        } else if hvci_reg_enabled {
            "تم إعداد HVCI في السجل ويتطلب إعادة التشغيل لتفعيله في النواة.".to_string()
        } else {
            "عزل النواة معطّل لتقليل زمن التأخير. ملاحظة: Windows 11 24H2 يتطلب HVCI لـ VALORANT.".to_string()
        },
        details_en: if hvci_kernel {
            "HVCI is enabled and active in the kernel.".to_string()
        } else if hvci_reg_enabled {
            "HVCI is enabled in registry but requires a reboot to activate in the kernel.".to_string()
        } else {
            "HVCI is disabled (favors lower latency). Note: Windows 11 24H2 mandates HVCI for VALORANT.".to_string()
        },
    });

    let is_safe_to_play = !checks
        .iter()
        .any(|c| c.status == ComplianceStatus::NonCompliant);
    let is_fully_compliant = checks
        .iter()
        .all(|c| c.status == ComplianceStatus::Compliant);

    let (summary_ar, summary_en) = if is_fully_compliant {
        (
            "النظام متوافق مع متطلبات أمان مكافحة الغش المكتشفة محلياً (Vanguard, EAC, BattlEye, Ricochet).".to_string(),
            "System configuration meets known local anti-cheat prerequisites (Vanguard, EAC, BattlEye, Ricochet).".to_string(),
        )
    } else if is_safe_to_play {
        (
            "النظام يفي بمتطلبات التشغيل الأساسية مع وجود بعض الملاحظات الاختيارية الموصى بمراجعتها.".to_string(),
            "System meets essential prerequisites for protected games, with minor advisory notices.".to_string(),
        )
    } else {
        (
            "تنبيه: تم اكتشاف إعدادات تتعارض عادة مع متطلبات تشغيل برامج مكافحة الغش.".to_string(),
            "Warning: System settings detected that are known to conflict with common anti-cheat requirements.".to_string(),
        )
    };

    let disclaimer_en = "This audit evaluates locally detectable Windows security configurations against known anti-cheat requirements. It is an informational check and does not guarantee that third-party game anti-cheat services will accept a particular configuration.".to_string();
    let disclaimer_ar = "هذا التقييم يفحص إعدادات أمان ويندوز المحلية القابلة للاكتشاف وفق المتطلبات المعروفة، وهو فحص إرشادي ولا يشكل ضمانًا توافقيًا من ناشري الألعاب.".to_string();

    AntiCheatComplianceReport {
        is_safe_to_play,
        is_fully_compliant,
        compliance_score: score,
        supported_anticheats: target_anticheats,
        checks,
        summary_ar,
        summary_en,
        disclaimer_en,
        disclaimer_ar,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_evaluate_kernel_dma_hw_takes_precedence_over_policy() {
        for policy in [None, Some(0), Some(1), Some(2), Some(3)] {
            let (item, penalty) = evaluate_kernel_dma_compliance(true, policy);
            assert_eq!(item.id, "kernel_dma");
            assert_eq!(item.status, ComplianceStatus::Compliant);
            assert_eq!(penalty, 0);
            assert!(item.current_value.contains("Kernel DMA Guard Active"));
            assert!(item.current_value_ar.contains("Kernel DMA Guard"));
            assert!(item.details_en.contains("IOMMU"));
            assert!(item.details_ar.contains("IOMMU"));
        }
    }

    #[test]
    fn test_evaluate_kernel_dma_policy_zero_and_one_are_compliant_with_distinct_labels() {
        let (item_zero, penalty_zero) = evaluate_kernel_dma_compliance(false, Some(0));
        assert_eq!(item_zero.id, "kernel_dma");
        assert_eq!(item_zero.status, ComplianceStatus::Compliant);
        assert_eq!(penalty_zero, 0);
        assert!(item_zero
            .current_value
            .contains("DeviceEnumerationPolicy=0"));
        assert!(item_zero.current_value.contains("Block All"));
        assert!(item_zero
            .current_value_ar
            .contains("DeviceEnumerationPolicy=0"));
        assert!(item_zero.details_en.contains("DeviceEnumerationPolicy=0"));
        assert!(item_zero.details_ar.contains("DeviceEnumerationPolicy=0"));

        let (item_one, penalty_one) = evaluate_kernel_dma_compliance(false, Some(1));
        assert_eq!(item_one.id, "kernel_dma");
        assert_eq!(item_one.status, ComplianceStatus::Compliant);
        assert_eq!(penalty_one, 0);
        assert!(item_one.current_value.contains("DeviceEnumerationPolicy=1"));
        assert!(item_one.current_value.contains("Block While Locked"));
        assert!(item_one
            .current_value_ar
            .contains("DeviceEnumerationPolicy=1"));
        assert!(item_one.details_en.contains("DeviceEnumerationPolicy=1"));
        assert!(item_one.details_en.contains("locked"));
        assert!(item_one.details_ar.contains("DeviceEnumerationPolicy=1"));
        assert!(item_one.details_ar.contains("القفل"));

        assert_ne!(item_zero.current_value, item_one.current_value);
        assert_ne!(item_zero.current_value_ar, item_one.current_value_ar);
        assert_ne!(item_zero.details_en, item_one.details_en);
        assert_ne!(item_zero.details_ar, item_one.details_ar);
    }

    #[test]
    fn test_evaluate_kernel_dma_unprotected_policies_emit_warning_and_penalty() {
        for policy in [Some(2), Some(3), None] {
            let (item, penalty) = evaluate_kernel_dma_compliance(false, policy);
            assert_eq!(item.id, "kernel_dma");
            assert_eq!(item.status, ComplianceStatus::Warning);
            assert_eq!(penalty, 10);
            assert!(item.current_value.contains("Not Enforced"));
            assert!(item.current_value_ar.contains("غير مفروض"));
            assert!(!item.details_en.is_empty());
            assert!(!item.details_ar.is_empty());
        }
    }
}
