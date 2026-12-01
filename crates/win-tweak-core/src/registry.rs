use crate::error::{Result, TweakError};
use serde_json::Value;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

/// Alias for registry value type names (`"String"`, `"DWord"`, `"QWord"`, `"ExpandString"`, `"MultiString"`, `"Binary"`).
pub type RegValueKind = String;

#[inline]
fn strip_ascii_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

pub fn parse_registry_path(path: &str) -> Result<(RegKey, String)> {
    if path.contains('\0') {
        return Err(TweakError::Safety(
            "Registry path must not contain NUL bytes".to_string(),
        ));
    }

    let clean: Cow<'_, str> = if path.contains('/') {
        Cow::Owned(path.replace('/', "\\"))
    } else {
        Cow::Borrowed(path)
    };

    let rest: &str = strip_ascii_prefix_ci(&clean, "microsoft.powershell.core\\registry::")
        .or_else(|| strip_ascii_prefix_ci(&clean, "registry::"))
        .unwrap_or(&clean);

    let (root, sub_slice) = if let Some(s) = strip_ascii_prefix_ci(rest, "hkcu:\\")
        .or_else(|| strip_ascii_prefix_ci(rest, "hkcu\\"))
        .or_else(|| strip_ascii_prefix_ci(rest, "hkey_current_user\\"))
    {
        (RegKey::predef(HKEY_CURRENT_USER), s)
    } else if let Some(s) = strip_ascii_prefix_ci(rest, "hklm:\\")
        .or_else(|| strip_ascii_prefix_ci(rest, "hklm\\"))
        .or_else(|| strip_ascii_prefix_ci(rest, "hkey_local_machine\\"))
    {
        (RegKey::predef(HKEY_LOCAL_MACHINE), s)
    } else if rest.eq_ignore_ascii_case("hkcu:")
        || rest.eq_ignore_ascii_case("hkcu")
        || rest.eq_ignore_ascii_case("hkey_current_user")
    {
        (RegKey::predef(HKEY_CURRENT_USER), "")
    } else if rest.eq_ignore_ascii_case("hklm:")
        || rest.eq_ignore_ascii_case("hklm")
        || rest.eq_ignore_ascii_case("hkey_local_machine")
    {
        (RegKey::predef(HKEY_LOCAL_MACHINE), "")
    } else {
        return Err(TweakError::Registry(format!(
            "Not an allowed or recognized registry path: {}",
            path
        )));
    };

    let sub = sub_slice.trim_start_matches('\\').to_string();
    Ok((root, sub))
}

pub fn reg_key_exists(path: &str) -> bool {
    if let Ok((root, subpath)) = parse_registry_path(path) {
        root.open_subkey_with_flags(&subpath, KEY_READ).is_ok()
    } else {
        false
    }
}

/// Opens the registry key once and returns `(key_existed, Option<(kind, value)>)`.
pub fn reg_get_raw_with_key_status(
    path: &str,
    name: &str,
) -> Result<(bool, Option<(RegValueKind, Value)>)> {
    let (root, subpath) = parse_registry_path(path)?;
    let key = match root.open_subkey_with_flags(&subpath, KEY_READ) {
        Ok(k) => k,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                return Ok((false, None));
            }
            return Err(TweakError::Registry(format!(
                "Failed to open registry key {}: {}",
                path, e
            )));
        }
    };

    let raw_val = match key.get_raw_value(name) {
        Ok(v) => v,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                return Ok((true, None));
            }
            return Err(TweakError::Registry(format!(
                "Failed to read registry value {}\\{}: {}",
                path, name, e
            )));
        }
    };

    let (kind_str, json_val) = reg_value_to_kind_and_value(&raw_val);
    Ok((true, Some((kind_str, json_val))))
}

pub fn reg_get_raw(path: &str, name: &str) -> Result<Option<(String, Value)>> {
    Ok(reg_get_raw_with_key_status(path, name)?.1)
}

pub fn reg_value_to_kind_and_value(raw_val: &RegValue) -> (String, Value) {
    let kind_str = match raw_val.vtype {
        REG_SZ => "String",
        REG_EXPAND_SZ => "ExpandString",
        REG_DWORD => "DWord",
        REG_QWORD => "QWord",
        REG_MULTI_SZ => "MultiString",
        REG_BINARY => "Binary",
        _ => "Unknown",
    };

    let json_val = match raw_val.vtype {
        REG_DWORD => {
            if raw_val.bytes.len() >= 4 {
                let bytes: [u8; 4] = raw_val.bytes[0..4].try_into().unwrap_or([0; 4]);
                let num = u32::from_ne_bytes(bytes);
                Value::from(num)
            } else {
                Value::from(0)
            }
        }
        REG_QWORD => {
            if raw_val.bytes.len() >= 8 {
                let bytes: [u8; 8] = raw_val.bytes[0..8].try_into().unwrap_or([0; 8]);
                let num = u64::from_ne_bytes(bytes);
                Value::from(num)
            } else {
                Value::from(0)
            }
        }
        REG_SZ | REG_EXPAND_SZ => {
            let u16_slice: Vec<u16> = raw_val
                .bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[b0, b1]| u16::from_ne_bytes([b0, b1]))
                .collect();
            let mut s = String::from_utf16_lossy(&u16_slice);
            if let Some(nul_pos) = s.find('\0') {
                s.truncate(nul_pos);
            }
            Value::from(s)
        }
        REG_MULTI_SZ => {
            let u16_slice: Vec<u16> = raw_val
                .bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[b0, b1]| u16::from_ne_bytes([b0, b1]))
                .collect();
            let mut strings = Vec::new();
            for part in u16_slice.split(|&c| c == 0) {
                if !part.is_empty() {
                    strings.push(String::from_utf16_lossy(part));
                }
            }
            Value::from(strings)
        }
        REG_BINARY => {
            let array: Vec<Value> = raw_val.bytes.iter().copied().map(Value::from).collect();
            Value::Array(array)
        }
        _ => Value::Null,
    };

    (kind_str.to_string(), json_val)
}

pub fn reg_enum_values(path: &str) -> Result<Vec<(String, String, Value)>> {
    let (root, subpath) = parse_registry_path(path)?;
    let key = match root.open_subkey_with_flags(&subpath, KEY_READ) {
        Ok(k) => k,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                return Ok(Vec::new());
            }
            return Err(TweakError::Registry(format!(
                "Failed to open registry key for enumeration '{}': {}",
                path, e
            )));
        }
    };

    let mut result = Vec::new();
    for (name, reg_val) in key.enum_values().flatten() {
        let (kind, val) = reg_value_to_kind_and_value(&reg_val);
        result.push((name, kind, val));
    }
    Ok(result)
}

pub fn validate_mutable_registry_subpath(path: &str, subpath: &str) -> Result<()> {
    let trimmed = subpath.trim_matches('\\');
    if trimmed.is_empty() {
        return Err(TweakError::Safety(format!(
            "Refusing to mutate registry hive root directly: {}",
            path
        )));
    }
    let lower = trimmed.to_ascii_lowercase();
    let first_segment = lower.split('\\').next().unwrap_or("");
    if matches!(first_segment, "sam" | "security" | "hardware") {
        return Err(TweakError::Safety(format!(
            "Refusing to mutate protected kernel/security registry branch: {}",
            path
        )));
    }
    if !lower.contains('\\')
        && matches!(
            lower.as_str(),
            "software" | "system" | "control panel" | "sam" | "security" | "hardware"
        )
    {
        return Err(TweakError::Safety(format!(
            "Refusing to mutate top-level protected registry key directly: {}",
            path
        )));
    }
    Ok(())
}

fn encode_wide_nul_bytes(s: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((s.len() + 1) * 2);
    for w in OsStr::new(s).encode_wide() {
        bytes.extend_from_slice(&w.to_ne_bytes());
    }
    bytes.extend_from_slice(&0u16.to_ne_bytes());
    bytes
}

fn value_to_string_for_reg(value: &Value) -> Cow<'_, str> {
    if let Some(s) = value.as_str() {
        Cow::Borrowed(s)
    } else if let Some(n) = value.as_i64() {
        Cow::Owned(n.to_string())
    } else if let Some(n) = value.as_u64() {
        Cow::Owned(n.to_string())
    } else if let Some(b) = value.as_bool() {
        Cow::Borrowed(if b { "true" } else { "false" })
    } else {
        Cow::Borrowed("")
    }
}

pub fn reg_set_raw(path: &str, name: &str, value: &Value, kind: &str) -> Result<()> {
    if name.contains('\0') {
        return Err(TweakError::Safety(
            "Registry value name must not contain NUL bytes".to_string(),
        ));
    }
    let (root, subpath) = parse_registry_path(path)?;
    validate_mutable_registry_subpath(path, &subpath)?;
    let reg_val = encode_reg_value(path, name, value, kind)?;
    let (key, _) = root
        .create_subkey_with_flags(&subpath, KEY_WRITE | KEY_READ)
        .map_err(|e| TweakError::Registry(format!("Failed to create/open key {}: {}", path, e)))?;

    key.set_raw_value(name, &reg_val).map_err(|e| {
        TweakError::Registry(format!(
            "Failed to set registry value {}\\{}: {}",
            path, name, e
        ))
    })?;

    Ok(())
}

pub(crate) fn encode_reg_value(
    path: &str,
    name: &str,
    value: &Value,
    kind: &str,
) -> Result<RegValue> {
    let reg_val = match kind {
        "DWord" => {
            let checked = |n: i64| {
                if (i32::MIN as i64..=u32::MAX as i64).contains(&n) {
                    Ok(n as u32)
                } else {
                    Err(TweakError::Registry(format!(
                        "DWord out of range for {path} {name}"
                    )))
                }
            };
            let num = if let Some(b) = value.as_bool() {
                u32::from(b)
            } else if let Some(n) = value.as_i64() {
                checked(n)?
            } else if value.is_u64() {
                return Err(TweakError::Registry(format!(
                    "DWord out of range for {path} {name}"
                )));
            } else if let Some(s) = value.as_str() {
                let s = s.trim();
                if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16).map_err(|_| {
                        TweakError::Registry(format!(
                            "Invalid hexadecimal DWord value '{}' for {}\\{}",
                            s, path, name
                        ))
                    })?
                } else if let Ok(signed) = s.parse::<i64>() {
                    checked(signed)?
                } else {
                    s.parse::<u32>().map_err(|_| {
                        TweakError::Registry(format!(
                            "Invalid DWord value '{}' for {}\\{}",
                            s, path, name
                        ))
                    })?
                }
            } else {
                return Err(TweakError::Registry(format!(
                    "Unsupported JSON value {:?} for DWord {}\\{}",
                    value, path, name
                )));
            };
            RegValue {
                vtype: REG_DWORD,
                bytes: num.to_ne_bytes().to_vec(),
            }
        }
        "QWord" => {
            let num = if let Some(b) = value.as_bool() {
                u64::from(b)
            } else if let Some(n) = value.as_u64() {
                n
            } else if let Some(n) = value.as_i64() {
                n as u64
            } else if let Some(s) = value.as_str() {
                let s = s.trim();
                if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    u64::from_str_radix(hex, 16).map_err(|_| {
                        TweakError::Registry(format!(
                            "Invalid hexadecimal QWord value '{}' for {}\\{}",
                            s, path, name
                        ))
                    })?
                } else if let Ok(signed) = s.parse::<i64>() {
                    signed as u64
                } else {
                    s.parse::<u64>().map_err(|_| {
                        TweakError::Registry(format!(
                            "Invalid QWord value '{}' for {}\\{}",
                            s, path, name
                        ))
                    })?
                }
            } else {
                return Err(TweakError::Registry(format!(
                    "Unsupported JSON value {:?} for QWord {}\\{}",
                    value, path, name
                )));
            };
            RegValue {
                vtype: REG_QWORD,
                bytes: num.to_ne_bytes().to_vec(),
            }
        }
        "String" => {
            let s_str = value_to_string_for_reg(value);
            RegValue {
                vtype: REG_SZ,
                bytes: encode_wide_nul_bytes(&s_str),
            }
        }
        "ExpandString" => {
            let s_str = value_to_string_for_reg(value);
            RegValue {
                vtype: REG_EXPAND_SZ,
                bytes: encode_wide_nul_bytes(&s_str),
            }
        }
        "MultiString" => {
            let arr = value.as_array().ok_or_else(|| {
                TweakError::Registry("MultiString requires an array of strings".into())
            })?;
            let mut bytes = Vec::new();
            for item in arr {
                let text = item
                    .as_str()
                    .filter(|s| !s.contains('\0'))
                    .ok_or_else(|| TweakError::Registry("Invalid MultiString element".into()))?;
                bytes.extend(encode_wide_nul_bytes(text));
            }
            if arr.is_empty() {
                bytes.extend_from_slice(&[0, 0]);
            }
            bytes.extend_from_slice(&[0, 0]);
            RegValue {
                vtype: REG_MULTI_SZ,
                bytes,
            }
        }
        "Binary" => {
            let arr = value
                .as_array()
                .ok_or_else(|| TweakError::Registry("Binary requires an array of bytes".into()))?;
            let bytes = arr
                .iter()
                .map(|v| {
                    v.as_u64()
                        .and_then(|n| u8::try_from(n).ok())
                        .ok_or_else(|| TweakError::Registry("Invalid binary registry byte".into()))
                })
                .collect::<Result<Vec<_>>>()?;
            RegValue {
                vtype: REG_BINARY,
                bytes,
            }
        }
        _ => {
            return Err(TweakError::Registry(format!(
                "Unsupported registry type: {}",
                kind
            )))
        }
    };

    Ok(reg_val)
}

pub fn reg_remove_value(path: &str, name: &str) -> Result<()> {
    if name.contains('\0') {
        return Err(TweakError::Safety(
            "Registry value name must not contain NUL bytes".to_string(),
        ));
    }
    let (root, subpath) = parse_registry_path(path)?;
    validate_mutable_registry_subpath(path, &subpath)?;
    let key = match root.open_subkey_with_flags(&subpath, KEY_WRITE) {
        Ok(k) => k,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                return Ok(());
            }
            return Err(TweakError::Registry(format!(
                "Failed to open registry key for value deletion {}: {}",
                path, e
            )));
        }
    };
    match key.delete_value(name) {
        Ok(()) => Ok(()),
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(TweakError::Registry(format!(
                    "Failed to delete registry value {}\\{}: {}",
                    path, name, e
                )))
            }
        }
    }
}

pub fn reg_remove_key_if_empty(path: &str) -> Result<()> {
    let (root, subpath) = parse_registry_path(path)?;
    let trimmed = subpath.trim_matches('\\');
    if trimmed.is_empty() {
        return Ok(());
    }
    // Safety guard: Never delete top-level system root subkeys (e.g. "Software", "System", "Control Panel")
    if !trimmed.contains('\\') {
        let lower = trimmed.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "software" | "system" | "control panel" | "sam" | "security" | "hardware"
        ) {
            return Ok(());
        }
    }
    // Reject protected kernel/security branches (e.g. SAM\..., SECURITY\..., HARDWARE\...)
    validate_mutable_registry_subpath(path, trimmed)?;
    let key = match root.open_subkey_with_flags(trimmed, KEY_READ) {
        Ok(key) => key,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if key.enum_values().next().transpose()?.is_none()
        && key.enum_keys().next().transpose()?.is_none()
    {
        drop(key);
        match root.delete_subkey(trimmed) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
