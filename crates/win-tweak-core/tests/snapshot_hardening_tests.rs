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

    // 5. DNS entry with missing or non-existent adapter GUID must be rejected
    let mut bad_dns = Snapshot {
        options: vec!["dns_cf".to_string()],
        ..Snapshot::default()
    };
    bad_dns.dns.insert(
        "Ethernet".to_string(),
        DnsSnapshotEntry {
            interface_alias: "Ethernet".to_string(),
            interface_guid: "11111111-2222-3333-4444-555555555555".to_string(),
            address_family: "IPv4".to_string(),
            automatic: false,
            server_addresses: vec!["1.1.1.1".to_string()],
            owners: vec!["dns_cf".to_string()],
        },
    );
    assert!(
        Journal::validate_snapshot_for_restore_with_startup_dir(&bad_dns, &[], None).is_err(),
        "DNS entry with non-existent adapter GUID must be rejected"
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
