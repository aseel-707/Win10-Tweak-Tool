use crate::error::{Result, TweakError};
use crate::is_elevated;
use serde::{Deserialize, Serialize};
use std::process::Command;

/// Represents the distinct outcome of a System Restore Point operation
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RestorePointResult {
    /// Restore point created successfully
    Created,
    /// System Restore or System Protection is disabled on this machine
    SkippedDisabled,
    /// Windows 24-hour creation frequency limit was reached (a point was created recently)
    Throttled,
    /// Restore point creation failed due to system error, service failure, or error
    Failed,
}

impl RestorePointResult {
    pub fn is_success(&self) -> bool {
        matches!(self, Self::Created)
    }

    pub fn message_en(&self) -> &'static str {
        match self {
            Self::Created => "Windows System Restore Point created successfully.",
            Self::SkippedDisabled => "System Restore Point skipped: System Protection is disabled on this system.",
            Self::Throttled => "System Restore Point throttled: A restore point was already created within the Windows frequency limit.",
            Self::Failed => "Failed to create Windows System Restore Point.",
        }
    }

    pub fn message_ar(&self) -> &'static str {
        match self {
            Self::Created => "تم إنشاء نقطة استعادة النظام بنجاح.",
            Self::SkippedDisabled => "تم تخطي نقطة الاستعادة: حماية النظام معطلة على هذا الجهاز.",
            Self::Throttled => "تم تخطي نقطة الاستعادة: تم إنشاء نقطة استعادة مسبقاً ضمن مهلة التكرار المحددة لويندوز.",
            Self::Failed => "فشل إنشاء نقطة استعادة النظام في ويندوز.",
        }
    }
}

/// Abstract backend interface for restore point checks and creation
trait RestorePointBackend {
    fn is_disabled(&self) -> bool;
    fn create_checkpoint(
        &self,
        description: &str,
    ) -> std::result::Result<RestorePointResult, String>;
}

/// Real Windows implementation using PowerShell Checkpoint-Computer
struct WindowsRestorePointBackend;

impl RestorePointBackend for WindowsRestorePointBackend {
    fn is_disabled(&self) -> bool {
        // Check registry for DisableSR
        if let Ok(Some((_, val))) = crate::registry::reg_get_raw(
            "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SystemRestore",
            "DisableSR",
        ) {
            if let Some(n) = val.as_u64() {
                if n != 0 {
                    return true;
                }
            }
        }

        if let Ok(Some((_, val))) = crate::registry::reg_get_raw(
            "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows NT\\SystemRestore",
            "DisableSR",
        ) {
            if let Some(n) = val.as_u64() {
                if n != 0 {
                    return true;
                }
            }
        }

        false
    }

    fn create_checkpoint(
        &self,
        description: &str,
    ) -> std::result::Result<RestorePointResult, String> {
        // Execute Checkpoint-Computer passing description via env var (zero string interpolation)
        let ps_script = "& { try { Checkpoint-Computer -Description $env:WTT_RP_DESC -RestorePointType 'MODIFY_SETTINGS' -ErrorAction Stop; 'STATUS:CREATED' } catch { $hr = [int]$_.Exception.HResult; $id = [string]$_.FullyQualifiedErrorId; $msg = [string]$_.Exception.Message; \"STATUS:FAILED:$hr:$id:$msg\" } }";

        let ps_exe = crate::get_system32_exe("powershell.exe")
            .map_err(|e| format!("PowerShell executable not found: {}", e))?;

        let output = Command::new(ps_exe)
            .env("WTT_RP_DESC", description)
            .args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
            .output()
            .map_err(|e| format!("Failed to execute powershell Checkpoint-Computer: {}", e))?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        if stdout.contains("STATUS:CREATED") {
            return Ok(RestorePointResult::Created);
        }

        let combined = format!("{} {}", stdout, stderr).to_lowercase();

        // Check for Windows 24h throttling limit (-2147216616 = 0x80042318, or frequency identifiers)
        if combined.contains("-2147216616")
            || combined.contains("80042318")
            || combined.contains("systemrestorepointcreationfrequency")
            || combined.contains("24 hours")
            || combined.contains("24-hour")
            || combined.contains("frequency")
        {
            Ok(RestorePointResult::Throttled)
        } else if combined.contains("-2147023838")
            || combined.contains("1058")
            || combined.contains("systemprotectiondisabled")
            || combined.contains("system protection is disabled")
            || combined.contains("system restore is disabled")
        {
            Ok(RestorePointResult::SkippedDisabled)
        } else {
            Ok(RestorePointResult::Failed)
        }
    }
}

/// Requests a restore point without changing System Protection or restore frequency.
pub fn create_system_restore_point(description: &str) -> Result<RestorePointResult> {
    create_with_backend(&WindowsRestorePointBackend, is_elevated(), description)
}

fn create_with_backend(
    backend: &impl RestorePointBackend,
    elevated: bool,
    description: &str,
) -> Result<RestorePointResult> {
    if !elevated {
        return Err(TweakError::AccessDenied);
    }
    if !crate::is_valid_powershell_safe_str(description) {
        return Err(TweakError::Safety(
            "Restore point description contains invalid or unsafe characters".to_string(),
        ));
    }
    if backend.is_disabled() {
        return Ok(RestorePointResult::SkippedDisabled);
    }
    backend
        .create_checkpoint(description)
        .map_err(TweakError::RestorePoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockBackend {
        enabled: bool,
        result: RestorePointResult,
    }

    impl RestorePointBackend for MockBackend {
        fn is_disabled(&self) -> bool {
            !self.enabled
        }

        fn create_checkpoint(
            &self,
            _desc: &str,
        ) -> std::result::Result<RestorePointResult, String> {
            Ok(self.result)
        }
    }

    #[test]
    fn test_restore_point_created_status() {
        let backend = MockBackend {
            enabled: true,
            result: RestorePointResult::Created,
        };
        let res = create_with_backend(&backend, true, "Test Pre-Optimization");
        assert!(res.is_ok());
        assert_eq!(res.unwrap(), RestorePointResult::Created);
    }

    #[test]
    fn test_restore_point_disabled_status() {
        let backend = MockBackend {
            enabled: false,
            result: RestorePointResult::Created,
        };
        let res = create_with_backend(&backend, true, "Test Pre-Optimization");
        assert!(res.is_ok());
        assert_eq!(res.unwrap(), RestorePointResult::SkippedDisabled);
    }

    #[test]
    fn test_restore_point_throttled_status() {
        let backend = MockBackend {
            enabled: true,
            result: RestorePointResult::Throttled,
        };
        let res = create_with_backend(&backend, true, "Test Pre-Optimization");
        assert!(res.is_ok());
        assert_eq!(res.unwrap(), RestorePointResult::Throttled);
    }

    #[test]
    fn test_restore_point_failed_status() {
        let backend = MockBackend {
            enabled: true,
            result: RestorePointResult::Failed,
        };
        let res = create_with_backend(&backend, true, "Test Pre-Optimization");
        assert!(res.is_ok());
        assert_eq!(res.unwrap(), RestorePointResult::Failed);
    }

    #[test]
    fn test_restore_point_non_elevated() {
        let backend = MockBackend {
            enabled: true,
            result: RestorePointResult::Created,
        };
        let res = create_with_backend(&backend, false, "Test Pre-Optimization");
        assert!(matches!(res, Err(TweakError::AccessDenied)));
    }
}
