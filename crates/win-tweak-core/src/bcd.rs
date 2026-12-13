use crate::error::{Result, TweakError};
use std::process::Command;

pub fn parse_bcd_enum_value(stdout: &str, name: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        let mut iter = trimmed.split_whitespace();
        if let Some(first) = iter.next() {
            if first.eq_ignore_ascii_case(name) {
                let rest: Vec<&str> = iter.collect();
                if !rest.is_empty() {
                    return Some(rest.join(" "));
                }
                return Some(String::new());
            }
        }
    }
    None
}

/// Maps a boolean BCD value token to the canonical `"yes"` / `"no"` accepted by `bcdedit /set`.
/// Returns `None` for anything else (for example a localized `bcdedit /enum` value).
pub fn normalize_bcd_boolean(value: &str) -> Option<&'static str> {
    let v = value.trim();
    if v.eq_ignore_ascii_case("yes")
        || v.eq_ignore_ascii_case("true")
        || v.eq_ignore_ascii_case("on")
    {
        Some("yes")
    } else if v.eq_ignore_ascii_case("no")
        || v.eq_ignore_ascii_case("false")
        || v.eq_ignore_ascii_case("off")
    {
        Some("no")
    } else {
        None
    }
}

/// Strictly read-only query of a BCD element under `{current}` via `bcdedit /enum {current}`.
pub fn query_bcd_value(name: &str) -> Result<Option<String>> {
    if !crate::is_valid_bcd_element(name) {
        return Err(TweakError::Safety(format!(
            "Invalid or prohibited BCD element name: '{}'",
            name
        )));
    }
    let bcdedit = crate::get_system32_exe("bcdedit.exe")?;
    let output = Command::new(&bcdedit)
        .args(["/enum", "{current}"])
        .output()
        .map_err(|e| TweakError::Bcd(format!("Failed to execute bcdedit /enum: {}", e)))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        let lower = detail.to_ascii_lowercase();
        if lower.contains("access is denied")
            || lower.contains("could not be opened")
            || lower.contains("privilege")
        {
            return Err(TweakError::WriteBlocked {
                cause: crate::models::WriteBlockCause::InsufficientPrivileges,
                target: format!("BCD\\{name}"),
                detail,
            });
        }
        return Err(TweakError::Bcd(format!(
            "bcdedit /enum {{current}} failed (exit code {:?}): {}",
            output.status.code(),
            detail
        )));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_bcd_enum_value(&stdout, name))
}

pub fn set_bcd_value(name: &str, value: &str) -> Result<()> {
    if !crate::is_valid_bcd_element(name) {
        return Err(TweakError::Safety(format!(
            "Invalid or prohibited BCD element name: '{}'",
            name
        )));
    }
    if !crate::is_valid_bcd_setting(name, value) {
        return Err(TweakError::Safety(format!(
            "Invalid BCD element value for '{}': '{}'",
            name, value
        )));
    }
    let bcdedit = crate::get_system32_exe("bcdedit.exe")?;
    let output = Command::new(&bcdedit)
        .args(["/set", "{current}", name, value])
        .output()
        .map_err(|e| TweakError::Bcd(format!("Failed to execute bcdedit /set {}: {}", name, e)))?;

    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr);
        let out = String::from_utf8_lossy(&output.stdout);
        let detail = if !err.trim().is_empty() {
            err.trim()
        } else {
            out.trim()
        };
        Err(TweakError::Bcd(format!(
            "bcdedit /set {{current}} {} {} failed (exit code {:?}): {}",
            name,
            value,
            output.status.code(),
            detail
        )))
    }
}

pub fn delete_bcd_value(name: &str) -> Result<()> {
    if !crate::is_valid_bcd_element(name) {
        return Err(TweakError::Safety(format!(
            "Invalid or prohibited BCD element name: '{}'",
            name
        )));
    }
    // Check presence first instead of matching the "element not found" error text of
    // `/deletevalue`, which is localized on non-English Windows.
    if query_bcd_value(name)?.is_none() {
        return Ok(());
    }
    let bcdedit = crate::get_system32_exe("bcdedit.exe")?;
    let output = Command::new(&bcdedit)
        .args(["/deletevalue", "{current}", name])
        .output()
        .map_err(|e| {
            TweakError::Bcd(format!(
                "Failed to execute bcdedit /deletevalue {}: {}",
                name, e
            ))
        })?;

    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr);
        let out = String::from_utf8_lossy(&output.stdout);
        let detail = if !err.trim().is_empty() {
            err.trim()
        } else {
            out.trim()
        };
        if detail.contains("Element not found") || detail.contains("not found") {
            // Value was already deleted or not present
            return Ok(());
        }
        Err(TweakError::Bcd(format!(
            "bcdedit /deletevalue {{current}} {} failed (exit code {:?}): {}",
            name,
            output.status.code(),
            detail
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_bcd_boolean, parse_bcd_enum_value};

    #[test]
    fn test_normalize_bcd_boolean_canonical_and_unknown() {
        for v in ["Yes", "yes", "TRUE", "on", " Yes "] {
            assert_eq!(normalize_bcd_boolean(v), Some("yes"));
        }
        for v in ["No", "false", "OFF"] {
            assert_eq!(normalize_bcd_boolean(v), Some("no"));
        }
        for v in ["", "Ja", "نعم", "OptIn"] {
            assert_eq!(normalize_bcd_boolean(v), None);
        }
    }

    #[test]
    fn test_parse_bcd_enum_value_matches_case_insensitively() {
        let sample = "\
Windows Boot Loader
-------------------
identifier              {current}
device                  partition=C:
disabledynamictick      Yes
nx                      OptIn
";
        assert_eq!(
            parse_bcd_enum_value(sample, "disabledynamictick"),
            Some("Yes".to_string())
        );
        assert_eq!(
            parse_bcd_enum_value(sample, "DisableDynamicTick"),
            Some("Yes".to_string())
        );
        assert_eq!(parse_bcd_enum_value(sample, "useplatformclock"), None);
    }
}
