use serde::{Deserialize, Serialize};

#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[repr(C)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    fn QueryPerformanceCounter(lp_performance_count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(lp_frequency: *mut i64) -> i32;
    fn GetLogicalProcessorInformationEx(
        relationship_type: u32,
        buffer: *mut u8,
        returned_length: *mut u32,
    ) -> i32;
    fn GetSystemFirmwareTable(
        firmware_table_provider_signature: u32,
        firmware_table_id: u32,
        p_firmware_table_buffer: *mut u8,
        buffer_size: u32,
    ) -> u32;
}

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(u_period: u32) -> u32;
    fn timeEndPeriod(u_period: u32) -> u32;
}

const RELATION_PROCESSOR_CORE: u32 = 0;
const RELATION_CACHE: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum CpuVendor {
    Intel,
    Amd,
    Other(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CpuArchitectureInfo {
    pub vendor: CpuVendor,
    pub brand_name: String,
    pub logical_cores: u32,
    pub physical_cores: u32,
    pub is_intel_hybrid: bool,
    pub p_cores: u32,
    pub e_cores: u32,
    pub is_amd_x3d: bool,
    pub l3_cache_kb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SystemCapabilities {
    pub total_ram_mb: u64,
    pub total_ram_gb: f64,
    pub is_laptop: bool,
    pub is_on_battery: bool,
    pub windows_build: u32,
    pub is_windows_11: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HardwareProfile {
    pub cpu: CpuArchitectureInfo,
    pub system: SystemCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PresetRecommendation {
    pub preset_id: String,
    pub name_ar: String,
    pub name_en: String,
    pub reason_ar: String,
    pub reason_en: String,
    pub confidence: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum LatencyRating {
    Optimal,
    Good,
    Acceptable,
    HighLatency,
    SevereStutter,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DpcLatencyReport {
    pub samples_count: usize,
    pub elapsed_ms: u64,
    pub max_latency_us: f64,
    pub avg_latency_us: f64,
    pub rating: LatencyRating,
    pub responsiveness_score: u32,
    pub message_ar: String,
    pub message_en: String,
}

/// Detects CPU architecture including Intel Hybrid (P-cores / E-cores) and AMD 3D V-Cache
pub fn detect_cpu_architecture() -> CpuArchitectureInfo {
    let mut brand_name = String::new();
    let mut vendor_str = String::new();

    // Open CentralProcessor\0 once for both ProcessorNameString and VendorIdentifier
    if let Ok(cpu_key) = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0",
            winreg::enums::KEY_READ,
        )
    {
        if let Ok(s) = cpu_key.get_value::<String, _>("ProcessorNameString") {
            brand_name = s.trim().to_string();
        }
        if let Ok(s) = cpu_key.get_value::<String, _>("VendorIdentifier") {
            vendor_str = s.trim().to_string();
        }
    }

    let brand_lower = brand_name.to_ascii_lowercase();

    let vendor = if vendor_str.eq_ignore_ascii_case("GenuineIntel") || brand_lower.contains("intel")
    {
        CpuVendor::Intel
    } else if vendor_str.eq_ignore_ascii_case("AuthenticAMD") || brand_lower.contains("amd") {
        CpuVendor::Amd
    } else {
        CpuVendor::Other(vendor_str)
    };

    let logical_cores = std::thread::available_parallelism()
        .map(|p| p.get() as u32)
        .unwrap_or(1);

    // Query GetLogicalProcessorInformationEx for physical cores, efficiency classes, and L3 cache
    let (physical_cores, p_cores, e_cores, has_hybrid_classes) =
        query_core_efficiency_classes(logical_cores);
    let l3_cache_kb = query_l3_cache_kb();

    // Intel Hybrid detection: distinct efficiency classes OR model matching Alder Lake/Raptor Lake/Core Ultra
    let is_intel_hybrid = match vendor {
        CpuVendor::Intel => {
            if has_hybrid_classes && e_cores > 0 {
                true
            } else {
                brand_lower.contains("ultra")
                    || (brand_lower.contains("core")
                        && (brand_lower.contains("12th")
                            || brand_lower.contains("13th")
                            || brand_lower.contains("14th")
                            || brand_lower.contains("i5-12")
                            || brand_lower.contains("i7-12")
                            || brand_lower.contains("i9-12")
                            || brand_lower.contains("i5-13")
                            || brand_lower.contains("i7-13")
                            || brand_lower.contains("i9-13")
                            || brand_lower.contains("i5-14")
                            || brand_lower.contains("i7-14")
                            || brand_lower.contains("i9-14")))
            }
        }
        _ => false,
    };

    // AMD 3D V-Cache detection: "X3D" or "3D V-Cache" in brand or Ryzen non-workstation with L3 cache >= 96MB (98304 KB)
    let is_amd_x3d = match vendor {
        CpuVendor::Amd => {
            brand_lower.contains("x3d")
                || brand_lower.contains("3d v-cache")
                || (brand_lower.contains("ryzen")
                    && !brand_lower.contains("threadripper")
                    && !brand_lower.contains("epyc")
                    && l3_cache_kb >= 98304)
        }
        _ => false,
    };

    CpuArchitectureInfo {
        vendor,
        brand_name,
        logical_cores,
        physical_cores,
        is_intel_hybrid,
        p_cores: if is_intel_hybrid && p_cores > 0 {
            p_cores
        } else {
            physical_cores
        },
        e_cores: if is_intel_hybrid { e_cores } else { 0 },
        is_amd_x3d,
        l3_cache_kb,
    }
}

/// Helper to query core count and efficiency classes via GetLogicalProcessorInformationEx
fn query_core_efficiency_classes(fallback_cores: u32) -> (u32, u32, u32, bool) {
    let mut returned_len: u32 = 0;
    unsafe {
        let _ = GetLogicalProcessorInformationEx(
            RELATION_PROCESSOR_CORE,
            std::ptr::null_mut(),
            &mut returned_len,
        );
    }

    if returned_len == 0 {
        return (fallback_cores, fallback_cores, 0, false);
    }

    let mut buffer = vec![0u8; returned_len as usize];
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            RELATION_PROCESSOR_CORE,
            buffer.as_mut_ptr(),
            &mut returned_len,
        )
    };

    if ok == 0 {
        return (fallback_cores, fallback_cores, 0, false);
    }

    let mut physical_cores = 0u32;
    let mut classes = std::collections::BTreeMap::<u8, u32>::new();

    let mut offset = 0usize;
    while offset + 8 <= buffer.len() {
        let rel = u32::from_ne_bytes(buffer[offset..offset + 4].try_into().unwrap_or_default());
        let size = u32::from_ne_bytes(
            buffer[offset + 4..offset + 8]
                .try_into()
                .unwrap_or_default(),
        ) as usize;

        if size == 0 || offset + size > buffer.len() {
            break;
        }

        if rel == RELATION_PROCESSOR_CORE && size >= 10 {
            physical_cores += 1;
            let efficiency_class = buffer[offset + 9];
            *classes.entry(efficiency_class).or_insert(0) += 1;
        }

        offset += size;
    }

    if physical_cores == 0 {
        physical_cores = fallback_cores;
    }

    let has_hybrid = classes.len() > 1;
    let (p_cores, e_cores) = if has_hybrid {
        // BTreeMap is already sorted ascending by efficiency class: highest = P-cores, lower = E-cores
        let p = classes
            .values()
            .next_back()
            .copied()
            .unwrap_or(physical_cores);
        let e: u32 = classes
            .values()
            .take(classes.len().saturating_sub(1))
            .copied()
            .sum();
        (p, e)
    } else {
        (physical_cores, 0)
    };

    (physical_cores, p_cores, e_cores, has_hybrid)
}

/// Helper to query L3 cache size in kilobytes via GetLogicalProcessorInformationEx
fn query_l3_cache_kb() -> u64 {
    let mut returned_len: u32 = 0;
    unsafe {
        let _ = GetLogicalProcessorInformationEx(
            RELATION_CACHE,
            std::ptr::null_mut(),
            &mut returned_len,
        );
    }

    if returned_len == 0 {
        return 0;
    }

    let mut buffer = vec![0u8; returned_len as usize];
    let ok = unsafe {
        GetLogicalProcessorInformationEx(RELATION_CACHE, buffer.as_mut_ptr(), &mut returned_len)
    };

    if ok == 0 {
        return 0;
    }

    let mut total_l3_bytes = 0u64;
    let mut offset = 0usize;

    while offset + 8 <= buffer.len() {
        let rel = u32::from_ne_bytes(buffer[offset..offset + 4].try_into().unwrap_or_default());
        let size = u32::from_ne_bytes(
            buffer[offset + 4..offset + 8]
                .try_into()
                .unwrap_or_default(),
        ) as usize;

        if size == 0 || offset + size > buffer.len() {
            break;
        }

        if rel == RELATION_CACHE && size >= 16 {
            // CACHE_DESCRIPTOR: Level is at offset 8, CacheSize is at offset 12 (u32)
            let level = buffer[offset + 8];
            if level == 3 {
                let cache_size = u32::from_ne_bytes(
                    buffer[offset + 12..offset + 16]
                        .try_into()
                        .unwrap_or_default(),
                );
                total_l3_bytes += cache_size as u64;
            }
        }

        offset += size;
    }

    total_l3_bytes / 1024
}

/// Detects total RAM, laptop/battery status, and Windows build number
pub fn detect_system_capabilities() -> SystemCapabilities {
    let mut mem: MemoryStatusEx = unsafe { std::mem::zeroed() };
    mem.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;

    let total_ram_bytes = unsafe {
        if GlobalMemoryStatusEx(&mut mem) != 0 {
            mem.ull_total_phys
        } else {
            8 * 1024 * 1024 * 1024
        }
    };

    let total_ram_mb = total_ram_bytes / (1024 * 1024);
    let total_ram_gb = (total_ram_bytes as f64) / (1024.0 * 1024.0 * 1024.0);

    let mut power: SystemPowerStatus = unsafe { std::mem::zeroed() };
    let has_power = unsafe { GetSystemPowerStatus(&mut power) != 0 };

    // BatteryFlag: 128 means no system battery (Desktop), 255 means unknown
    let is_laptop = has_power && power.battery_flag != 128 && power.battery_flag != 255;
    let is_on_battery = has_power && power.ac_line_status == 0;

    let mut windows_build = 19045u32;
    if let Ok(Some((_, val))) = crate::registry::reg_get_raw(
        "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion",
        "CurrentBuildNumber",
    ) {
        if let Some(s) = val.as_str() {
            if let Ok(n) = s.parse::<u32>() {
                windows_build = n;
            }
        } else if let Some(n) = val.as_u64() {
            windows_build = n as u32;
        }
    }

    let is_windows_11 = windows_build >= 22000;

    SystemCapabilities {
        total_ram_mb,
        total_ram_gb,
        is_laptop,
        is_on_battery,
        windows_build,
        is_windows_11,
    }
}

static HARDWARE_PROFILE_CACHE: std::sync::OnceLock<HardwareProfile> = std::sync::OnceLock::new();

/// Detects and caches the complete hardware profile via `OnceLock`.
/// Subsequent calls are instantaneous with zero syscall overhead.
pub fn detect_hardware_profile() -> HardwareProfile {
    HARDWARE_PROFILE_CACHE
        .get_or_init(|| HardwareProfile {
            cpu: detect_cpu_architecture(),
            system: detect_system_capabilities(),
        })
        .clone()
}

/// Retrieves the complete hardware profile (cached via `detect_hardware_profile`)
pub fn get_hardware_profile() -> HardwareProfile {
    detect_hardware_profile()
}

/// Recommends the optimal optimization preset based on hardware characteristics
pub fn recommend_preset(profile: &HardwareProfile) -> PresetRecommendation {
    // 1. Dedicated Gaming hardware: AMD 3D V-Cache or Intel Hybrid desktop with >= 15GB RAM
    if profile.cpu.is_amd_x3d
        || (profile.cpu.is_intel_hybrid
            && profile.system.total_ram_gb >= 15.0
            && !profile.system.is_laptop)
    {
        return PresetRecommendation {
            preset_id: "Gaming".to_string(),
            name_ar: "الألعاب (Gaming)".to_string(),
            name_en: "Gaming".to_string(),
            reason_ar: "تم اكتشاف معالج متطور موجه للألعاب (3D V-Cache / Intel Hybrid) مع ذاكرة كافية. نوصي بنمط الألعاب لتقليل زمن الاستجابة إلى أدنى حد."
                .to_string(),
            reason_en: "High-performance gaming CPU (3D V-Cache / Intel Hybrid) with ample RAM detected. Recommended for minimal input latency and highest frame consistency."
                .to_string(),
            confidence: 0.95,
        };
    }

    // 2. High-RAM & high-core workstation / desktop
    if profile.system.total_ram_gb >= 31.0 && profile.cpu.logical_cores >= 12 {
        return PresetRecommendation {
            preset_id: "Performance".to_string(),
            name_ar: "الأداء العالي (Performance)".to_string(),
            name_en: "Performance".to_string(),
            reason_ar: "تم اكتشاف عتاد قوي متعدد الأنوية مع سعة ذاكرة فائقة. نوصي بنمط الأداء لتحقيق أقصى استجابة دون قيود."
                .to_string(),
            reason_en: "Multi-core processor and extensive RAM detected. Performance preset recommended for maximum system throughput."
                .to_string(),
            confidence: 0.90,
        };
    }

    // 3. Mobile laptops or budget RAM
    if profile.system.is_laptop || profile.system.total_ram_gb <= 8.5 {
        return PresetRecommendation {
            preset_id: "Balanced".to_string(),
            name_ar: "المتوازن (Balanced)".to_string(),
            name_en: "Balanced".to_string(),
            reason_ar: "تم اكتشاف جهاز محمول أو سعة ذاكرة اقتصادية. نوصي بالإعداد المتوازن للاستجابة السلسة دون استنزاف البطارية أو الذاكرة."
                .to_string(),
            reason_en: "Mobile device or budget memory profile detected. Balanced preset recommended for smooth responsiveness and power efficiency."
                .to_string(),
            confidence: 0.85,
        };
    }

    // 4. Safe baseline fallback
    PresetRecommendation {
        preset_id: "Safe".to_string(),
        name_ar: "الأساسي (Safe)".to_string(),
        name_en: "Safe".to_string(),
        reason_ar: "الإعداد الأساسي الآمن والموصى به لجميع الأجهزة لتحسين الخصوصية وحماية النظام واستقرار التشغيل."
            .to_string(),
        reason_en: "Baseline safe privacy and security hardening recommended for guaranteed stability across all configurations."
            .to_string(),
        confidence: 0.80,
    }
}

struct TimePeriodGuard(u32);

impl TimePeriodGuard {
    fn acquire(period_ms: u32) -> Self {
        unsafe { timeBeginPeriod(period_ms) };
        Self(period_ms)
    }
}

impl Drop for TimePeriodGuard {
    fn drop(&mut self) {
        unsafe { timeEndPeriod(self.0) };
    }
}

/// Measures system responsiveness via thread dispatch sleep wake-up jitter
pub fn measure_system_responsiveness(sample_count: usize) -> DpcLatencyReport {
    let mut freq = 0i64;
    unsafe {
        if QueryPerformanceFrequency(&mut freq) == 0 || freq <= 0 {
            return DpcLatencyReport {
                samples_count: 0,
                elapsed_ms: 0,
                max_latency_us: 0.0,
                avg_latency_us: 0.0,
                rating: LatencyRating::Acceptable,
                responsiveness_score: 80,
                message_ar: "تعذر قراءة مؤقت الأداء عالي الدقة.".to_string(),
                message_en: "High-resolution performance counter unavailable.".to_string(),
            };
        }
    }

    let freq_f64 = freq as f64;
    let actual_samples = sample_count.clamp(50, 1000);

    let _timer_guard = TimePeriodGuard::acquire(1);

    let mut start_time = 0i64;
    unsafe { QueryPerformanceCounter(&mut start_time) };

    let mut max_spike_us = 0.0f64;
    let mut total_spike_us = 0.0f64;
    let target_interval_us = 1000.0f64; // 1 ms target

    for _ in 0..actual_samples {
        let mut t1 = 0i64;
        unsafe { QueryPerformanceCounter(&mut t1) };

        std::thread::sleep(std::time::Duration::from_millis(1));

        let mut t2 = 0i64;
        unsafe { QueryPerformanceCounter(&mut t2) };

        let elapsed_sample_us = ((t2 - t1).max(0) as f64 / freq_f64) * 1_000_000.0;
        let spike = (elapsed_sample_us - target_interval_us).max(0.0);

        if spike > max_spike_us {
            max_spike_us = spike;
        }
        total_spike_us += spike;
    }

    let mut end_time = 0i64;
    unsafe { QueryPerformanceCounter(&mut end_time) };
    drop(_timer_guard);

    let elapsed_ms = ((end_time - start_time).max(0) as f64 / freq_f64 * 1000.0) as u64;
    let max_latency_us = max_spike_us;
    let avg_latency_us = total_spike_us / (actual_samples as f64);

    let (rating, score, msg_ar, msg_en) = if max_latency_us < 500.0 {
        (
            LatencyRating::Optimal,
            98,
            "استجابة ممتازة وفائقة النعومة: تشتت إيقاظ المجدول وتأخير الإرسال منخفض جداً ومثالي للألعاب وبث الصوت.".to_string(),
            "Optimal responsiveness: Scheduler wake-up jitter is minimal, ideal for competitive gaming and low-latency audio.".to_string(),
        )
    } else if max_latency_us < 1200.0 {
        (
            LatencyRating::Good,
            88,
            "استجابة جيدة جداً: المجدول يستجيب بسرعة ولا توجد اختناقات ملحوظة في إيقاظ الخيوط."
                .to_string(),
            "Good responsiveness: Low scheduler dispatch jitter with smooth multitasking."
                .to_string(),
        )
    } else if max_latency_us < 2500.0 {
        (
            LatencyRating::Acceptable,
            72,
            "استجابة مقبولة: قد يظهر بعض التشتت في استجابة المجدول أثناء الأحمال العالية.".to_string(),
            "Acceptable responsiveness: Occasional scheduler dispatch delay detected under background load.".to_string(),
        )
    } else if max_latency_us < 5000.0 {
        (
            LatencyRating::HighLatency,
            50,
            "تشتت مرتفع في إيقاظ المجدول: قد يظهر تقطيع خفيف. للتأكد من مصدره (برامج التشغيل/DPC) استخدم أداة مخصصة مثل LatencyMon."
                .to_string(),
            "High latency: Elevated scheduler wake-up jitter; micro-stutter is possible. Use a dedicated DPC tool (e.g. LatencyMon) to confirm driver causes."
                .to_string(),
        )
    } else {
        (
            LatencyRating::SevereStutter,
            30,
            "تشتت شديد في إيقاظ المجدول: تقطيع الصوت والإطارات محتمل. استخدم أداة مخصصة مثل LatencyMon لتحديد برنامج التشغيل المسبب."
                .to_string(),
            "Severe stutter: Severe scheduler wake-up jitter; audio dropouts and frame stutter likely. Use a dedicated DPC tool (e.g. LatencyMon) to find the responsible driver."
                .to_string(),
        )
    };

    DpcLatencyReport {
        samples_count: actual_samples,
        elapsed_ms,
        max_latency_us,
        avg_latency_us,
        rating,
        responsiveness_score: score,
        message_ar: msg_ar,
        message_en: msg_en,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct HardwareDiagnostics {
    pub cpu_name: String,
    pub gpu_name: String,
    pub total_ram_gb: f64,
    pub sticks_count: u32,
    pub channel_mode: String,
    pub configured_clock_mhz: u32,
    pub max_speed_mhz: u32,
    pub is_xmp_active: Option<bool>,
    pub xmp_status_en: String,
    pub xmp_status_ar: String,
    pub trim_enabled: bool,
    pub trim_status_en: String,
    pub trim_status_ar: String,
    pub hags_enabled: bool,
    pub hags_status_en: String,
    pub hags_status_ar: String,
    pub summary_text_en: String,
    pub summary_text_ar: String,
    pub details: Vec<String>,
    pub recommendation: PresetRecommendation,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SmbiosMemorySummary {
    sticks_count: u32,
    configured_clock_mhz: u32,
    max_speed_mhz: u32,
}

fn parse_smbios_memory_devices(raw_smbios_table: &[u8]) -> SmbiosMemorySummary {
    if raw_smbios_table.len() < 8 {
        return SmbiosMemorySummary::default();
    }
    let declared_len =
        u32::from_le_bytes(raw_smbios_table[4..8].try_into().unwrap_or_default()) as usize;
    let end = raw_smbios_table
        .len()
        .min(8usize.saturating_add(declared_len));
    let data = &raw_smbios_table[8..end];

    let mut summary = SmbiosMemorySummary::default();
    let mut pos = 0usize;

    while pos.saturating_add(4) <= data.len() {
        let struct_type = data[pos];
        let formatted_len = data[pos + 1] as usize;
        if formatted_len < 4 || pos.saturating_add(formatted_len).saturating_add(2) > data.len() {
            break;
        }

        if struct_type == 17 {
            let entry = &data[pos..pos + formatted_len];
            let size_val = if formatted_len >= 0x0E {
                u16::from_le_bytes([entry[0x0C], entry[0x0D]])
            } else {
                0
            };
            let ext_size = if formatted_len >= 0x20 {
                u32::from_le_bytes([entry[0x1C], entry[0x1D], entry[0x1E], entry[0x1F]])
                    & 0x7FFF_FFFF
            } else {
                0
            };

            let is_populated = match size_val {
                0 | 0xFFFF => false,
                0x7FFF => ext_size > 0,
                _ => true,
            };

            if is_populated {
                summary.sticks_count = summary.sticks_count.saturating_add(1);

                let mut rated_mhz = if formatted_len >= 0x17 {
                    u16::from_le_bytes([entry[0x15], entry[0x16]]) as u32
                } else {
                    0
                };
                if rated_mhz == 0xFFFF && formatted_len >= 0x58 {
                    rated_mhz =
                        u32::from_le_bytes([entry[0x54], entry[0x55], entry[0x56], entry[0x57]])
                            & 0x7FFF_FFFF;
                } else if rated_mhz == 0xFFFF {
                    rated_mhz = 0;
                }

                let mut configured_mhz = if formatted_len >= 0x22 {
                    u16::from_le_bytes([entry[0x20], entry[0x21]]) as u32
                } else {
                    0
                };
                if configured_mhz == 0xFFFF && formatted_len >= 0x5C {
                    configured_mhz =
                        u32::from_le_bytes([entry[0x58], entry[0x59], entry[0x5A], entry[0x5B]])
                            & 0x7FFF_FFFF;
                } else if configured_mhz == 0xFFFF {
                    configured_mhz = 0;
                }

                if rated_mhz > summary.max_speed_mhz {
                    summary.max_speed_mhz = rated_mhz;
                }
                if configured_mhz > summary.configured_clock_mhz {
                    summary.configured_clock_mhz = configured_mhz;
                }
            }
        }

        if struct_type == 127 {
            break;
        }

        let mut next = pos.saturating_add(formatted_len);
        let mut found_end = false;
        while next.saturating_add(1) < data.len() {
            if data[next] == 0 && data[next + 1] == 0 {
                pos = next.saturating_add(2);
                found_end = true;
                break;
            }
            next = next.saturating_add(1);
        }
        if !found_end {
            break;
        }
    }

    if summary.max_speed_mhz == 0 && summary.configured_clock_mhz > 0 {
        summary.max_speed_mhz = summary.configured_clock_mhz;
    }

    summary
}

const MAX_SMBIOS_BUFFER_BYTES: u32 = 16 * 1024 * 1024;
static SMBIOS_MEMORY_CACHE: std::sync::OnceLock<SmbiosMemorySummary> = std::sync::OnceLock::new();

fn query_smbios_memory_summary() -> SmbiosMemorySummary {
    *SMBIOS_MEMORY_CACHE.get_or_init(|| {
        const RSMB_SIG: u32 = u32::from_be_bytes(*b"RSMB");
        let required = unsafe { GetSystemFirmwareTable(RSMB_SIG, 0, std::ptr::null_mut(), 0) };
        if !(8..=MAX_SMBIOS_BUFFER_BYTES).contains(&required) {
            return SmbiosMemorySummary::default();
        }
        let mut buf = vec![0u8; required as usize];
        let written = unsafe { GetSystemFirmwareTable(RSMB_SIG, 0, buf.as_mut_ptr(), required) };
        if written < 8 || written > required {
            return SmbiosMemorySummary::default();
        }
        parse_smbios_memory_devices(&buf[..written as usize])
    })
}

pub fn get_hardware_diagnostics() -> HardwareDiagnostics {
    let profile = get_hardware_profile();
    let cpu_name = if profile.cpu.brand_name.is_empty() {
        "Unknown Processor".to_string()
    } else {
        profile.cpu.brand_name.clone()
    };

    let mut gpu_name = "Standard Display Adapter".to_string();
    if let Ok(Some((_, val))) = crate::registry::reg_get_raw(
        "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0000",
        "DriverDesc",
    ) {
        if let Some(s) = val.as_str() {
            if !s.trim().is_empty() {
                gpu_name = s.trim().to_string();
            }
        }
    }

    let trim_val = crate::registry::reg_get_raw(
        "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\FileSystem",
        "DisableDeleteNotify",
    );
    let trim_enabled = match trim_val {
        Ok(Some((_, v))) => v.as_u64().unwrap_or(1) == 0,
        _ => true,
    };
    let trim_status_en = if trim_enabled {
        "Active (TRIM enabled)"
    } else {
        "Disabled (TRIM inactive)"
    }
    .to_string();
    let trim_status_ar = if trim_enabled {
        "مفعّل (TRIM نشط)"
    } else {
        "معطّل (TRIM غير نشط)"
    }
    .to_string();

    let hags_val = crate::registry::reg_get_raw(
        "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers",
        "HwSchMode",
    );
    let hags_enabled = match hags_val {
        Ok(Some((_, v))) => v.as_u64().unwrap_or(0) == 2,
        _ => false,
    };
    let hags_status_en = if hags_enabled {
        "Enabled (Hardware Accelerated GPU Scheduling active)"
    } else {
        "Disabled"
    }
    .to_string();
    let hags_status_ar = if hags_enabled {
        "مفعّل (جدولة معالجة الرسومات المسرّعة بالعتاد نشطة)"
    } else {
        "معطّل"
    }
    .to_string();

    let total_ram_gb = profile.system.total_ram_gb;
    let mem_summary = query_smbios_memory_summary();
    let sticks_count = mem_summary.sticks_count;
    let channel_mode = match sticks_count {
        0 => "Unknown",
        1 => "Single Channel",
        2 => "Dual Channel",
        _ => "Dual/Multi Channel",
    }
    .to_string();
    let configured_clock_mhz = mem_summary.configured_clock_mhz;
    let max_speed_mhz = mem_summary.max_speed_mhz;
    let is_xmp_active = if configured_clock_mhz > 0 {
        Some(
            configured_clock_mhz >= 3000
                || (max_speed_mhz > 2666 && configured_clock_mhz >= max_speed_mhz),
        )
    } else {
        None
    };
    let (xmp_status_en, xmp_status_ar) = match is_xmp_active {
        Some(true) => (
            format!("Active (XMP/EXPO @ {} MHz)", configured_clock_mhz),
            format!("مفعّل (ملف XMP/EXPO @ {} MHz)", configured_clock_mhz),
        ),
        Some(false) => (
            format!("Inactive (Standard @ {} MHz)", configured_clock_mhz),
            format!("غير مفعّل (تردد قياسي @ {} MHz)", configured_clock_mhz),
        ),
        None => ("Unknown / Unverified".to_string(), "غير مؤكد".to_string()),
    };

    let recommendation = recommend_preset(&profile);

    let summary_text_en = format!(
        "CPU: {}\nGPU: {}\nRAM: {:.1} GB ({} Mode)\nStorage TRIM: {}\nGPU HAGS: {}\nRecommended Preset: {}",
        cpu_name, gpu_name, total_ram_gb, channel_mode, trim_status_en, hags_status_en, recommendation.name_en
    );
    let summary_text_ar = format!(
        "المعالج: {}\nكرت الشاشة: {}\nالذاكرة: {:.1} جيجابايت (وضع {})\nحالة TRIM: {}\nحالة HAGS: {}\nالوضع الموصى به: {}",
        cpu_name, gpu_name, total_ram_gb, channel_mode, trim_status_ar, hags_status_ar, recommendation.name_ar
    );

    let mut details = Vec::new();
    details.push(format!("Processor Architecture: {:?}", profile.cpu.vendor));
    details.push(format!("Logical Processors: {}", profile.cpu.logical_cores));
    details.push(format!("Physical Cores: {}", profile.cpu.physical_cores));
    if profile.cpu.is_intel_hybrid {
        details.push(format!(
            "Intel Hybrid: {} P-cores / {} E-cores",
            profile.cpu.p_cores, profile.cpu.e_cores
        ));
    }
    if profile.cpu.is_amd_x3d {
        details.push("AMD 3D V-Cache Detected".to_string());
    }
    if sticks_count > 0 {
        details.push(format!(
            "Memory Modules (SMBIOS): {} stick(s), Configured {} MHz / Rated {} MHz",
            sticks_count, configured_clock_mhz, max_speed_mhz
        ));
    }
    details.push(format!(
        "Windows Build: {} (Windows 11: {})",
        profile.system.windows_build, profile.system.is_windows_11
    ));

    HardwareDiagnostics {
        cpu_name,
        gpu_name,
        total_ram_gb,
        sticks_count,
        channel_mode,
        configured_clock_mhz,
        max_speed_mhz,
        is_xmp_active,
        xmp_status_en,
        xmp_status_ar,
        trim_enabled,
        trim_status_en,
        trim_status_ar,
        hags_enabled,
        hags_status_en,
        hags_status_ar,
        summary_text_en,
        summary_text_ar,
        details,
        recommendation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_type17_record(size: u16, rated_speed: u16, configured_speed: u16) -> Vec<u8> {
        let mut rec = vec![0u8; 0x22];
        rec[0] = 17;
        rec[1] = 0x22;
        rec[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
        rec[0x15..0x17].copy_from_slice(&rated_speed.to_le_bytes());
        rec[0x20..0x22].copy_from_slice(&configured_speed.to_le_bytes());
        rec.extend_from_slice(b"DIMM_A1\0\0");
        rec
    }

    fn wrap_smbios_table(records: &[u8]) -> Vec<u8> {
        let mut table = Vec::with_capacity(8 + records.len());
        table.extend_from_slice(&[0, 3, 3, 0]);
        table.extend_from_slice(&(records.len() as u32).to_le_bytes());
        table.extend_from_slice(records);
        table
    }

    #[test]
    fn test_parse_smbios_type17_populated_and_empty_slots() {
        let mut body = Vec::new();
        // Empty slot (size = 0) should not count
        body.extend_from_slice(&build_type17_record(0, 3200, 0));
        // Two populated 16GB DIMMs running at 3600 MHz (rated 2666/3600)
        body.extend_from_slice(&build_type17_record(16384, 3600, 3600));
        body.extend_from_slice(&build_type17_record(16384, 3600, 3600));
        // End-of-table (Type 127)
        body.extend_from_slice(&[127, 4, 0, 0, 0, 0]);

        let raw = wrap_smbios_table(&body);
        let parsed = parse_smbios_memory_devices(&raw);
        assert_eq!(parsed.sticks_count, 2);
        assert_eq!(parsed.configured_clock_mhz, 3600);
        assert_eq!(parsed.max_speed_mhz, 3600);
    }

    #[test]
    fn test_parse_smbios_missing_speeds_returns_zero() {
        let mut body = Vec::new();
        body.extend_from_slice(&build_type17_record(8192, 0, 0));
        body.extend_from_slice(&[127, 4, 0, 0, 0, 0]);
        let raw = wrap_smbios_table(&body);
        let parsed = parse_smbios_memory_devices(&raw);
        assert_eq!(parsed.sticks_count, 1);
        assert_eq!(parsed.configured_clock_mhz, 0);
        assert_eq!(parsed.max_speed_mhz, 0);
    }
}
