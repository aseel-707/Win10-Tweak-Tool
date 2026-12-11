use crate::error::{Result, TweakError};
use std::process::Command;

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
