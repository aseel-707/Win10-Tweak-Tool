use crate::error::{Result, TweakError};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::process::Command;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND,
    ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY,
    REG_VALUE_TYPE,
};

const MAX_RESIZE_RETRIES: usize = 16;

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

fn is_braced_guid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 38 || bytes[0] != b'{' || bytes[37] != b'}' {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate().take(37).skip(1) {
        if matches!(idx, 9 | 14 | 19 | 24) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Extracts the `{current}` boot loader object GUID from `bcdedit /enum {current} /v` output.
///
/// BCDEdit returns only the requested boot loader entry. Read the first field
/// after its section heading, without depending on its translated label.
/// An unexpected layout or a non-GUID field fails closed.
pub fn parse_bcd_current_guid(stdout: &str) -> Option<String> {
    let mut lines = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let _heading = lines.next()?;
    let separator = lines.next()?;
    if separator.len() < 3 || !separator.bytes().all(|b| b == b'-') {
        return None;
    }
    let mut fields = lines.next()?.split_whitespace();
    let _label = fields.next()?;
    let guid = fields.next()?;
    if fields.next().is_none() && is_braced_guid(guid) {
        Some(guid.to_string())
    } else {
        None
    }
}

/// Maps an allowed BCD boolean element name to its BCD store element type ID under
/// `HKLM\BCD00000000\Objects\{guid}\Elements`.
///
/// `260000a5` corresponds to `BcdOSLoaderBoolean_DisableDynamicTick`.
fn bcd_boolean_element_id(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("disabledynamictick") {
        Some("260000a5")
    } else {
        None
    }
}

/// Decodes raw `REG_BINARY` bytes of a BCD boolean `Element` value into canonical `"yes"` / `"no"`.
///
/// Returns `None` if `bytes` is empty.
pub fn decode_bcd_boolean_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.is_empty() {
        return None;
    }
    if bytes.iter().any(|&b| b != 0) {
        Some("yes")
    } else {
        Some("no")
    }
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

#[inline]
fn to_wide_nul(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

struct OwnedBcdRegKey(HKEY);

impl OwnedBcdRegKey {
    fn open_hklm_read(subpath: &str) -> std::result::Result<Self, WIN32_ERROR> {
        let wide = to_wide_nul(subpath);
        let mut handle = HKEY::default();
        let err = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(wide.as_ptr()),
                0,
                KEY_READ,
                &mut handle,
            )
        };
        if err == ERROR_SUCCESS {
            Ok(Self(handle))
        } else {
            Err(err)
        }
    }

    #[inline]
    fn raw(&self) -> HKEY {
        self.0
    }
}

impl Drop for OwnedBcdRegKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn resolve_current_bcd_guid(name: &str) -> Result<String> {
    let bcdedit = crate::get_system32_exe("bcdedit.exe")?;
    let output = Command::new(&bcdedit)
        .args(["/enum", "{current}", "/v"])
        .output()
        .map_err(|e| TweakError::Bcd(format!("Failed to execute bcdedit /enum /v: {}", e)))?;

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
            "bcdedit /enum {{current}} /v failed (exit code {:?}): {}",
            output.status.code(),
            detail
        )));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_bcd_current_guid(&stdout).ok_or_else(|| {
        TweakError::Bcd(
            "Failed to resolve {current} boot loader GUID from bcdedit /enum {current} /v"
                .to_string(),
        )
    })
}

fn read_bcd_boolean_element_from_store(
    guid: &str,
    element_id: &str,
    name: &str,
) -> Result<Option<String>> {
    let subpath = format!("BCD00000000\\Objects\\{guid}\\Elements\\{element_id}");
    let key = match OwnedBcdRegKey::open_hklm_read(&subpath) {
        Ok(k) => k,
        Err(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => return Ok(None),
        Err(ERROR_ACCESS_DENIED) => {
            return Err(TweakError::WriteBlocked {
                cause: crate::models::WriteBlockCause::InsufficientPrivileges,
                target: format!("BCD\\{name}"),
                detail: format!("Access denied opening HKLM\\{subpath}"),
            });
        }
        Err(err) => {
            return Err(TweakError::Bcd(format!(
                "Failed to open HKLM\\{subpath} (Win32 error {})",
                err.0
            )));
        }
    };

    let value_name = to_wide_nul("Element");
    let mut vtype = REG_VALUE_TYPE::default();
    let mut data_len: u32 = 0;
    let err = unsafe {
        RegQueryValueExW(
            key.raw(),
            PCWSTR(value_name.as_ptr()),
            None,
            Some(&mut vtype),
            None,
            Some(&mut data_len),
        )
    };
    match err {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        ERROR_ACCESS_DENIED => {
            return Err(TweakError::WriteBlocked {
                cause: crate::models::WriteBlockCause::InsufficientPrivileges,
                target: format!("BCD\\{name}"),
                detail: format!("Access denied querying HKLM\\{subpath}\\Element"),
            });
        }
        other => {
            return Err(TweakError::Bcd(format!(
                "Failed to query HKLM\\{subpath}\\Element (Win32 error {})",
                other.0
            )));
        }
    }

    if vtype != REG_BINARY {
        return Err(TweakError::Bcd(format!(
            "Unexpected registry value type {:?} for BCD element '{}' at HKLM\\{subpath}\\Element",
            vtype, name
        )));
    }
    if data_len == 0 {
        return Ok(decode_bcd_boolean_bytes(&[]).map(str::to_string));
    }

    let mut buf = vec![0u8; data_len as usize];
    for _ in 0..MAX_RESIZE_RETRIES {
        let mut len = buf.len() as u32;
        let err = unsafe {
            RegQueryValueExW(
                key.raw(),
                PCWSTR(value_name.as_ptr()),
                None,
                Some(&mut vtype),
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            )
        };
        match err {
            ERROR_SUCCESS => {
                if vtype != REG_BINARY {
                    return Err(TweakError::Bcd(format!(
                        "Unexpected registry value type {:?} for BCD element '{}' at HKLM\\{subpath}\\Element",
                        vtype, name
                    )));
                }
                buf.truncate(len as usize);
                return Ok(decode_bcd_boolean_bytes(&buf).map(str::to_string));
            }
            ERROR_MORE_DATA => {
                let new_len = (len as usize).max(buf.len().saturating_mul(2).max(1));
                buf.resize(new_len, 0);
            }
            ERROR_FILE_NOT_FOUND => return Ok(None),
            ERROR_ACCESS_DENIED => {
                return Err(TweakError::WriteBlocked {
                    cause: crate::models::WriteBlockCause::InsufficientPrivileges,
                    target: format!("BCD\\{name}"),
                    detail: format!("Access denied reading HKLM\\{subpath}\\Element"),
                });
            }
            other => {
                return Err(TweakError::Bcd(format!(
                    "Failed to read HKLM\\{subpath}\\Element (Win32 error {})",
                    other.0
                )));
            }
        }
    }

    Err(TweakError::Bcd(format!(
        "Buffer resize limit exceeded reading HKLM\\{subpath}\\Element"
    )))
}

/// Strictly read-only, locale-independent query of a BCD boolean element under `{current}`.
///
/// Resolves `{current}` to its object GUID via `bcdedit /enum {current} /v` and reads the typed
/// `REG_BINARY` `Element` value from `HKLM\BCD00000000\Objects\{guid}\Elements\<id>`, returning
/// canonical `"yes"`, `"no"`, or `None` when absent.
pub fn query_bcd_value(name: &str) -> Result<Option<String>> {
    if !crate::is_valid_bcd_element(name) {
        return Err(TweakError::Safety(format!(
            "Invalid or prohibited BCD element name: '{}'",
            name
        )));
    }
    let element_id = bcd_boolean_element_id(name).ok_or_else(|| {
        TweakError::Safety(format!("Unsupported BCD boolean element name: '{}'", name))
    })?;
    let guid = resolve_current_bcd_guid(name)?;
    read_bcd_boolean_element_from_store(&guid, element_id, name)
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
    use super::{
        bcd_boolean_element_id, decode_bcd_boolean_bytes, normalize_bcd_boolean,
        parse_bcd_current_guid, parse_bcd_enum_value,
    };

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

    #[test]
    fn test_parse_bcd_current_guid_valid_and_localized() {
        let english = "\
Windows Boot Loader
-------------------
identifier              {67212428-a6eb-11ec-8001-a4bb6d123456}
device                  partition=C:
disabledynamictick      Yes
";
        assert_eq!(
            parse_bcd_current_guid(english).as_deref(),
            Some("{67212428-a6eb-11ec-8001-a4bb6d123456}")
        );

        let localized = "\
Windows-Startladeprogramm
-------------------------
Bezeichner             {ABCDEF01-2345-6789-ABCD-EF0123456789}
device                  partition=C:
locale                  de-DE
disabledynamictick      Ja
";
        assert_eq!(
            parse_bcd_current_guid(localized).as_deref(),
            Some("{ABCDEF01-2345-6789-ABCD-EF0123456789}")
        );
    }

    #[test]
    fn test_parse_bcd_current_guid_rejects_alias_missing_or_malformed() {
        let alias = "\
Windows Boot Loader
-------------------
identifier              {current}
";
        assert_eq!(parse_bcd_current_guid(alias), None);

        let missing = "\
Windows Boot Loader
-------------------
device                  partition=C:
inherit                 {ABCDEF01-2345-6789-ABCD-EF0123456789}
";
        assert_eq!(parse_bcd_current_guid(missing), None);

        let malformed = "\
Windows Boot Loader
-------------------
identifier              {not-a-valid-guid}
";
        assert_eq!(parse_bcd_current_guid(malformed), None);

        let traversal = "\
Windows Boot Loader
-------------------
identifier              ..\\..\\System
";
        assert_eq!(parse_bcd_current_guid(traversal), None);
    }

    #[test]
    fn test_decode_bcd_boolean_bytes() {
        assert_eq!(decode_bcd_boolean_bytes(&[1]), Some("yes"));
        assert_eq!(decode_bcd_boolean_bytes(&[0]), Some("no"));
        assert_eq!(decode_bcd_boolean_bytes(&[0xFF]), Some("yes"));
        assert_eq!(decode_bcd_boolean_bytes(&[0, 1]), Some("yes"));
        assert_eq!(decode_bcd_boolean_bytes(&[0, 0, 0, 0]), Some("no"));
        assert_eq!(decode_bcd_boolean_bytes(&[]), None);

        let missing: Option<&[u8]> = None;
        assert_eq!(missing.and_then(decode_bcd_boolean_bytes), None);
    }

    #[test]
    fn test_bcd_boolean_element_id_mapping() {
        assert_eq!(
            bcd_boolean_element_id("disabledynamictick"),
            Some("260000a5")
        );
        assert_eq!(
            bcd_boolean_element_id("DisableDynamicTick"),
            Some("260000a5")
        );
        assert_eq!(bcd_boolean_element_id("useplatformclock"), None);
    }
}
