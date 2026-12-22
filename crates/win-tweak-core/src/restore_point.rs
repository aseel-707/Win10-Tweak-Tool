use crate::error::{Result, TweakError};
use crate::is_elevated;
use serde::{Deserialize, Serialize};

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

/// PowerShell script invoking Checkpoint-Computer without interpolating description.
/// Captures non-terminating warnings (such as the 24-hour throttle) via `-WarningVariable`
/// and emits `STATUS:WARN:<warnings>` instead of `STATUS:CREATED` when any warning occurs.
const CHECKPOINT_PS_SCRIPT: &str = "& { try { $rpWarn = @(); Checkpoint-Computer -Description $env:WTT_RP_DESC -RestorePointType 'MODIFY_SETTINGS' -ErrorAction Stop -WarningVariable rpWarn -WarningAction SilentlyContinue; if ($rpWarn.Count -gt 0) { $w = ($rpWarn | ForEach-Object { $_.ToString() }) -join ' '; \"STATUS:WARN:$w\" } else { 'STATUS:CREATED' } } catch { $hr = [int]$_.Exception.HResult; $id = [string]$_.FullyQualifiedErrorId; $msg = [string]$_.Exception.Message; ('STATUS:FAILED:{0}:{1}:{2}' -f $hr, $id, $msg) } }";

fn has_disabled_indicator(text_lower: &str) -> bool {
    text_lower.contains("-2147023838")
        || text_lower.contains("1058")
        || text_lower.contains("systemprotectiondisabled")
        || text_lower.contains("system protection is disabled")
        || text_lower.contains("system restore is disabled")
}

fn has_throttle_indicator(text_lower: &str) -> bool {
    text_lower.contains("systemrestorepointcreationfrequency")
        || text_lower.contains("1440")
        || text_lower.contains("24 hours")
        || text_lower.contains("24-hour")
        || text_lower.contains("24 ساعة")
        || text_lower.contains("already been created recently")
        || text_lower.contains("vor kurzem bereits ein punkt erstellt")
        || text_lower.contains("frequency limit reached")
}

/// Pure classifier for `Checkpoint-Computer` stdout/stderr output.
///
/// Evaluates failure, disabled, warning, and throttling indicators before accepting
/// `STATUS:CREATED`, so non-terminating warnings (including localized non-English
/// Windows throttling warnings) are never misreported as `Created`.
fn parse_checkpoint_output(stdout: &str, stderr: &str) -> RestorePointResult {
    let combined = format!("{} {}", stdout, stderr).to_lowercase();
    let is_disabled = has_disabled_indicator(&combined);
    let is_throttled = has_throttle_indicator(&combined);
    let has_failed = stdout.contains("STATUS:FAILED:");
    let has_warn = stdout.contains("STATUS:WARN:") || combined.contains("warning:");

    if has_failed {
        if is_disabled {
            return RestorePointResult::SkippedDisabled;
        }
        if is_throttled {
            return RestorePointResult::Throttled;
        }
        return RestorePointResult::Failed;
    }

    if is_disabled {
        return RestorePointResult::SkippedDisabled;
    }

    if is_throttled {
        return RestorePointResult::Throttled;
    }

    // Only a known throttle can proceed without a fresh checkpoint. Unknown
    // warnings must not tell the GUI that a usable recent checkpoint exists.
    if has_warn || !stderr.trim().is_empty() {
        return RestorePointResult::Failed;
    }

    if stdout.trim() == "STATUS:CREATED" {
        return RestorePointResult::Created;
    }

    RestorePointResult::Failed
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
        let mut cmd = crate::system32_command("powershell.exe")
            .map_err(|e| format!("PowerShell executable not found: {}", e))?;

        let output = cmd
            .env("WTT_RP_DESC", description)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                CHECKPOINT_PS_SCRIPT,
            ])
            .output()
            .map_err(|e| format!("Failed to execute powershell Checkpoint-Computer: {}", e))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        if !output.status.success() {
            return Ok(RestorePointResult::Failed);
        }
        Ok(parse_checkpoint_output(&stdout, &stderr))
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

    #[test]
    fn test_parse_checkpoint_clean_created() {
        assert_eq!(
            parse_checkpoint_output("STATUS:CREATED\r\n", ""),
            RestorePointResult::Created
        );
    }

    #[test]
    fn test_parse_checkpoint_english_warn_throttled() {
        let stdout = "STATUS:WARN:A new system restore point cannot be created because one has already been created within the past 1440 minutes. The creation of restore points can be modified by creating the DWORD value SystemRestorePointCreationFrequency.\r\n";
        assert_eq!(
            parse_checkpoint_output(stdout, ""),
            RestorePointResult::Throttled
        );
    }

    #[test]
    fn test_parse_checkpoint_localized_warn_throttled() {
        let arabic_stdout =
            "STATUS:WARN:لا يمكن إنشاء نقطة استعادة نظام جديدة لأنه تم إنشاء نقطة بالفعل خلال آخر 24 ساعة.\r\n";
        assert_eq!(
            parse_checkpoint_output(arabic_stdout, ""),
            RestorePointResult::Throttled
        );

        let german_stdout =
            "STATUS:WARN:Ein neuer Systemwiederherstellungspunkt konnte nicht erstellt werden, da vor Kurzem bereits ein Punkt erstellt wurde.\r\n";
        assert_eq!(
            parse_checkpoint_output(german_stdout, ""),
            RestorePointResult::Throttled
        );
    }

    #[test]
    fn test_parse_checkpoint_warn_with_disabled_indicator() {
        let stdout = "STATUS:WARN:System protection is disabled on drive C:.\r\n";
        assert_eq!(
            parse_checkpoint_output(stdout, ""),
            RestorePointResult::SkippedDisabled
        );

        let code_stdout = "STATUS:WARN:SystemProtectionDisabled (1058)\r\n";
        assert_eq!(
            parse_checkpoint_output(code_stdout, ""),
            RestorePointResult::SkippedDisabled
        );
    }

    #[test]
    fn test_parse_checkpoint_unstructured_warning_with_created_is_throttled() {
        let stdout = "WARNING: A new system restore point cannot be created because one has already been created recently.\r\nSTATUS:CREATED\r\n";
        assert_eq!(
            parse_checkpoint_output(stdout, ""),
            RestorePointResult::Throttled
        );

        let stderr =
            "WARNING: Ein neuer Systemwiederherstellungspunkt konnte nicht erstellt werden.\r\n";
        assert_eq!(
            parse_checkpoint_output("STATUS:CREATED\r\n", stderr),
            RestorePointResult::Failed
        );
    }

    #[test]
    fn test_unknown_checkpoint_warning_cannot_authorize_apply() {
        assert_eq!(
            parse_checkpoint_output("STATUS:WARN:provider unavailable", ""),
            RestorePointResult::Failed
        );
        assert_eq!(
            parse_checkpoint_output("STATUS:CREATED", "provider unavailable"),
            RestorePointResult::Failed
        );
    }

    #[test]
    fn test_parse_checkpoint_failed_payloads() {
        // Disabled via HRESULT / code / message
        assert_eq!(
            parse_checkpoint_output(
                "STATUS:FAILED:-2147023838:SystemProtectionDisabled:The service cannot be started",
                ""
            ),
            RestorePointResult::SkippedDisabled
        );

        // Throttled via HRESULT / frequency code
        assert_eq!(
            parse_checkpoint_output(
                "STATUS:FAILED:-2147216616:CheckpointComputer:0x80042318 frequency limit reached",
                ""
            ),
            RestorePointResult::Throttled
        );

        // A VSS writer infrastructure error is not a frequency limit.
        assert_eq!(
            parse_checkpoint_output(
                "STATUS:FAILED:-2147212520:CheckpointComputer:0x80042318",
                ""
            ),
            RestorePointResult::Failed
        );

        // Generic failure
        assert_eq!(
            parse_checkpoint_output(
                "STATUS:FAILED:-2147467259:UnspecifiedError:Access is denied",
                ""
            ),
            RestorePointResult::Failed
        );

        // Empty output without STATUS:CREATED must not report Created
        assert_eq!(parse_checkpoint_output("", ""), RestorePointResult::Failed);
    }

    #[test]
    fn test_windows_powershell_can_parse_checkpoint_command_without_executing_it() {
        let output = crate::system32_command("powershell.exe")
            .unwrap()
            .env("WTT_TEST_CHECKPOINT_SCRIPT", CHECKPOINT_PS_SCRIPT)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$t=$null; $e=$null; [void][System.Management.Automation.Language.Parser]::ParseInput($env:WTT_TEST_CHECKPOINT_SCRIPT,[ref]$t,[ref]$e); if ($e.Count) { [Console]::Error.WriteLine(($e -join [Environment]::NewLine)); exit 1 }",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn test_checkpoint_script_handles_real_warning_stream_from_harmless_stub() {
        // Replace the command name before PowerShell sees the script. Even if
        // the fixture failed to load, no real Windows checkpoint can execute.
        let fixture = CHECKPOINT_PS_SCRIPT.replace("Checkpoint-Computer", "Invoke-WttFixture");
        assert!(!fixture.contains("Checkpoint-Computer"));
        let runner = r#"
function Invoke-WttFixture {
    [CmdletBinding()] param([string]$Description, [string]$RestorePointType)
    if ($script:mode -eq 'throttle') { Write-Warning 'SystemRestorePointCreationFrequency: 1440 minutes' }
    if ($script:mode -eq 'unknown') { Write-Warning 'provider unavailable' }
    if ($script:mode -eq 'error') { throw 'fixture error' }
}
$run = [ScriptBlock]::Create($env:WTT_TEST_CHECKPOINT_SCRIPT)
foreach ($modeName in @('success','throttle','unknown','error')) { $script:mode = $modeName; & $run }
"#;
        let output = crate::system32_command("powershell.exe")
            .unwrap()
            .env("WTT_TEST_CHECKPOINT_SCRIPT", fixture)
            .args(["-NoProfile", "-NonInteractive", "-Command", runner])
            .output()
            .unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8_lossy(&output.stdout);
        let results: Vec<_> = stdout
            .lines()
            .map(|line| parse_checkpoint_output(line, ""))
            .collect();
        assert_eq!(
            results,
            [
                RestorePointResult::Created,
                RestorePointResult::Throttled,
                RestorePointResult::Failed,
                RestorePointResult::Failed
            ],
            "{stdout}"
        );
    }

    #[test]
    fn test_checkpoint_ps_script_captures_warnings_without_interpolation() {
        assert!(CHECKPOINT_PS_SCRIPT.contains("-WarningVariable rpWarn"));
        assert!(CHECKPOINT_PS_SCRIPT.contains("-WarningAction SilentlyContinue"));
        assert!(CHECKPOINT_PS_SCRIPT.contains("STATUS:WARN:"));
        assert!(CHECKPOINT_PS_SCRIPT.contains("STATUS:CREATED"));
        assert!(CHECKPOINT_PS_SCRIPT.contains("STATUS:FAILED:"));
        assert!(CHECKPOINT_PS_SCRIPT.contains("$env:WTT_RP_DESC"));
    }
}
