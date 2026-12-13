use crate::error::{Result, TweakError};
use crate::models::PowerSettingEntry;

pub const SUB_PROCESSOR: &str = "54533251-82be-4824-96c1-47b60b740d00";
pub const CPMINCORES: &str = "0cc5b647-c1df-4637-891a-dec35c318583";
pub const CPMAXCORES: &str = "ea062031-0e34-4ff1-9b6d-eb1059334028";
pub const SCHEDPOLICY: &str = "93b8b6dc-0698-4d1c-9ee4-0644e900c85d";
pub const HETEROPOLICY: &str = "7f2f5cfa-f10c-4823-b5e1-e93ae85f46b5";

fn parse_guid(value: &str) -> Result<windows::core::GUID> {
    uuid::Uuid::parse_str(value)
        .map(|id| windows::core::GUID::from_u128(id.as_u128()))
        .map_err(|e| TweakError::Power(e.to_string()))
}

fn format_guid(guid: windows::core::GUID) -> String {
    uuid::Uuid::from_u128(guid.to_u128()).to_string()
}

pub fn get_active_power_scheme() -> Result<String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::System::Power::PowerGetActiveScheme;

    let mut active_ptr: *mut windows::core::GUID = std::ptr::null_mut();
    let status = unsafe { PowerGetActiveScheme(None, &mut active_ptr) };

    let guid = if !active_ptr.is_null() {
        let copied = unsafe { *active_ptr };
        unsafe {
            let _ = LocalFree(HLOCAL(active_ptr.cast()));
        }
        Some(copied)
    } else {
        None
    };

    if status.0 != 0 {
        return Err(TweakError::Power(format!(
            "Cannot get active power scheme: {}",
            std::io::Error::from_raw_os_error(status.0 as i32)
        )));
    }

    let guid = guid.ok_or_else(|| {
        TweakError::Power("Could not detect active Windows power scheme GUID.".to_string())
    })?;

    Ok(format_guid(guid))
}

pub fn set_active_power_scheme(scheme_guid: &str) -> Result<()> {
    if !crate::is_valid_guid(scheme_guid) {
        return Err(TweakError::Safety(format!(
            "Invalid power scheme GUID: '{}'",
            scheme_guid
        )));
    }
    let guid = parse_guid(scheme_guid)?;
    let status = unsafe { windows::Win32::System::Power::PowerSetActiveScheme(None, Some(&guid)) };
    if status.0 == 0 {
        Ok(())
    } else {
        Err(TweakError::Power(format!(
            "Cannot activate power scheme {}: {}",
            scheme_guid,
            std::io::Error::from_raw_os_error(status.0 as i32)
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
    let guid = parse_guid(scheme_guid)?;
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
    let (scheme_id, group_id, setting_id) = (
        parse_guid(scheme)?,
        parse_guid(subgroup)?,
        parse_guid(setting)?,
    );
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
    if !crate::is_valid_guid(scheme) {
        return Err(TweakError::Safety(format!(
            "Invalid power scheme GUID: '{}'",
            scheme
        )));
    }
    let scheme_id = parse_guid(scheme)?;

    use windows::Win32::System::Power::{PowerWriteACValueIndex, PowerWriteDCValueIndex};

    for &(subgroup, setting, value) in settings {
        if !crate::is_valid_guid(subgroup) || !crate::is_valid_guid(setting) {
            return Err(TweakError::Safety(format!(
                "Invalid power GUID parameter(s): subgroup='{}', setting='{}'",
                subgroup, setting
            )));
        }
        let group_id = parse_guid(subgroup)?;
        let setting_id = parse_guid(setting)?;

        let status = unsafe {
            PowerWriteACValueIndex(None, &scheme_id, Some(&group_id), Some(&setting_id), value)
        };
        if status.0 != 0 {
            return Err(TweakError::Power(format!(
                "Cannot write AC power value for {}/{}: {}",
                subgroup,
                setting,
                std::io::Error::from_raw_os_error(status.0 as i32)
            )));
        }

        // Write the DC (battery) index as well: the live-state probe and the post-write
        // read-back verification require both AC and DC to match, and laptops on battery
        // would otherwise silently keep the old value.
        let dc_status = unsafe {
            PowerWriteDCValueIndex(None, &scheme_id, Some(&group_id), Some(&setting_id), value)
        };
        if dc_status != 0 {
            return Err(TweakError::Power(format!(
                "Cannot write DC power value for {}/{}: {}",
                subgroup,
                setting,
                std::io::Error::from_raw_os_error(dc_status as i32)
            )));
        }
    }

    set_active_power_scheme(scheme)?;
    Ok(())
}

pub fn set_power_value(subgroup: &str, setting: &str, value: u32) -> Result<()> {
    set_power_values(&[(subgroup, setting, value)])
}

pub(crate) fn restore_power_setting_no_activate(entry: &PowerSettingEntry) -> Result<()> {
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

    use windows::Win32::System::Power::{PowerWriteACValueIndex, PowerWriteDCValueIndex};
    let scheme_id = parse_guid(&entry.scheme_guid)?;
    let group_id = parse_guid(&entry.subgroup_guid)?;
    let setting_id = parse_guid(&entry.setting_guid)?;

    if let Some(ac) = entry.ac_value_index {
        let status = unsafe {
            PowerWriteACValueIndex(None, &scheme_id, Some(&group_id), Some(&setting_id), ac)
        };
        if status.0 != 0 {
            return Err(TweakError::Power(format!(
                "Failed to restore AC power value for {}/{}: {}",
                entry.subgroup_guid,
                entry.setting_guid,
                std::io::Error::from_raw_os_error(status.0 as i32)
            )));
        }
    }

    if let Some(dc) = entry.dc_value_index {
        let status = unsafe {
            PowerWriteDCValueIndex(None, &scheme_id, Some(&group_id), Some(&setting_id), dc)
        };
        if status != 0 {
            return Err(TweakError::Power(format!(
                "Failed to restore DC power value for {}/{}: {}",
                entry.subgroup_guid,
                entry.setting_guid,
                std::io::Error::from_raw_os_error(status as i32)
            )));
        }
    }

    Ok(())
}

pub fn restore_power_setting(entry: &PowerSettingEntry) -> Result<()> {
    restore_power_setting_no_activate(entry)?;
    if entry.exists {
        set_active_power_scheme(&entry.scheme_guid)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_guid_round_trip_formatting() {
        for raw in [
            SUB_PROCESSOR,
            CPMINCORES,
            CPMAXCORES,
            SCHEDPOLICY,
            HETEROPOLICY,
            "381B4222-F694-41F0-9685-FF5BB260DF2E",
        ] {
            let parsed = parse_guid(raw).expect("valid GUID must parse");
            let formatted = format_guid(parsed);
            assert!(
                crate::is_valid_guid(&formatted),
                "formatted GUID '{}' must pass is_valid_guid",
                formatted
            );
            assert_eq!(formatted, raw.to_ascii_lowercase());
            assert_eq!(parse_guid(&formatted).unwrap(), parsed);
        }
    }

    #[test]
    fn test_restore_power_setting_no_activate_validates_and_skips_nonexistent() {
        let missing = PowerSettingEntry {
            scheme_guid: "381b4222-f694-41f0-9685-ff5bb260df2e".to_string(),
            subgroup_guid: SUB_PROCESSOR.to_string(),
            setting_guid: CPMINCORES.to_string(),
            ac_value_index: Some(100),
            dc_value_index: Some(50),
            exists: false,
            owners: vec!["cpu_unpark".to_string()],
        };
        assert!(restore_power_setting_no_activate(&missing).is_ok());

        let invalid = PowerSettingEntry {
            scheme_guid: "not-a-guid".to_string(),
            ..missing
        };
        assert!(matches!(
            restore_power_setting_no_activate(&invalid),
            Err(TweakError::Safety(_))
        ));
    }

    #[test]
    fn test_processor_power_guids_queryable_on_windows() {
        let scheme = get_active_power_scheme().expect("Active power scheme GUID must resolve");
        for setting in [CPMINCORES, CPMAXCORES, SCHEDPOLICY, HETEROPOLICY] {
            let (ac, dc) = get_power_setting_value(&scheme, SUB_PROCESSOR, setting)
                .unwrap_or_else(|e| panic!("Failed querying {}: {}", setting, e));
            assert!(
                ac.is_some() || dc.is_some(),
                "Power setting {} must resolve AC or DC value via native Win32 Power APIs",
                setting
            );
        }
    }
}
