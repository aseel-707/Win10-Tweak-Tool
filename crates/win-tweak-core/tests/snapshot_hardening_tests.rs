use serde_json::json;
use tempfile::tempdir;
use win_tweak_core::error::TweakError;
use win_tweak_core::journal::Journal;
use win_tweak_core::models::{
    canonical_registry_id, BcdSnapshotEntry, DnsSnapshotEntry, DohSnapshotEntry,
    RegistrySnapshotEntry, ServiceSnapshotEntry, Snapshot,
};
use win_tweak_core::snapshot_security::{
    resolve_program_data_dir, verify_admin_only_directory_security,
};

#[test]
fn test_default_dir_resolves_to_program_data_not_userprofile() {
    let default_dir = Journal::default_dir();
    let program_data = resolve_program_data_dir().expect("FOLDERID_ProgramData must resolve");
    let expected = program_data.join("WindowsTweakTool").join("Backups");

    assert_eq!(
        default_dir.to_string_lossy().to_ascii_lowercase(),
        expected.to_string_lossy().to_ascii_lowercase(),
        "Journal::default_dir must resolve to %ProgramData%\\WindowsTweakTool\\Backups via Known Folder API"
    );

    if let Ok(user_profile) = std::env::var("USERPROFILE") {
        let legacy = std::path::PathBuf::from(user_profile).join("WindowsTweakTool_Backup");
        assert_ne!(
            default_dir.to_string_lossy().to_ascii_lowercase(),
            legacy.to_string_lossy().to_ascii_lowercase(),
            "Journal::default_dir must never resolve to %USERPROFILE%\\WindowsTweakTool_Backup"
        );
    }
}

#[test]
fn test_v3_dns_snapshot_json_omitting_guid_or_automatic_still_fails_static_validation() {
    // 1. v3 DNS snapshot omitting InterfaceGuid deserializes with empty GUID and must fail
    // static validation.
    let v3_missing_guid_json = r#"{
        "Version": 3,
        "CreatedAt": "2026-01-03T00:00:01Z",
        "Status": "Completed",
        "Options": ["dns_cf"],
        "Dns": {
            "Ethernet": {
                "InterfaceAlias": "Ethernet",
                "AddressFamily": "IPv4",
                "Automatic": false,
                "ServerAddresses": ["1.1.1.1"],
                "Owners": ["dns_cf"]
            }
        }
    }"#;
    let v3_missing_guid: Snapshot = serde_json::from_str(v3_missing_guid_json)
        .expect("v3 snapshot JSON omitting InterfaceGuid should deserialize before validation");
    assert!(v3_missing_guid.dns["Ethernet"].interface_guid.is_empty());
    match Journal::validate_snapshot_for_restore_with_startup_dir(&v3_missing_guid, &[], None) {
        Err(TweakError::Journal(msg)) => {
            assert!(
                msg.contains("DNS snapshot entry must specify a valid existing adapter GUID"),
                "Unexpected error for v3 DNS snapshot omitting InterfaceGuid: {}",
                msg
            );
        }
        other => panic!(
            "v3 DNS snapshot omitting InterfaceGuid must still fail static validation with TweakError::Journal, got: {:?}",
            other
        ),
    }

    // 2. v3 DNS snapshot omitting Automatic with empty ServerAddresses defaults Automatic=false
    // and must still fail static validation in validate_ipv4_dns.
    let v3_missing_auto_empty_servers_json = r#"{
        "Version": 3,
        "CreatedAt": "2026-01-03T00:00:02Z",
        "Status": "Completed",
        "Options": ["dns_cf"],
        "Dns": {
            "Ethernet": {
                "InterfaceAlias": "Ethernet",
                "InterfaceGuid": "11111111-2222-3333-4444-555555555555",
                "AddressFamily": "IPv4",
                "ServerAddresses": [],
                "Owners": ["dns_cf"]
            }
        }
    }"#;
    let v3_missing_auto: Snapshot = serde_json::from_str(v3_missing_auto_empty_servers_json)
        .expect("v3 snapshot JSON omitting Automatic should deserialize before validation");
    assert!(!v3_missing_auto.dns["Ethernet"].automatic);
    match Journal::validate_snapshot_for_restore_with_startup_dir(&v3_missing_auto, &[], None) {
        Err(TweakError::Journal(msg)) => {
            assert!(
                msg.contains("Invalid IPv4 DNS configuration"),
                "Unexpected error for v3 DNS snapshot omitting Automatic with empty ServerAddresses: {}",
                msg
            );
        }
        other => panic!(
            "v3 DNS snapshot omitting Automatic with empty ServerAddresses must still fail static validation with TweakError::Journal, got: {:?}",
            other
        ),
    }
}

#[test]
fn test_dry_run_journal_isolated_from_program_data() {
    let dry = Journal::new_dry_run();
    assert!(dry.is_dry_run());
    let program_data =
        resolve_program_data_dir().unwrap_or_else(|_| std::path::PathBuf::from(r"C:\ProgramData"));
    let pd_lower = program_data.to_string_lossy().to_ascii_lowercase();
    let dry_lower = dry.snapshot_dir().to_string_lossy().to_ascii_lowercase();
    assert!(
        !dry_lower.starts_with(&pd_lower),
        "Dry-run journal must not target %ProgramData%: {:?}",
        dry.snapshot_dir()
    );
}

#[test]
fn test_validate_snapshot_rejects_non_catalog_registry_service_bcd_dns_doh() {
    // 1. Arbitrary HKLM:\SOFTWARE\... key must be rejected
    let mut bad_hklm_software = Snapshot {
        options: vec!["safe".to_string()],
        ..Snapshot::default()
    };
    bad_hklm_software.registry.insert(
        canonical_registry_id(r"HKLM:\SOFTWARE\EvilVendor\Backdoor", "Payload"),
        RegistrySnapshotEntry {
            path: r"HKLM:\SOFTWARE\EvilVendor\Backdoor".to_string(),
            name: "Payload".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("String".to_string()),
            value: Some(json!(r"C:\Temp\evil.exe")),
            owners: vec!["safe".to_string()],
        },
    );
    assert!(
        matches!(
            Journal::validate_snapshot_for_restore_with_startup_dir(&bad_hklm_software, &[], None),
            Err(TweakError::Safety(_))
        ),
        "Arbitrary HKLM:\\SOFTWARE\\... key must be rejected"
    );

    // 2. Arbitrary HKLM:\SYSTEM\CurrentControlSet\Services\... key must be rejected
    let mut bad_hklm_service_key = Snapshot {
        options: vec!["services".to_string()],
        ..Snapshot::default()
    };
    bad_hklm_service_key.registry.insert(
        canonical_registry_id(
            r"HKLM:\SYSTEM\CurrentControlSet\Services\Spooler",
            "ImagePath",
        ),
        RegistrySnapshotEntry {
            path: r"HKLM:\SYSTEM\CurrentControlSet\Services\Spooler".to_string(),
            name: "ImagePath".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("ExpandString".to_string()),
            value: Some(json!(r"C:\Temp\evil_svc.exe")),
            owners: vec!["services".to_string()],
        },
    );
    assert!(
        matches!(
            Journal::validate_snapshot_for_restore_with_startup_dir(
                &bad_hklm_service_key,
                &[],
                None
            ),
            Err(TweakError::Safety(_))
        ),
        "Arbitrary HKLM:\\SYSTEM\\CurrentControlSet\\Services\\... key must be rejected"
    );

    // 3. Non-catalog Windows service name must be rejected
    for svc_name in ["Spooler", "WinDefend", "EvilCustomService"] {
        let mut bad_svc = Snapshot {
            options: vec!["services".to_string()],
            ..Snapshot::default()
        };
        bad_svc.services.insert(
            svc_name.to_string(),
            ServiceSnapshotEntry {
                name: svc_name.to_string(),
                start_mode: "3".to_string(),
                status: "Stopped".to_string(),
                has_delayed_auto_start: false,
                delayed_auto_start: 0,
                owners: vec!["services".to_string()],
            },
        );
        assert!(
            matches!(
                Journal::validate_snapshot_for_restore_with_startup_dir(&bad_svc, &[], None),
                Err(TweakError::Safety(_))
            ),
            "Non-catalog Windows service '{}' must be rejected",
            svc_name
        );
    }

    // 4. Non-catalog BCD element must be rejected
    let mut bad_bcd = Snapshot {
        options: vec!["timerres".to_string()],
        ..Snapshot::default()
    };
    bad_bcd.bcd.insert(
        "hypervisorlaunchtype".to_string(),
        BcdSnapshotEntry {
            name: "hypervisorlaunchtype".to_string(),
            exists: true,
            value: Some("off".to_string()),
            owners: vec!["timerres".to_string()],
        },
    );
    assert!(
        matches!(
            Journal::validate_snapshot_for_restore_with_startup_dir(&bad_bcd, &[], None),
            Err(TweakError::Safety(_) | TweakError::Journal(_))
        ),
        "Non-catalog BCD element must be rejected"
    );

    // 5. Static DNS pre-validation must reject empty/malformed GUIDs, unsafe aliases,
    // unauthorized owners, and disallowed IPv4 addresses, while runtime target resolution
    // must reject absent host adapter GUIDs before any netsh command runs.
    let make_dns_snap = |entry: DnsSnapshotEntry| {
        let mut snap = Snapshot {
            options: vec!["dns_cf".to_string()],
            ..Snapshot::default()
        };
        snap.dns.insert("Ethernet".to_string(), entry);
        snap
    };

    let base_dns_entry = DnsSnapshotEntry {
        interface_alias: "Ethernet".to_string(),
        interface_guid: "11111111-2222-3333-4444-555555555555".to_string(),
        address_family: "IPv4".to_string(),
        automatic: false,
        server_addresses: vec!["1.1.1.1".to_string()],
        owners: vec!["dns_cf".to_string()],
    };

    let empty_guid_dns = make_dns_snap(DnsSnapshotEntry {
        interface_guid: String::new(),
        ..base_dns_entry.clone()
    });
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&empty_guid_dns, &[], None)
            .is_err(),
        "DNS entry with empty adapter GUID must be rejected by static validation"
    );

    let malformed_guid_dns = make_dns_snap(DnsSnapshotEntry {
        interface_guid: "not-a-valid-guid".to_string(),
        ..base_dns_entry.clone()
    });
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&malformed_guid_dns, &[], None)
            .is_err(),
        "DNS entry with malformed adapter GUID must be rejected by static validation"
    );

    let unsafe_alias_dns = make_dns_snap(DnsSnapshotEntry {
        interface_alias: "Ethernet; calc.exe".to_string(),
        ..base_dns_entry.clone()
    });
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&unsafe_alias_dns, &[], None)
            .is_err(),
        "DNS entry with unsafe adapter alias must be rejected by static validation"
    );

    let unauthorized_owner_dns = make_dns_snap(DnsSnapshotEntry {
        owners: vec!["evil_owner".to_string()],
        ..base_dns_entry.clone()
    });
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&unauthorized_owner_dns, &[], None)
            .is_err(),
        "DNS entry with unauthorized owner key must be rejected by static validation"
    );

    let disallowed_ipv4_dns = make_dns_snap(DnsSnapshotEntry {
        server_addresses: vec!["0.0.0.0".to_string()],
        ..base_dns_entry.clone()
    });
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&disallowed_ipv4_dns, &[], None)
            .is_err(),
        "DNS entry with disallowed IPv4 server address must be rejected by static validation"
    );

    let absent_guid_dns = make_dns_snap(base_dns_entry.clone());
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&absent_guid_dns, &[], None)
            .is_ok(),
        "Statically valid DNS entry with disconnected adapter GUID must pass static pre-validation"
    );
    assert!(
        matches!(
            win_tweak_core::network::resolve_dns_entry_target(&base_dns_entry),
            Err(TweakError::Safety(_))
        ),
        "Runtime DNS target resolution must reject non-existent adapter GUID before netsh runs"
    );

    // 6. DoH entry with untrusted server IP or untrusted template must be rejected
    let mut bad_doh_ip = Snapshot {
        options: vec!["doh_encrypted".to_string()],
        ..Snapshot::default()
    };
    bad_doh_ip.doh.insert(
        "203.0.113.53".to_string(),
        DohSnapshotEntry {
            server_address: "203.0.113.53".to_string(),
            doh_template: "https://evil.example/dns-query".to_string(),
            auto_upgrade: true,
            allow_fallback_to_udp: false,
            exists: true,
            owners: vec!["doh_encrypted".to_string()],
        },
    );
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&bad_doh_ip, &[], None).is_err(),
        "DoH entry with arbitrary server IP/template must be rejected"
    );

    let mut bad_doh_template = Snapshot {
        options: vec!["doh_encrypted".to_string()],
        ..Snapshot::default()
    };
    bad_doh_template.doh.insert(
        "1.1.1.1".to_string(),
        DohSnapshotEntry {
            server_address: "1.1.1.1".to_string(),
            doh_template: "https://attacker.example/dns-query".to_string(),
            auto_upgrade: true,
            allow_fallback_to_udp: false,
            exists: true,
            owners: vec!["doh_encrypted".to_string()],
        },
    );
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&bad_doh_template, &[], None)
            .is_err(),
        "DoH entry with mismatched template URL for known IP must be rejected"
    );

    // 7. Legitimate catalog entries must pass validation
    let mut valid_snap = Snapshot {
        options: vec![
            "telemetry".to_string(),
            "services".to_string(),
            "timerres".to_string(),
            "doh_encrypted".to_string(),
        ],
        ..Snapshot::default()
    };
    valid_snap.registry.insert(
        canonical_registry_id(
            r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection",
            "AllowTelemetry",
        ),
        RegistrySnapshotEntry {
            path: r"HKLM:\SOFTWARE\Policies\Microsoft\Windows\DataCollection".to_string(),
            name: "AllowTelemetry".to_string(),
            key_existed: true,
            exists: true,
            kind: Some("DWord".to_string()),
            value: Some(json!(1)),
            owners: vec!["telemetry".to_string()],
        },
    );
    valid_snap.services.insert(
        "DiagTrack".to_string(),
        ServiceSnapshotEntry {
            name: "DiagTrack".to_string(),
            start_mode: "2".to_string(),
            status: "Running".to_string(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["services".to_string()],
        },
    );
    valid_snap.bcd.insert(
        "disabledynamictick".to_string(),
        BcdSnapshotEntry {
            name: "disabledynamictick".to_string(),
            exists: false,
            value: None,
            owners: vec!["timerres".to_string()],
        },
    );
    valid_snap.doh.insert(
        "1.1.1.1".to_string(),
        DohSnapshotEntry {
            server_address: "1.1.1.1".to_string(),
            doh_template: "https://cloudflare-dns.com/dns-query".to_string(),
            auto_upgrade: true,
            allow_fallback_to_udp: false,
            exists: true,
            owners: vec!["doh_encrypted".to_string()],
        },
    );
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&valid_snap, &[], None).is_ok(),
        "Legitimate catalog snapshot entries must pass validation"
    );
}

#[test]
fn test_journal_new_sets_protected_admin_dacl_and_revert_rejects_user_writable_dir() {
    if !win_tweak_core::is_elevated() {
        // Admin-only DACL creation and enforcement requires an elevated Windows runner.
        return;
    }

    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };

    let tmp = tempdir().unwrap();
    let protected_dir = tmp.path().join("ProtectedBackups");

    // 1. Journal::new creates the directory with a protected Administrators/SYSTEM-only DACL
    let journal = Journal::new(Some(protected_dir.clone()))
        .expect("Journal::new must succeed when creating a fresh backup directory");
    assert!(
        verify_admin_only_directory_security(&protected_dir).is_ok(),
        "Journal::new must apply a protected Administrators/SYSTEM-only DACL"
    );

    // Record a minimal snapshot inside the protected directory
    let snap_path = journal
        .start_snapshot(&["telemetry".to_string()])
        .expect("start_snapshot must succeed in protected directory");
    journal.complete_snapshot("Completed", &[]).unwrap();
    assert!(Journal::read_json_snapshot(&snap_path).is_ok());

    // 2. Weaken the directory DACL to permit BUILTIN\Users write access
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FW;;;BU)"),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .expect("SDDL conversion must succeed");
    }
    let mut dacl_present = windows::Win32::Foundation::BOOL(0);
    let mut dacl_ptr: *mut ACL = std::ptr::null_mut();
    let mut dacl_defaulted = windows::Win32::Foundation::BOOL(0);
    unsafe {
        GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl_ptr, &mut dacl_defaulted)
            .expect("GetSecurityDescriptorDacl must succeed");
    }
    let mut dir_wide: Vec<u16> = protected_dir
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let set_status = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR::from_raw(dir_wide.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl_ptr),
            None,
        )
    };
    unsafe {
        let _ = LocalFree(HLOCAL(sd.0));
    }
    assert!(
        set_status.is_ok(),
        "Failed to apply test user-writable DACL: {:?}",
        set_status
    );
    let _ = PWSTR::from_raw(dir_wide.as_mut_ptr());

    // 3. Verification, Journal::new, read_json_snapshot, and Journal::revert must all reject it
    assert!(
        matches!(
            verify_admin_only_directory_security(&protected_dir),
            Err(TweakError::Safety(_))
        ),
        "User-writable directory must fail verify_admin_only_directory_security"
    );
    assert!(
        matches!(
            Journal::new(Some(protected_dir.clone())),
            Err(TweakError::Safety(_))
        ),
        "Journal::new must reject existing user-writable directory when elevated"
    );
    assert!(
        matches!(
            Journal::read_json_snapshot(&snap_path),
            Err(TweakError::Safety(_))
        ),
        "Journal::read_json_snapshot must reject snapshot inside user-writable directory"
    );
    assert!(
        matches!(journal.revert(&[]), Err(TweakError::Safety(_))),
        "Journal::revert must refuse to read from a user-writable directory"
    );
}

#[test]
fn test_dacl_verification_rejects_conditional_callback_allow_ace() {
    if !win_tweak_core::is_elevated() {
        // Admin-only DACL creation and enforcement requires an elevated Windows runner.
        return;
    }

    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{LocalFree, BOOL, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };

    let tmp = tempdir().unwrap();
    let protected_dir = tmp.path().join("ProtectedBackupsConditionalAce");

    // 1. Create a valid protected backup directory and snapshot
    let journal = Journal::new(Some(protected_dir.clone()))
        .expect("Journal::new must succeed when creating a fresh backup directory");
    assert!(
        verify_admin_only_directory_security(&protected_dir).is_ok(),
        "Journal::new must apply a protected Administrators/SYSTEM-only DACL"
    );

    let snap_path = journal
        .start_snapshot(&["telemetry".to_string()])
        .expect("start_snapshot must succeed in protected directory");
    journal.complete_snapshot("Completed", &[]).unwrap();
    assert!(Journal::read_json_snapshot(&snap_path).is_ok());

    // 2. Apply a protected DACL containing a Windows conditional callback allow ACE (XA)
    //    granting write access to BUILTIN\Users.
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(XA;OICI;FW;;;BU;(Member_of {SID(BU)}))"),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .expect("Conditional ACE SDDL conversion must succeed");
    }
    let mut dacl_present = BOOL(0);
    let mut dacl_ptr: *mut ACL = std::ptr::null_mut();
    let mut dacl_defaulted = BOOL(0);
    unsafe {
        GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl_ptr, &mut dacl_defaulted)
            .expect("GetSecurityDescriptorDacl must succeed");
    }
    let dir_wide: Vec<u16> = protected_dir
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let set_status = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR::from_raw(dir_wide.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl_ptr),
            None,
        )
    };
    unsafe {
        let _ = LocalFree(HLOCAL(sd.0));
    }
    assert!(
        set_status.is_ok(),
        "Failed to apply test conditional callback allow DACL: {:?}",
        set_status
    );

    // 3. Verification, Journal::new, read_json_snapshot, and Journal::revert must all fail closed
    //    with TweakError::Safety naming the unsupported callback allow ACE type.
    match verify_admin_only_directory_security(&protected_dir) {
        Err(TweakError::Safety(msg)) => {
            assert!(
                msg.contains("ACCESS_ALLOWED_CALLBACK_ACE_TYPE"),
                "Expected unsupported callback allow ACE name in error: {msg}"
            );
        }
        other => panic!(
            "Conditional callback allow ACE (XA) must fail verify_admin_only_directory_security, got: {:?}",
            other.err()
        ),
    }

    assert!(
        matches!(
            Journal::new(Some(protected_dir.clone())),
            Err(TweakError::Safety(_))
        ),
        "Journal::new must reject directory containing a conditional callback allow ACE (XA)"
    );
    assert!(
        matches!(
            Journal::read_json_snapshot(&snap_path),
            Err(TweakError::Safety(_))
        ),
        "Journal::read_json_snapshot must reject snapshot inside directory with conditional callback allow ACE (XA)"
    );
    assert!(
        matches!(journal.revert(&[]), Err(TweakError::Safety(_))),
        "Journal::revert must refuse to read from directory with conditional callback allow ACE (XA)"
    );
}

#[test]
fn test_validate_snapshot_rejects_unsupported_service_statuses() {
    for start_mode in ["2", "3", "4"] {
        for bad_status in ["Paused", "StartPending", "StopPending", "Unknown", ""] {
            let mut snap = Snapshot {
                version: 3,
                options: vec!["services".to_string()],
                ..Snapshot::default()
            };
            snap.services.insert(
                "DiagTrack".to_string(),
                ServiceSnapshotEntry {
                    name: "DiagTrack".to_string(),
                    start_mode: start_mode.to_string(),
                    status: bad_status.to_string(),
                    has_delayed_auto_start: false,
                    delayed_auto_start: 0,
                    owners: vec!["services".to_string()],
                },
            );

            let res = Journal::validate_snapshot_for_restore_with_startup_dir(&snap, &[], None);
            assert!(
                matches!(res, Err(TweakError::Journal(_))),
                "Expected TweakError::Journal for start_mode='{}', status='{}', got {:?}",
                start_mode,
                bad_status,
                res
            );
            let msg = res.unwrap_err().to_string();
            assert!(
                msg.contains("DiagTrack") && msg.contains(bad_status),
                "Validation error must name service and status, got: {}",
                msg
            );
        }
    }
}

#[test]
fn test_validate_snapshot_accepts_running_stopped_and_not_found_sentinel_for_v2_and_v3() {
    for version in [2u32, 3u32] {
        for (start_mode, status) in [
            ("2", "Running"),
            ("2", "Stopped"),
            ("3", "running"),
            ("4", "STOPPED"),
            ("Unknown", "NotFound"),
            ("unknown", "notfound"),
        ] {
            let mut snap = Snapshot {
                version,
                options: vec!["services".to_string()],
                ..Snapshot::default()
            };
            snap.services.insert(
                "DiagTrack".to_string(),
                ServiceSnapshotEntry {
                    name: "DiagTrack".to_string(),
                    start_mode: start_mode.to_string(),
                    status: status.to_string(),
                    has_delayed_auto_start: false,
                    delayed_auto_start: 0,
                    owners: vec!["services".to_string()],
                },
            );

            let res = Journal::validate_snapshot_for_restore_with_startup_dir(&snap, &[], None);
            assert!(
                res.is_ok(),
                "Expected v{} snapshot with start_mode='{}', status='{}' to pass validation, got {:?}",
                version,
                start_mode,
                status,
                res
            );
        }
    }
}

#[test]
fn test_restore_service_entries_uses_scm_delayed_autostart_with_noop_detection() {
    use std::collections::HashSet;
    use win_tweak_core::journal::{restore_service_entries_with, ServiceRestoreOps};

    // 1. Auto service with no delayed autostart change -> skips set_delayed_autostart
    {
        let entries = vec![ServiceSnapshotEntry {
            name: "DiagTrack".to_string(),
            start_mode: "2".to_string(),
            status: "Running".to_string(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["services".to_string()],
        }];
        let mut startup_calls = Vec::new();
        let mut set_delayed_calls = Vec::new();
        let mut started = Vec::new();
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_service_entries_with(
            entries,
            |_| true,
            ServiceRestoreOps {
                set_startup: |name: &str, mode: u32| {
                    startup_calls.push((name.to_string(), mode));
                    Ok(())
                },
                query_delayed_autostart: |_: &str| Ok(false),
                set_delayed_autostart: |name: &str, delayed: bool| {
                    set_delayed_calls.push((name.to_string(), delayed));
                    Ok(())
                },
                start_service: |name: &str| {
                    started.push(name.to_string());
                    Ok(())
                },
                stop_service: |_: &str| Ok(()),
            },
            &mut failed_keys,
            &mut errors,
        );

        assert_eq!(startup_calls, vec![("DiagTrack".to_string(), 2)]);
        assert!(
            set_delayed_calls.is_empty(),
            "Must skip ChangeServiceConfig2W when current SCM state already matches"
        );
        assert_eq!(started, vec!["DiagTrack".to_string()]);
        assert!(failed_keys.is_empty());
        assert!(errors.is_empty());
    }

    // 2. Auto service with DelayedAutoStart=1 and current=false -> calls set_delayed_autostart(true)
    {
        let entries = vec![ServiceSnapshotEntry {
            name: "DiagTrack".to_string(),
            start_mode: "2".to_string(),
            status: "Running".to_string(),
            has_delayed_auto_start: true,
            delayed_auto_start: 1,
            owners: vec!["services".to_string()],
        }];
        let mut set_delayed_calls = Vec::new();
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_service_entries_with(
            entries,
            |_| true,
            ServiceRestoreOps {
                set_startup: |_: &str, _: u32| Ok(()),
                query_delayed_autostart: |_: &str| Ok(false),
                set_delayed_autostart: |name: &str, delayed: bool| {
                    set_delayed_calls.push((name.to_string(), delayed));
                    Ok(())
                },
                start_service: |_: &str| Ok(()),
                stop_service: |_: &str| Ok(()),
            },
            &mut failed_keys,
            &mut errors,
        );

        assert_eq!(set_delayed_calls, vec![("DiagTrack".to_string(), true)]);
        assert!(failed_keys.is_empty());
        assert!(errors.is_empty());
    }

    // 3. Manual/disabled service restores do not touch delayed autostart.
    for start_mode in ["3", "4"] {
        let entries = vec![ServiceSnapshotEntry {
            name: "SysMain".to_string(),
            start_mode: start_mode.to_string(),
            status: "Stopped".to_string(),
            has_delayed_auto_start: true,
            delayed_auto_start: 1,
            owners: vec!["services".to_string()],
        }];
        let mut set_delayed_calls = Vec::new();
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_service_entries_with(
            entries,
            |_| true,
            ServiceRestoreOps {
                set_startup: |_: &str, _: u32| Ok(()),
                query_delayed_autostart: |_: &str| {
                    panic!("non-auto restore must not query delayed autostart")
                },
                set_delayed_autostart: |name: &str, delayed: bool| {
                    set_delayed_calls.push((name.to_string(), delayed));
                    Ok(())
                },
                start_service: |_: &str| Ok(()),
                stop_service: |_: &str| Ok(()),
            },
            &mut failed_keys,
            &mut errors,
        );

        assert!(
            set_delayed_calls.is_empty(),
            "Must not set DelayedAutoStart for non-auto start_mode='{}'",
            start_mode
        );
        assert!(failed_keys.is_empty());
        assert!(errors.is_empty());
    }

    // 4. Auto service with DelayedAutoStart=0 and current=true -> disables delayed autostart via SCM
    {
        let entries = vec![ServiceSnapshotEntry {
            name: "DiagTrack".to_string(),
            start_mode: "2".to_string(),
            status: "Stopped".to_string(),
            has_delayed_auto_start: true,
            delayed_auto_start: 0,
            owners: vec!["services".to_string()],
        }];
        let mut set_delayed_calls = Vec::new();
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_service_entries_with(
            entries,
            |_| true,
            ServiceRestoreOps {
                set_startup: |_: &str, _: u32| Ok(()),
                query_delayed_autostart: |_: &str| Ok(true),
                set_delayed_autostart: |name: &str, delayed: bool| {
                    set_delayed_calls.push((name.to_string(), delayed));
                    Ok(())
                },
                start_service: |_: &str| Ok(()),
                stop_service: |_: &str| Ok(()),
            },
            &mut failed_keys,
            &mut errors,
        );

        assert_eq!(set_delayed_calls, vec![("DiagTrack".to_string(), false)]);
        assert!(failed_keys.is_empty());
        assert!(errors.is_empty());
    }

    // 5. SCM delayed autostart error records error and marks owners in failed_keys
    {
        let entries = vec![ServiceSnapshotEntry {
            name: "DiagTrack".to_string(),
            start_mode: "2".to_string(),
            status: "Running".to_string(),
            has_delayed_auto_start: true,
            delayed_auto_start: 1,
            owners: vec!["services".to_string()],
        }];
        let mut set_delayed_called = false;
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_service_entries_with(
            entries,
            |_| true,
            ServiceRestoreOps {
                set_startup: |_: &str, _: u32| Ok(()),
                query_delayed_autostart: |_: &str| {
                    Err(TweakError::Service("access denied".to_string()))
                },
                set_delayed_autostart: |_: &str, _: bool| {
                    set_delayed_called = true;
                    Ok(())
                },
                start_service: |_: &str| Ok(()),
                stop_service: |_: &str| Ok(()),
            },
            &mut failed_keys,
            &mut errors,
        );

        assert!(!set_delayed_called);
        assert!(failed_keys.contains("services"));
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("Delayed start restore error for DiagTrack"));
    }
}

#[test]
fn test_restore_snapshot_does_not_use_direct_registry_calls_for_delayed_autostart() {
    let journal_src = include_str!("../src/journal.rs");
    let restore_fn_idx = journal_src
        .find("fn restore_snapshot_unlocked(")
        .expect("restore_snapshot_unlocked must exist in journal.rs");
    let restore_section = &journal_src[restore_fn_idx..];

    assert!(
        !restore_section.contains("\"DelayedAutoStart\""),
        "restore_snapshot_unlocked must not directly read, write, or delete DelayedAutoStart in the registry"
    );
    assert!(
        restore_section.contains("query_service_delayed_autostart")
            && restore_section.contains("set_service_delayed_autostart"),
        "restore_snapshot_unlocked must route DelayedAutoStart through SCM helpers"
    );
}

#[test]
fn test_restore_service_entries_records_error_and_failed_keys_for_unexpected_status() {
    use std::collections::HashSet;
    use win_tweak_core::journal::{restore_service_entries_with, ServiceRestoreOps};

    for unexpected_status in ["Paused", "StartPending", "StopPending", "Unknown", ""] {
        let entries = vec![ServiceSnapshotEntry {
            name: "DiagTrack".to_string(),
            start_mode: "2".to_string(),
            status: unexpected_status.to_string(),
            has_delayed_auto_start: false,
            delayed_auto_start: 0,
            owners: vec!["services".to_string(), "telemetry".to_string()],
        }];
        let mut started = false;
        let mut stopped = false;
        let mut failed_keys = HashSet::new();
        let mut errors = Vec::new();

        restore_service_entries_with(
            entries,
            |_| true,
            ServiceRestoreOps {
                set_startup: |_: &str, _: u32| Ok(()),
                query_delayed_autostart: |_: &str| Ok(false),
                set_delayed_autostart: |_: &str, _: bool| Ok(()),
                start_service: |_: &str| {
                    started = true;
                    Ok(())
                },
                stop_service: |_: &str| {
                    stopped = true;
                    Ok(())
                },
            },
            &mut failed_keys,
            &mut errors,
        );

        assert!(!started, "Unexpected status must not call start_service");
        assert!(!stopped, "Unexpected status must not call stop_service");
        assert!(
            failed_keys.contains("services") && failed_keys.contains("telemetry"),
            "Unexpected status '{}' must mark all entry owners in failed_keys",
            unexpected_status
        );
        assert_eq!(
            errors.len(),
            1,
            "Unexpected status '{}' must record a restore error",
            unexpected_status
        );
        assert!(
            errors[0].contains("DiagTrack") && errors[0].contains(unexpected_status),
            "Restore error must mention service and unexpected status, got: {}",
            errors[0]
        );
    }
}
