use tempfile::tempdir;
use win_tweak_core::debloat::{is_safe_to_remove, PROTECTED_APPX_PATTERNS, SAFE_DEBLOAT_PATTERNS};
use win_tweak_core::hardware::{
    detect_cpu_architecture, detect_hardware_profile, detect_system_capabilities,
    get_hardware_profile, measure_system_responsiveness, recommend_preset, CpuArchitectureInfo,
    CpuVendor, HardwareProfile, SystemCapabilities,
};
use win_tweak_core::journal::Journal;
use win_tweak_core::network::{benchmark_dns_providers, DNS_PROVIDERS};

#[test]
fn test_detect_hardware_profile_caching() {
    let p1 = detect_hardware_profile();
    let p2 = detect_hardware_profile();
    let p3 = get_hardware_profile();

    assert_eq!(
        p1, p2,
        "detect_hardware_profile calls must return identical cached profiles"
    );
    assert_eq!(
        p1, p3,
        "get_hardware_profile must match detect_hardware_profile"
    );
    assert!(p1.cpu.logical_cores >= 1);
    assert!(p1.system.total_ram_gb > 0.0);
}

#[test]
fn test_detect_cpu_architecture_live() {
    let cpu = detect_cpu_architecture();
    println!("Live CPU Architecture Info: {:?}", cpu);

    let profile = get_hardware_profile();
    assert_eq!(profile.cpu.logical_cores, cpu.logical_cores);

    assert!(cpu.logical_cores >= 1);
    assert!(cpu.physical_cores >= 1);
    assert!(cpu.physical_cores <= cpu.logical_cores);

    if cpu.is_intel_hybrid {
        assert_eq!(cpu.vendor, CpuVendor::Intel);
        assert!(cpu.p_cores > 0);
        assert!(cpu.e_cores > 0);
        assert_eq!(cpu.p_cores + cpu.e_cores, cpu.physical_cores);
    }

    if cpu.is_amd_x3d {
        assert_eq!(cpu.vendor, CpuVendor::Amd);
    }
}

#[test]
fn test_detect_system_capabilities_live() {
    let caps = detect_system_capabilities();
    println!("Live System Capabilities: {:?}", caps);

    assert!(caps.total_ram_mb > 1024, "System RAM must be > 1 GB");
    assert!(caps.total_ram_gb > 1.0);
    assert!(
        caps.windows_build > 10000,
        "Windows build must be recognized"
    );
}

#[test]
fn test_preset_recommendation_matrix_synthetic() {
    // 1. AMD 3D V-Cache profile -> Gaming
    let amd_x3d_profile = HardwareProfile {
        cpu: CpuArchitectureInfo {
            vendor: CpuVendor::Amd,
            brand_name: "AMD Ryzen 7 7800X3D 8-Core Processor".to_string(),
            logical_cores: 16,
            physical_cores: 8,
            is_intel_hybrid: false,
            p_cores: 8,
            e_cores: 0,
            is_amd_x3d: true,
            l3_cache_kb: 98304,
        },
        system: SystemCapabilities {
            total_ram_mb: 32768,
            total_ram_gb: 32.0,
            is_laptop: false,
            is_on_battery: false,
            windows_build: 22631,
            is_windows_11: true,
        },
    };
    let rec1 = recommend_preset(&amd_x3d_profile);
    assert_eq!(rec1.preset_id, "Gaming");
    assert!(rec1.confidence >= 0.90);

    // 2. Intel Hybrid Gaming Desktop -> Gaming
    let intel_hybrid_profile = HardwareProfile {
        cpu: CpuArchitectureInfo {
            vendor: CpuVendor::Intel,
            brand_name: "13th Gen Intel(R) Core(TM) i7-13700K".to_string(),
            logical_cores: 24,
            physical_cores: 16,
            is_intel_hybrid: true,
            p_cores: 8,
            e_cores: 8,
            is_amd_x3d: false,
            l3_cache_kb: 30720,
        },
        system: SystemCapabilities {
            total_ram_mb: 32768,
            total_ram_gb: 32.0,
            is_laptop: false,
            is_on_battery: false,
            windows_build: 22631,
            is_windows_11: true,
        },
    };
    let rec2 = recommend_preset(&intel_hybrid_profile);
    assert_eq!(rec2.preset_id, "Gaming");

    // 3. Workstation-class multi-core non-gaming -> Performance
    let workstation_profile = HardwareProfile {
        cpu: CpuArchitectureInfo {
            vendor: CpuVendor::Amd,
            brand_name: "AMD Ryzen Threadripper 3960X 24-Core Processor".to_string(),
            logical_cores: 48,
            physical_cores: 24,
            is_intel_hybrid: false,
            p_cores: 24,
            e_cores: 0,
            is_amd_x3d: false,
            l3_cache_kb: 131072,
        },
        system: SystemCapabilities {
            total_ram_mb: 65536,
            total_ram_gb: 64.0,
            is_laptop: false,
            is_on_battery: false,
            windows_build: 22631,
            is_windows_11: true,
        },
    };
    let rec3 = recommend_preset(&workstation_profile);
    assert_eq!(rec3.preset_id, "Performance");

    // 4. Budget / Mobile profile -> Balanced
    let mobile_profile = HardwareProfile {
        cpu: CpuArchitectureInfo {
            vendor: CpuVendor::Intel,
            brand_name: "Intel(R) Core(TM) i3-1115G4 @ 3.00GHz".to_string(),
            logical_cores: 4,
            physical_cores: 2,
            is_intel_hybrid: false,
            p_cores: 2,
            e_cores: 0,
            is_amd_x3d: false,
            l3_cache_kb: 6144,
        },
        system: SystemCapabilities {
            total_ram_mb: 8192,
            total_ram_gb: 8.0,
            is_laptop: true,
            is_on_battery: true,
            windows_build: 19045,
            is_windows_11: false,
        },
    };
    let rec4 = recommend_preset(&mobile_profile);
    assert_eq!(rec4.preset_id, "Balanced");

    // 5. Standard desktop fallback -> Safe
    let baseline_profile = HardwareProfile {
        cpu: CpuArchitectureInfo {
            vendor: CpuVendor::Intel,
            brand_name: "Intel(R) Core(TM) i5-8400 CPU @ 2.80GHz".to_string(),
            logical_cores: 6,
            physical_cores: 6,
            is_intel_hybrid: false,
            p_cores: 6,
            e_cores: 0,
            is_amd_x3d: false,
            l3_cache_kb: 9216,
        },
        system: SystemCapabilities {
            total_ram_mb: 16384,
            total_ram_gb: 16.0,
            is_laptop: false,
            is_on_battery: false,
            windows_build: 19045,
            is_windows_11: false,
        },
    };
    let rec5 = recommend_preset(&baseline_profile);
    assert_eq!(rec5.preset_id, "Safe");
}

#[test]
fn test_dpc_latency_responsiveness_measurement() {
    let report = measure_system_responsiveness(500);
    println!("DPC Latency Report: {:?}", report);

    assert_eq!(report.samples_count, 500);
    assert!(report.responsiveness_score > 0);
    assert!(report.responsiveness_score <= 100);
    assert!(report.max_latency_us >= 0.0);
    assert!(report.avg_latency_us >= 0.0);
    assert!(!report.message_ar.is_empty());
    assert!(!report.message_en.is_empty());
}

#[test]
fn test_debloat_safety_and_protected_package_filtering() {
    // Critical system packages must NEVER be removed
    for protected in PROTECTED_APPX_PATTERNS {
        assert!(
            !is_safe_to_remove(protected),
            "Protected package '{}' must NEVER be marked safe to remove",
            protected
        );
        let mixed_case = format!("mIcRoSoFt.{}", &protected[10..]);
        assert!(
            !is_safe_to_remove(&mixed_case),
            "Protected package '{}' case-insensitive check failed",
            mixed_case
        );
    }

    // Curated safe debloat packages must be allowed
    for safe in SAFE_DEBLOAT_PATTERNS {
        assert!(
            is_safe_to_remove(safe),
            "Curated bloatware '{}' must be safe to remove",
            safe
        );
    }
}

#[test]
fn test_dns_provider_definitions_and_benchmarking() {
    assert_eq!(DNS_PROVIDERS.len(), 6);

    for p in DNS_PROVIDERS {
        assert!(!p.id.is_empty());
        assert!(!p.name.is_empty());
        assert!(p.primary_ipv4.parse::<std::net::Ipv4Addr>().is_ok());
        assert!(p.secondary_ipv4.parse::<std::net::Ipv4Addr>().is_ok());
        assert!(p.doh_template.starts_with("https://"));
    }

    let results = benchmark_dns_providers(600);
    assert_eq!(results.len(), 6);
    println!("DNS Benchmark results: {:?}", results);
}

#[test]
fn test_appx_snapshot_journal_roundtrip_and_rollback() {
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    let snap_path = journal.start_snapshot(&["debloat".to_string()]).unwrap();
    assert!(snap_path.exists());

    journal.set_current_key(Some("debloat".to_string()));
    journal
        .save_appx_original_state(
            "Microsoft.BingWeather_4.53.51153.0_x64__8wekyb3d8bbwe",
            "Microsoft.BingWeather_8wekyb3d8bbwe",
            false,
            Some(
                "C:\\Program Files\\WindowsApps\\Microsoft.BingWeather\\AppxManifest.xml"
                    .to_string(),
            ),
        )
        .unwrap();

    journal.complete_snapshot("Completed", &[]).unwrap();

    // Verify snapshot JSON on disk
    let content = std::fs::read_to_string(&snap_path).unwrap();
    let snap: win_tweak_core::models::Snapshot = serde_json::from_str(&content).unwrap();

    assert_eq!(snap.appx.len(), 1);
    let appx_entry = snap
        .find_appx_entry("Microsoft.BingWeather_4.53.51153.0_x64__8wekyb3d8bbwe")
        .unwrap();
    assert_eq!(
        appx_entry.package_family_name,
        "Microsoft.BingWeather_8wekyb3d8bbwe"
    );
    assert_eq!(appx_entry.owners, vec!["debloat"]);

    // Real AppX rollback requires elevated VM scenario with staged packages
    if std::env::var("WIN_TWEAK_VM_INTEGRATION").is_ok() {
        let count = journal.revert(&["debloat".to_string()]).unwrap();
        assert_eq!(count, 1);
    }
}

#[test]
fn test_dns_snapshot_journal_roundtrip_and_rollback() {
    let Some(adapter) = win_tweak_core::network::get_active_network_interfaces()
        .into_iter()
        .next()
    else {
        // Live capture requires an active adapter. Offline parsing is tested separately.
        return;
    };
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    let snap_path = journal.start_snapshot(&["dns_cf".to_string()]).unwrap();
    assert!(snap_path.exists());

    journal.set_current_key(Some("dns_cf".to_string()));
    journal.save_dns_original_state(&adapter).unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    let content = std::fs::read_to_string(&snap_path).unwrap();
    let snap: win_tweak_core::models::Snapshot = serde_json::from_str(&content).unwrap();

    assert_eq!(snap.dns.len(), 1);
    let dns_entry = snap.find_dns_entry(&adapter).unwrap();
    assert_eq!(dns_entry.interface_alias, adapter);
    assert!(uuid::Uuid::parse_str(&dns_entry.interface_guid).is_ok());
    assert_eq!(dns_entry.owners, vec!["dns_cf"]);

    // Real DNS rollback requires elevated VM scenario with actual network adapters
    if std::env::var("WIN_TWEAK_VM_INTEGRATION").is_ok() {
        let count = journal.revert(&["dns_cf".to_string()]).unwrap();
        assert_eq!(count, 1);
    }
}

#[test]
fn test_cross_snapshot_dns_and_appx_dependency_conflicts() {
    let Some(adapter) = win_tweak_core::network::get_active_network_interfaces()
        .into_iter()
        .next()
    else {
        // Live capture requires an active adapter. Offline parsing is tested separately.
        return;
    };
    let tmp = tempdir().unwrap();
    let journal = Journal::new(Some(tmp.path().join("snapshots"))).unwrap();

    // Snapshot 1: dns_cf modifies Ethernet
    journal.start_snapshot(&["dns_cf".to_string()]).unwrap();
    journal.set_current_key(Some("dns_cf".to_string()));
    journal.save_dns_original_state(&adapter).unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    std::thread::sleep(std::time::Duration::from_millis(15));

    // Snapshot 2: dns_gg modifies Ethernet
    journal.start_snapshot(&["dns_gg".to_string()]).unwrap();
    journal.set_current_key(Some("dns_gg".to_string()));
    journal.save_dns_original_state(&adapter).unwrap();
    journal.complete_snapshot("Completed", &[]).unwrap();

    // Attempting to revert older dns_cf must be rejected because newer dns_gg modified the same interface
    let err = journal.revert(&["dns_cf".to_string()]).unwrap_err();
    assert!(
        err.to_string()
            .contains("Restore newer dependent options first"),
        "Expected dependency error, got: {}",
        err
    );
    assert!(err.to_string().contains(&format!("DNS {adapter}")));
}

#[test]
fn test_workstation_cache_does_not_falsely_trigger_x3d() {
    let threadripper_profile = HardwareProfile {
        cpu: CpuArchitectureInfo {
            vendor: CpuVendor::Amd,
            brand_name: "AMD Ryzen Threadripper PRO 5995WX 64-Cores".to_string(),
            logical_cores: 128,
            physical_cores: 64,
            is_intel_hybrid: false,
            p_cores: 64,
            e_cores: 0,
            is_amd_x3d: false,
            l3_cache_kb: 262144, // 256 MB
        },
        system: SystemCapabilities {
            total_ram_mb: 131072,
            total_ram_gb: 128.0,
            is_laptop: false,
            is_on_battery: false,
            windows_build: 22631,
            is_windows_11: true,
        },
    };
    let rec = recommend_preset(&threadripper_profile);
    assert_eq!(rec.preset_id, "Performance");
}
