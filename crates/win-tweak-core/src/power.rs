use crate::error::{Result, TweakError};
use crate::get_system32_exe;
use crate::models::PowerSettingEntry;
use std::process::Command;

pub const SUB_PROCESSOR: &str = "54533251-82be-4824-96c1-47b60b740d00";
pub const SUB_PCIEXPRESS: &str = "501a4d13-42af-4429-9fd1-a8218c268e20";
pub const ASPM: &str = "ee12f906-d277-404b-b6da-e5fa1a576df5";
pub const PERFBOOSTMODE: &str = "be337238-0d82-4146-a960-4f3749d470c7";
pub const CPMINCORES: &str = "0cc5b647-c1df-4637-891a-dec35c318583";
pub const CPMAXCORES: &str = "ea062031-0e34-4ff1-9b6d-eb1059334028";
pub const SCHEDPOLICY: &str = "93b8b6dc-0698-4d1c-9ee4-0644e900c85d";
pub const HETEROPOLICY: &str = "7f2f5cfa-f10c-4823-b5e1-e93ae85f46b5";

pub fn get_active_power_scheme() -> Result<String> {
    let powercfg = get_system32_exe("powercfg.exe")?;
    let output = Command::new(powercfg)
        .arg("/getactivescheme")
        .output()
        .map_err(|e| TweakError::Power(format!("Failed to execute powercfg: {}", e)))?;

    let text = String::from_utf8_lossy(&output.stdout);
    // Find strict GUID format 8-4-4-4-12
    for word in text.split_whitespace() {
        let clean = word.trim_matches(|c| c == '(' || c == ')' || c == '{' || c == '}');
        if crate::is_valid_guid(clean) {
            return Ok(clean.to_string());
        }
    }

    Err(TweakError::Power(
        "Could not detect active Windows power scheme GUID.".to_string(),
    ))
}

pub fn set_active_power_scheme(scheme_guid: &str) -> Result<()> {
    if !crate::is_valid_guid(scheme_guid) {
        return Err(TweakError::Safety(format!(
            "Invalid power scheme GUID: '{}'",
            scheme_guid
        )));
    }
    let powercfg = get_system32_exe("powercfg.exe")?;
    let status = Command::new(powercfg)
        .args(["/setactive", scheme_guid])
        .status()
        .map_err(|e| TweakError::Power(format!("Failed to activate power scheme: {}", e)))?;

    if status.success() {
        Ok(())
    } else {
        Err(TweakError::Power(format!(
            "powercfg /setactive {} failed",
            scheme_guid
        )))
    }
}

pub use set_active_power_scheme as set_active_scheme;

pub fn delete_power_scheme(scheme_guid: &str) -> Result<()> {
    if !crate::is_valid_guid(scheme_guid) {
        return Err(TweakError::Safety(format!(
            "Invalid power scheme GUID: '{}'",
            scheme_guid
        )));
    }
    let id = uuid::Uuid::parse_str(scheme_guid).map_err(|e| TweakError::Power(e.to_string()))?;
    let guid = windows::core::GUID::from_u128(id.as_u128());
    let code = unsafe { windows::Win32::System::Power::PowerDeleteScheme(None, &guid) };
    match code.0 {
        0 | 2 => Ok(()),
        code => Err(TweakError::Power(format!(
            "Cannot delete power scheme {scheme_guid}: Windows error {code}"
        ))),
    }
}

pub fn get_power_setting_value(
    scheme: &str,
    subgroup: &str,
    setting: &str,
) -> Result<(Option<u32>, Option<u32>)> {
    if !crate::is_valid_guid(scheme)
        || !crate::is_valid_guid(subgroup)
        || !crate::is_valid_guid(setting)
    {
        return Err(TweakError::Safety(format!(
            "Invalid power GUID parameter(s): scheme='{}', subgroup='{}', setting='{}'",
            scheme, subgroup, setting
        )));
    }
    use windows::Win32::System::Power::{PowerReadACValueIndex, PowerReadDCValueIndex};
    let guid = |value: &str| {
        uuid::Uuid::parse_str(value)
            .map(|id| windows::core::GUID::from_u128(id.as_u128()))
            .map_err(|e| TweakError::Power(e.to_string()))
    };
    let (scheme_id, group_id, setting_id) = (guid(scheme)?, guid(subgroup)?, guid(setting)?);
    let mut ac = 0;
    let mut dc = 0;
    let read_index = |code: u32, value: u32| match code {
        0 => Ok(Some(value)),
        2 => Ok(None), // ERROR_FILE_NOT_FOUND
        _ => Err(TweakError::Power(format!(
            "Cannot read power setting {setting}: {}",
            std::io::Error::from_raw_os_error(code as i32)
        ))),
    };
    let ac_status = unsafe {
        PowerReadACValueIndex(
            None,
            Some(&scheme_id),
            Some(&group_id),
            Some(&setting_id),
            &mut ac,
        )
    };
    let dc_status = unsafe {
        PowerReadDCValueIndex(
            None,
            Some(&scheme_id),
            Some(&group_id),
            Some(&setting_id),
            &mut dc,
        )
    };
    Ok((read_index(ac_status.0, ac)?, read_index(dc_status, dc)?))
}

pub fn set_power_values(settings: &[(&str, &str, u32)]) -> Result<()> {
    if settings.is_empty() {
        return Ok(());
    }
    for &(subgroup, setting, _) in settings {
        if !crate::is_valid_guid(subgroup) || !crate::is_valid_guid(setting) {
            return Err(TweakError::Safety(format!(
                "Invalid power GUID parameter(s): subgroup='{}', setting='{}'",
                subgroup, setting
            )));
        }
    }

    set_scheme_values(&get_active_power_scheme()?, settings)
}

pub(crate) fn set_scheme_values(scheme: &str, settings: &[(&str, &str, u32)]) -> Result<()> {
    let powercfg = get_system32_exe("powercfg.exe")?;

    for &(subgroup, setting, value) in settings {
        let val_str = value.to_string();
        let output = Command::new(&powercfg)
            .args(["/setacvalueindex", scheme, subgroup, setting, &val_str])
            .output()
            .map_err(|e| TweakError::Power(format!("Failed to set power value index: {}", e)))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let detail = if !stderr.trim().is_empty() {
                stderr.trim()
            } else {
                stdout.trim()
            };
            return Err(TweakError::Power(format!(
                "powercfg /setacvalueindex failed for {}/{}: {}",
                subgroup, setting, detail
            )));
        }
    }

    set_active_power_scheme(scheme)?;
    Ok(())
}

pub fn set_power_value(subgroup: &str, setting: &str, value: u32) -> Result<()> {
    set_power_values(&[(subgroup, setting, value)])
}

pub fn restore_power_setting(entry: &PowerSettingEntry) -> Result<()> {
    if !crate::is_valid_guid(&entry.scheme_guid)
        || !crate::is_valid_guid(&entry.subgroup_guid)
        || !crate::is_valid_guid(&entry.setting_guid)
    {
        return Err(TweakError::Safety(format!(
            "Invalid power setting GUID(s) in snapshot: scheme='{}', subgroup='{}', setting='{}'",
            entry.scheme_guid, entry.subgroup_guid, entry.setting_guid
        )));
    }
    if !entry.exists {
        return Ok(());
    }

    let powercfg = get_system32_exe("powercfg.exe")?;

    if let Some(ac) = entry.ac_value_index {
        let val_str = ac.to_string();
        let status = Command::new(&powercfg)
            .args([
                "/setacvalueindex",
                &entry.scheme_guid,
                &entry.subgroup_guid,
                &entry.setting_guid,
                &val_str,
            ])
            .status()
            .map_err(|e| TweakError::Power(format!("Failed to restore AC power value: {}", e)))?;
        if !status.success() {
            return Err(TweakError::Power(format!(
                "Failed to restore AC power value for {}/{}",
                entry.subgroup_guid, entry.setting_guid
            )));
        }
    }

    if let Some(dc) = entry.dc_value_index {
        let val_str = dc.to_string();
        let status = Command::new(&powercfg)
            .args([
                "/setdcvalueindex",
                &entry.scheme_guid,
                &entry.subgroup_guid,
                &entry.setting_guid,
                &val_str,
            ])
            .status()
            .map_err(|e| TweakError::Power(format!("Failed to restore DC power value: {}", e)))?;
        if !status.success() {
            return Err(TweakError::Power(format!(
                "Failed to restore DC power value for {}/{}",
                entry.subgroup_guid, entry.setting_guid
            )));
        }
    }

    set_active_power_scheme(&entry.scheme_guid)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_processor_power_guids_queryable_on_windows() {
        let scheme = get_active_power_scheme().expect("Active power scheme GUID must resolve");
        for setting in [CPMINCORES, CPMAXCORES, SCHEDPOLICY, HETEROPOLICY] {
            let (ac, dc) = get_power_setting_value(&scheme, SUB_PROCESSOR, setting)
                .unwrap_or_else(|e| panic!("Failed querying {}: {}", setting, e));
            assert!(
                ac.is_some() || dc.is_some(),
                "Power setting {} must resolve AC or DC value via registry/powercfg /qh",
                setting
            );
        }
    }
}
