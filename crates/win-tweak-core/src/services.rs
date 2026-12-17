use crate::error::{Result, TweakError};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::BOOL;
use windows::Win32::System::Services::*;

pub fn is_win32_error_code(code: i32, win32_err: u32) -> bool {
    let raw = code as u32;
    raw == win32_err || raw == (0x8007_0000 | (win32_err & 0xFFFF))
}

pub struct ScHandle(SC_HANDLE);

impl ScHandle {
    pub fn new(handle: SC_HANDLE) -> Self {
        Self(handle)
    }

    pub fn raw(&self) -> SC_HANDLE {
        self.0
    }
}

impl Drop for ScHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseServiceHandle(self.0);
            }
        }
    }
}

pub(crate) fn service_was_running(name: &str, state: &str) -> Result<bool> {
    match state {
        "Running" => Ok(true),
        "Stopped" => Ok(false),
        _ => Err(TweakError::Service(format!(
            "Cannot safely change {name} while its state is {state}"
        ))),
    }
}

fn wait_for_state(
    handle: SC_HANDLE,
    name: &str,
    expected: SERVICE_STATUS_CURRENT_STATE,
    pending: SERVICE_STATUS_CURRENT_STATE,
) -> Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let mut status = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(handle, &mut status) }
            .map_err(|e| TweakError::Service(format!("Querying {name}: {e}")))?;
        if status.dwCurrentState == expected {
            return Ok(());
        }
        if status.dwCurrentState != pending || std::time::Instant::now() >= deadline {
            return Err(TweakError::Service(format!(
                "{name} did not reach state {} (current {}, Windows error {})",
                expected.0, status.dwCurrentState.0, status.dwWin32ExitCode
            )));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

pub(crate) fn validate_service_write_target(name: &str) -> Result<()> {
    if !crate::is_valid_service_name(name) {
        return Err(TweakError::Safety(format!(
            "Invalid Windows service name: '{}'",
            name
        )));
    }
    if !crate::allowlist::is_allowed_service_name(name) {
        return Err(TweakError::Safety(format!(
            "Invalid or prohibited Windows service name: '{}'",
            name
        )));
    }
    Ok(())
}

/// Validates `name` and opens it with `access`. Returns (SCM, service) handles; keep both alive.
fn open_service(name: &str, access: u32) -> Result<(ScHandle, ScHandle)> {
    if !crate::is_valid_service_name(name) {
        return Err(TweakError::Safety(format!(
            "Invalid Windows service name: '{}'",
            name
        )));
    }
    let raw_sc = unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }
        .map_err(|e| TweakError::Service(format!("Failed to open SCManager: {}", e)))?;
    let sc_guard = ScHandle::new(raw_sc);

    let wide_name: Vec<u16> = OsStr::new(name).encode_wide().chain(Some(0)).collect();
    let raw_svc = unsafe { OpenServiceW(sc_guard.raw(), PCWSTR(wide_name.as_ptr()), access) }
        .map_err(|e| TweakError::Service(format!("Failed to open service {}: {}", name, e)))?;
    Ok((sc_guard, ScHandle::new(raw_svc)))
}

fn classify_scm_access_denied(name: &str, action: &str) -> TweakError {
    let reg_path = format!("HKLM:\\SYSTEM\\CurrentControlSet\\Services\\{name}");
    let cause =
        crate::registry::classify_write_block(&reg_path, Some(5), false, crate::is_elevated());
    TweakError::WriteBlocked {
        cause,
        target: format!("Service\\{name}"),
        detail: format!(
            "Access denied {action} service {name} ({})",
            cause.description_en()
        ),
    }
}

fn map_open_service_access_denied(name: &str, action: &str, err: TweakError) -> TweakError {
    let msg = err.to_string();
    if msg.contains("0x80070005") || msg.to_ascii_lowercase().contains("access is denied") {
        classify_scm_access_denied(name, action)
    } else {
        err
    }
}

enum StartReadback {
    Verified,
    Mismatch(u64),
    Unavailable(String),
}

fn verify_service_start_readback(
    readback: Result<Option<(String, serde_json::Value)>>,
    expected: u32,
) -> StartReadback {
    match readback {
        Ok(Some((kind, value))) if kind == "DWord" => match value.as_u64() {
            Some(actual) if actual == u64::from(expected) => StartReadback::Verified,
            Some(actual) => StartReadback::Mismatch(actual),
            None => StartReadback::Unavailable("Start is not an unsigned value".to_string()),
        },
        Ok(Some((kind, _))) => {
            StartReadback::Unavailable(format!("Start has type {kind}, expected DWord"))
        }
        Ok(None) => StartReadback::Unavailable("Start is missing".to_string()),
        Err(error) => StartReadback::Unavailable(format!("could not read Start: {error}")),
    }
}

pub struct ServiceManager {
    pub handle: ScHandle,
}

impl ServiceManager {
    pub fn open() -> Result<Self> {
        let raw_handle = unsafe {
            OpenSCManagerW(
                PCWSTR::null(),
                PCWSTR::null(),
                SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE,
            )
        }
        .map_err(|e| TweakError::Service(format!("Failed to open SCManager: {}", e)))?;

        Ok(Self {
            handle: ScHandle::new(raw_handle),
        })
    }

    pub fn set_service_startup(
        name: &str,
        startup_type: u32, // SERVICE_AUTO_START (2), SERVICE_DEMAND_START (3), SERVICE_DISABLED (4)
    ) -> Result<()> {
        validate_service_write_target(name)?;
        if !matches!(startup_type, 2..=4) {
            return Err(TweakError::Safety(format!(
                "Invalid service startup type {} for '{}' (expected 2=Auto, 3=Manual, or 4=Disabled)",
                startup_type, name
            )));
        }
        let reg_path = format!("HKLM:\\SYSTEM\\CurrentControlSet\\Services\\{name}");
        let (_scm, svc_guard) = open_service(name, SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS)
            .map_err(|e| {
                let msg = e.to_string();
                if msg.contains("0x80070005")
                    || msg.to_ascii_lowercase().contains("access is denied")
                {
                    let cause = crate::registry::classify_write_block(
                        &reg_path,
                        Some(5),
                        false,
                        crate::is_elevated(),
                    );
                    TweakError::WriteBlocked {
                        cause,
                        target: format!("Service\\{name}"),
                        detail: format!(
                            "Access denied changing service {} ({})",
                            name,
                            cause.description_en()
                        ),
                    }
                } else {
                    e
                }
            })?;

        let res = unsafe {
            ChangeServiceConfigW(
                svc_guard.raw(),
                ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                SERVICE_START_TYPE(startup_type),
                SERVICE_ERROR(SERVICE_NO_CHANGE),
                PCWSTR::null(),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            )
        };

        if let Err(e) = res {
            if is_win32_error_code(e.code().0, 5) {
                let cause = crate::registry::classify_write_block(
                    &reg_path,
                    Some(5),
                    false,
                    crate::is_elevated(),
                );
                return Err(TweakError::WriteBlocked {
                    cause,
                    target: format!("Service\\{name}"),
                    detail: format!(
                        "Access denied configuring service {} ({})",
                        name,
                        cause.description_en()
                    ),
                });
            }
            return Err(TweakError::Service(format!(
                "Failed to change config for {}: {}",
                name, e
            )));
        }

        // A successful SCM call is not proof of the persisted startup type.
        match verify_service_start_readback(
            crate::registry::reg_get_raw(&reg_path, "Start"),
            startup_type,
        ) {
            StartReadback::Verified => Ok(()),
            StartReadback::Mismatch(actual) => {
                let cause = crate::registry::classify_write_block(
                    &reg_path,
                    None,
                    true,
                    crate::is_elevated(),
                );
                Err(TweakError::WriteBlocked {
                    cause,
                    target: format!("Service\\{name}\\Start"),
                    detail: format!(
                        "Service {name} startup did not persist (expected {startup_type}, read back {actual}; {})",
                        cause.description_en()
                    ),
                })
            }
            StartReadback::Unavailable(detail) => Err(TweakError::Service(format!(
                "Could not verify startup configuration for {name}: {detail}"
            ))),
        }
    }

    pub fn query_service_delayed_autostart(name: &str) -> Result<bool> {
        let (_scm, svc_guard) = open_service(name, SERVICE_QUERY_CONFIG).map_err(|e| {
            map_open_service_access_denied(name, "querying delayed autostart for", e)
        })?;

        let info_size = std::mem::size_of::<SERVICE_DELAYED_AUTO_START_INFO>();
        let mut buf = vec![0u8; info_size];
        let mut bytes_needed: u32 = 0;

        let mut res = unsafe {
            QueryServiceConfig2W(
                svc_guard.raw(),
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some(&mut buf),
                &mut bytes_needed,
            )
        };

        if let Err(ref e) = res {
            if is_win32_error_code(e.code().0, 122) && (bytes_needed as usize) > buf.len() {
                buf.resize(bytes_needed as usize, 0);
                res = unsafe {
                    QueryServiceConfig2W(
                        svc_guard.raw(),
                        SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                        Some(&mut buf),
                        &mut bytes_needed,
                    )
                };
            }
        }

        if let Err(e) = res {
            if is_win32_error_code(e.code().0, 5) {
                return Err(classify_scm_access_denied(
                    name,
                    "querying delayed autostart for",
                ));
            }
            return Err(TweakError::Service(format!(
                "Failed to query delayed autostart for {}: {}",
                name, e
            )));
        }

        // bytes_needed is meaningful only on ERROR_INSUFFICIENT_BUFFER.
        let info = unsafe {
            std::ptr::read_unaligned(buf.as_ptr().cast::<SERVICE_DELAYED_AUTO_START_INFO>())
        };
        Ok(info.fDelayedAutostart.as_bool())
    }

    pub fn set_service_delayed_autostart(name: &str, delayed: bool) -> Result<()> {
        validate_service_write_target(name)?;
        let (_scm, svc_guard) = open_service(name, SERVICE_CHANGE_CONFIG).map_err(|e| {
            map_open_service_access_denied(name, "changing delayed autostart for", e)
        })?;

        let info = SERVICE_DELAYED_AUTO_START_INFO {
            fDelayedAutostart: BOOL::from(delayed),
        };
        let res = unsafe {
            ChangeServiceConfig2W(
                svc_guard.raw(),
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some((&info as *const SERVICE_DELAYED_AUTO_START_INFO).cast::<std::ffi::c_void>()),
            )
        };

        if let Err(e) = res {
            if is_win32_error_code(e.code().0, 5) {
                return Err(classify_scm_access_denied(
                    name,
                    "configuring delayed autostart for",
                ));
            }
            return Err(TweakError::Service(format!(
                "Failed to change delayed autostart config for {}: {}",
                name, e
            )));
        }

        Ok(())
    }

    pub fn query_service_status(name: &str) -> Result<String> {
        let (_scm, svc_guard) = open_service(name, SERVICE_QUERY_STATUS)?;

        let mut status = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(svc_guard.raw(), &mut status) }.map_err(|e| {
            TweakError::Service(format!("Failed to query status for {}: {}", name, e))
        })?;

        let status_str = match status.dwCurrentState {
            SERVICE_RUNNING => "Running",
            SERVICE_STOPPED => "Stopped",
            SERVICE_START_PENDING => "StartPending",
            SERVICE_STOP_PENDING => "StopPending",
            SERVICE_PAUSED => "Paused",
            _ => "Unknown",
        };
        Ok(status_str.to_string())
    }

    pub fn start_service(name: &str) -> Result<()> {
        let (_scm, svc_guard) = open_service(name, SERVICE_START | SERVICE_QUERY_STATUS)?;

        let res = unsafe { StartServiceW(svc_guard.raw(), None) };
        if let Err(e) = res {
            if !is_win32_error_code(e.code().0, 1056) {
                return Err(TweakError::Service(format!(
                    "Failed to start service {}: {}",
                    name, e
                )));
            }
        }
        wait_for_state(
            svc_guard.raw(),
            name,
            SERVICE_RUNNING,
            SERVICE_START_PENDING,
        )
    }

    pub fn stop_service(name: &str) -> Result<()> {
        let (_scm, svc_guard) = open_service(name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;

        let mut status = SERVICE_STATUS::default();
        let res = unsafe { ControlService(svc_guard.raw(), SERVICE_CONTROL_STOP, &mut status) };
        if let Err(e) = res {
            if !is_win32_error_code(e.code().0, 1062) {
                return Err(TweakError::Service(format!(
                    "Failed to stop service {}: {}",
                    name, e
                )));
            }
        }

        wait_for_state(svc_guard.raw(), name, SERVICE_STOPPED, SERVICE_STOP_PENDING)
    }
}

pub fn query_service_delayed_autostart(name: &str) -> Result<bool> {
    ServiceManager::query_service_delayed_autostart(name)
}

pub fn set_service_delayed_autostart(name: &str, delayed: bool) -> Result<()> {
    ServiceManager::set_service_delayed_autostart(name, delayed)
}

pub fn query_service_status(name: &str) -> Result<String> {
    ServiceManager::query_service_status(name)
}

pub fn start_service(name: &str) -> Result<()> {
    ServiceManager::start_service(name)
}

pub fn stop_service(name: &str) -> Result<()> {
    ServiceManager::stop_service(name)
}

#[cfg(test)]
mod tests {
    use super::{
        is_win32_error_code, open_service, validate_service_write_target,
        verify_service_start_readback, ServiceManager, StartReadback,
    };
    use crate::allowlist::ALLOWED_SERVICE_NAMES;
    use crate::error::TweakError;

    #[test]
    fn test_open_service_rejects_invalid_name_before_scm() {
        for bad in ["", "a\\b", "a/b", "a\0b", "a\nb"] {
            assert!(matches!(open_service(bad, 0), Err(TweakError::Safety(_))));
        }
    }

    #[test]
    fn test_set_service_startup_rejects_non_allowlisted_services_before_scm() {
        for blocked in [
            "WinDefend",
            "EventLog",
            "LanmanServer",
            "wuauserv",
            "Spooler",
        ] {
            assert!(
                matches!(
                    ServiceManager::set_service_startup(blocked, 4),
                    Err(TweakError::Safety(_))
                ),
                "Expected TweakError::Safety for non-allowlisted service '{blocked}'"
            );
        }
    }

    #[test]
    fn test_set_service_delayed_autostart_rejects_non_allowlisted_services_before_scm() {
        for blocked in [
            "WinDefend",
            "EventLog",
            "LanmanServer",
            "wuauserv",
            "Spooler",
        ] {
            assert!(
                matches!(
                    ServiceManager::set_service_delayed_autostart(blocked, true),
                    Err(TweakError::Safety(_))
                ),
                "Expected TweakError::Safety for non-allowlisted service '{blocked}'"
            );
        }
    }

    #[test]
    fn test_validate_service_write_target_accepts_all_allowlisted_case_insensitively() {
        for &svc in ALLOWED_SERVICE_NAMES {
            assert!(validate_service_write_target(svc).is_ok());
            assert!(validate_service_write_target(&svc.to_ascii_lowercase()).is_ok());
            assert!(validate_service_write_target(&svc.to_ascii_uppercase()).is_ok());
        }
    }

    #[test]
    fn test_service_start_readback_requires_exact_dword() {
        let read = |kind: &str, value: u64| Ok(Some((kind.to_string(), serde_json::json!(value))));
        assert!(matches!(
            verify_service_start_readback(read("DWord", 2), 2),
            StartReadback::Verified
        ));
        for wrong in [3, u64::from(u32::MAX) + 3] {
            assert!(matches!(
                verify_service_start_readback(read("DWord", wrong), 2),
                StartReadback::Mismatch(actual) if actual == wrong
            ));
        }
        for unavailable in [
            read("QWord", 2),
            Ok(None),
            Err(TweakError::Registry("invalid DWord length".to_string())),
        ] {
            assert!(matches!(
                verify_service_start_readback(unavailable, 2),
                StartReadback::Unavailable(_)
            ));
        }
    }

    #[test]
    fn test_is_win32_error_code_matches_raw_and_hresult() {
        assert!(is_win32_error_code(1056, 1056));
        assert!(is_win32_error_code(0x8007_0420_u32 as i32, 1056));
        assert!(is_win32_error_code(1062, 1062));
        assert!(is_win32_error_code(0x8007_0426_u32 as i32, 1062));
        assert!(is_win32_error_code(1060, 1060));
        assert!(is_win32_error_code(0x8007_0424_u32 as i32, 1060));

        assert!(!is_win32_error_code(5, 1062));
        assert!(!is_win32_error_code(0x8007_0005_u32 as i32, 1062));
    }
}
