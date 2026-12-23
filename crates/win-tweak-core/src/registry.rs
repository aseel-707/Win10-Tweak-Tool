use crate::error::{Result, TweakError};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
    WIN32_ERROR,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW, RegEnumKeyExW, RegEnumValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    KEY_READ, KEY_WRITE, REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ,
    REG_OPTION_NON_VOLATILE, REG_QWORD, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
};

/// Alias for registry value type names (`"String"`, `"DWord"`, `"QWord"`, `"ExpandString"`, `"MultiString"`, `"Binary"`).
pub type RegValueKind = String;

const MAX_RESIZE_RETRIES: usize = 16;
const MAX_ENUM_VALUE_NAME_CHARS: usize = 32_768;
const QUERY_STACK_BUF_SIZE: usize = 256;
const WIDE_STACK_CAP: usize = 128;

#[inline]
fn to_wide_nul(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

#[inline]
fn with_wide_nul<R>(s: &str, f: impl FnOnce(PCWSTR) -> R) -> R {
    if s.len() < WIDE_STACK_CAP {
        let mut buf = [0u16; WIDE_STACK_CAP];
        let mut idx = 0;
        for w in OsStr::new(s).encode_wide() {
            if idx + 1 >= WIDE_STACK_CAP {
                let wide = to_wide_nul(s);
                return f(PCWSTR(wide.as_ptr()));
            }
            buf[idx] = w;
            idx += 1;
        }
        buf[idx] = 0;
        f(PCWSTR(buf.as_ptr()))
    } else {
        let wide = to_wide_nul(s);
        f(PCWSTR(wide.as_ptr()))
    }
}

struct RawRegBytes {
    stack: [u8; QUERY_STACK_BUF_SIZE],
    len: usize,
    heap: Option<Vec<u8>>,
}

impl RawRegBytes {
    #[inline]
    fn from_stack(stack: [u8; QUERY_STACK_BUF_SIZE], len: usize) -> Self {
        Self {
            stack,
            len,
            heap: None,
        }
    }

    #[inline]
    fn from_heap(buf: Vec<u8>) -> Self {
        Self {
            stack: [0u8; QUERY_STACK_BUF_SIZE],
            len: 0,
            heap: Some(buf),
        }
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        match &self.heap {
            Some(v) => v.as_slice(),
            None => &self.stack[..self.len],
        }
    }

    #[cfg(test)]
    fn is_stack(&self) -> bool {
        self.heap.is_none()
    }
}

#[inline]
fn win32_to_io_error(err: WIN32_ERROR) -> std::io::Error {
    std::io::Error::from_raw_os_error(err.0 as i32)
}

/// RAII guard for opened/created Win32 `HKEY` handles.
pub(crate) struct OwnedRegKey(HKEY);

// Win32 HKEY handles are process-wide kernel handles and safe to send across threads.
unsafe impl Send for OwnedRegKey {}

impl OwnedRegKey {
    fn open(
        root: HKEY,
        subpath: &str,
        access: REG_SAM_FLAGS,
    ) -> std::result::Result<Self, WIN32_ERROR> {
        let mut handle = HKEY::default();
        let err = with_wide_nul(subpath, |wide_ptr| unsafe {
            RegOpenKeyExW(root, wide_ptr, 0, access, &mut handle)
        });
        if err == ERROR_SUCCESS {
            Ok(Self(handle))
        } else {
            Err(err)
        }
    }

    pub(crate) fn open_read(path: &str) -> Result<Option<Self>> {
        let (root, subpath) = parse_registry_path(path)?;
        match Self::open(root, &subpath, KEY_READ) {
            Ok(k) => Ok(Some(k)),
            Err(ERROR_FILE_NOT_FOUND) => Ok(None),
            Err(e) => Err(TweakError::Registry(format!(
                "Failed to open registry key {}: {}",
                path,
                win32_to_io_error(e)
            ))),
        }
    }

    pub(crate) fn query_value(
        &self,
        path: &str,
        name: &str,
    ) -> Result<Option<(RegValueKind, Value)>> {
        match query_raw_value(self.raw(), name) {
            Ok((vtype, bytes)) => reg_value_to_kind_and_value(vtype, bytes.as_slice()).map(Some),
            Err(ERROR_FILE_NOT_FOUND) => Ok(None),
            Err(e) => Err(TweakError::Registry(format!(
                "Failed to read registry value {}\\{}: {}",
                path,
                name,
                win32_to_io_error(e)
            ))),
        }
    }

    fn create(
        root: HKEY,
        subpath: &str,
        access: REG_SAM_FLAGS,
    ) -> std::result::Result<Self, WIN32_ERROR> {
        let mut handle = HKEY::default();
        let err = with_wide_nul(subpath, |wide_ptr| unsafe {
            RegCreateKeyExW(
                root,
                wide_ptr,
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                access,
                None,
                &mut handle,
                None,
            )
        });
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

impl Drop for OwnedRegKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn query_raw_value_with<F>(
    mut query_fn: F,
) -> std::result::Result<(REG_VALUE_TYPE, RawRegBytes), WIN32_ERROR>
where
    F: FnMut(&mut REG_VALUE_TYPE, &mut [u8], &mut u32) -> WIN32_ERROR,
{
    let mut vtype = REG_VALUE_TYPE::default();
    let mut stack_buf = [0u8; QUERY_STACK_BUF_SIZE];
    let mut data_len = QUERY_STACK_BUF_SIZE as u32;

    let err = query_fn(&mut vtype, &mut stack_buf, &mut data_len);
    if err == ERROR_SUCCESS {
        let actual_len = (data_len as usize).min(QUERY_STACK_BUF_SIZE);
        return Ok((vtype, RawRegBytes::from_stack(stack_buf, actual_len)));
    }
    if err != ERROR_MORE_DATA {
        return Err(err);
    }

    let initial_len = (data_len as usize).max(QUERY_STACK_BUF_SIZE.saturating_mul(2));
    let mut buf = vec![0u8; initial_len];
    for _ in 0..MAX_RESIZE_RETRIES {
        let mut len = buf.len() as u32;
        let err = query_fn(&mut vtype, &mut buf, &mut len);
        if err == ERROR_SUCCESS {
            buf.truncate((len as usize).min(buf.len()));
            return Ok((vtype, RawRegBytes::from_heap(buf)));
        }
        if err == ERROR_MORE_DATA {
            let new_len = (len as usize).max(buf.len().saturating_mul(2).max(1));
            buf.resize(new_len, 0);
            continue;
        }
        return Err(err);
    }

    Err(ERROR_MORE_DATA)
}

fn query_raw_value(
    hkey: HKEY,
    name: &str,
) -> std::result::Result<(REG_VALUE_TYPE, RawRegBytes), WIN32_ERROR> {
    with_wide_nul(name, |name_ptr| {
        query_raw_value_with(|vtype, buf, len| unsafe {
            RegQueryValueExW(
                hkey,
                name_ptr,
                None,
                Some(vtype),
                Some(buf.as_mut_ptr()),
                Some(len),
            )
        })
    })
}

fn has_any_value(hkey: HKEY) -> Result<bool> {
    let mut name_buf = [0u16; 256];
    let mut name_len = name_buf.len() as u32;
    let err = unsafe {
        RegEnumValueW(
            hkey,
            0,
            PWSTR(name_buf.as_mut_ptr()),
            &mut name_len,
            None,
            None,
            None,
            None,
        )
    };
    match err {
        ERROR_NO_MORE_ITEMS => Ok(false),
        ERROR_SUCCESS | ERROR_MORE_DATA => Ok(true),
        other => Err(win32_to_io_error(other).into()),
    }
}

fn has_any_subkey(hkey: HKEY) -> Result<bool> {
    let mut name_buf = [0u16; 256];
    let mut name_len = name_buf.len() as u32;
    let err = unsafe {
        RegEnumKeyExW(
            hkey,
            0,
            PWSTR(name_buf.as_mut_ptr()),
            &mut name_len,
            None,
            PWSTR::null(),
            None,
            None,
        )
    };
    match err {
        ERROR_NO_MORE_ITEMS => Ok(false),
        ERROR_SUCCESS | ERROR_MORE_DATA => Ok(true),
        other => Err(win32_to_io_error(other).into()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryHive {
    Hkcu,
    Hklm,
}

impl RegistryHive {
    /// Returns the uppercase canonical PowerShell-style hive prefix (`"HKCU:\\"` or `"HKLM:\\"`).
    #[inline]
    pub const fn canonical_prefix(self) -> &'static str {
        match self {
            Self::Hkcu => "HKCU:\\",
            Self::Hklm => "HKLM:\\",
        }
    }

    /// Returns the lowercase canonical PowerShell-style hive prefix (`"hkcu:\\"` or `"hklm:\\"`).
    #[inline]
    pub const fn canonical_prefix_lower(self) -> &'static str {
        match self {
            Self::Hkcu => "hkcu:\\",
            Self::Hklm => "hklm:\\",
        }
    }

    /// Returns the Win32 root `HKEY` handle for this hive.
    #[inline]
    pub const fn hkey(self) -> HKEY {
        match self {
            Self::Hkcu => HKEY_CURRENT_USER,
            Self::Hklm => HKEY_LOCAL_MACHINE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedRegistryPath<'a> {
    pub hive: RegistryHive,
    pub subpath: Cow<'a, str>,
}

#[inline]
pub(crate) fn strip_ascii_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Strips PowerShell registry provider prefixes (`Microsoft.PowerShell.Core\Registry::` or
/// `Registry::`) case-insensitively from a backslash-normalized registry path.
#[inline]
pub(crate) fn strip_registry_provider_prefix(clean: &str) -> &str {
    strip_ascii_prefix_ci(clean, "microsoft.powershell.core\\registry::")
        .or_else(|| strip_ascii_prefix_ci(clean, "registry::"))
        .unwrap_or(clean)
}

#[inline]
fn split_supported_hive(rest: &str) -> Option<(RegistryHive, &str)> {
    if let Some(s) = strip_ascii_prefix_ci(rest, "hkcu:\\")
        .or_else(|| strip_ascii_prefix_ci(rest, "hkcu\\"))
        .or_else(|| strip_ascii_prefix_ci(rest, "hkey_current_user\\"))
    {
        Some((RegistryHive::Hkcu, s))
    } else if let Some(s) = strip_ascii_prefix_ci(rest, "hklm:\\")
        .or_else(|| strip_ascii_prefix_ci(rest, "hklm\\"))
        .or_else(|| strip_ascii_prefix_ci(rest, "hkey_local_machine\\"))
    {
        Some((RegistryHive::Hklm, s))
    } else if rest.eq_ignore_ascii_case("hkcu:")
        || rest.eq_ignore_ascii_case("hkcu")
        || rest.eq_ignore_ascii_case("hkey_current_user")
    {
        Some((RegistryHive::Hkcu, ""))
    } else if rest.eq_ignore_ascii_case("hklm:")
        || rest.eq_ignore_ascii_case("hklm")
        || rest.eq_ignore_ascii_case("hkey_local_machine")
    {
        Some((RegistryHive::Hklm, ""))
    } else {
        None
    }
}

/// Shared registry path normalization helper.
///
/// Converts `/` to `\`, strips `Microsoft.PowerShell.Core\Registry::` and `Registry::` prefixes,
/// maps supported `HKCU` and `HKLM` aliases (including bare hive roots) to their canonical
/// `RegistryHive`, and trims leading and trailing backslashes from the subpath.
///
/// Returns `None` for unrecognized or unsupported hives.
pub fn normalize_registry_path(path: &str) -> Option<NormalizedRegistryPath<'_>> {
    if path.contains('/') {
        let clean = path.replace('/', "\\");
        let rest = strip_registry_provider_prefix(&clean);
        let (hive, sub_slice) = split_supported_hive(rest)?;
        let trimmed = sub_slice.trim_matches('\\');
        Some(NormalizedRegistryPath {
            hive,
            subpath: Cow::Owned(trimmed.to_string()),
        })
    } else {
        let rest = strip_registry_provider_prefix(path);
        let (hive, sub_slice) = split_supported_hive(rest)?;
        let trimmed = sub_slice.trim_matches('\\');
        Some(NormalizedRegistryPath {
            hive,
            subpath: Cow::Borrowed(trimmed),
        })
    }
}

pub fn parse_registry_path(path: &str) -> Result<(HKEY, String)> {
    if path.contains('\0') {
        return Err(TweakError::Safety(
            "Registry path must not contain NUL bytes".to_string(),
        ));
    }

    let normalized = normalize_registry_path(path).ok_or_else(|| {
        TweakError::Registry(format!(
            "Not an allowed or recognized registry path: {}",
            path
        ))
    })?;

    Ok((normalized.hive.hkey(), normalized.subpath.into_owned()))
}

pub fn reg_key_exists(path: &str) -> bool {
    if let Ok((root, subpath)) = parse_registry_path(path) {
        OwnedRegKey::open(root, &subpath, KEY_READ).is_ok()
    } else {
        false
    }
}

/// Returns `true` when the key exists but this process is not allowed to read it.
pub(crate) fn reg_key_read_denied(path: &str) -> bool {
    parse_registry_path(path).is_ok_and(|(root, subpath)| {
        matches!(
            OwnedRegKey::open(root, &subpath, KEY_READ),
            Err(ERROR_ACCESS_DENIED)
        )
    })
}

/// Opens the registry key once and returns `(key_existed, Option<(kind, value)>)`.
pub fn reg_get_raw_with_key_status(
    path: &str,
    name: &str,
) -> Result<(bool, Option<(RegValueKind, Value)>)> {
    let (root, subpath) = parse_registry_path(path)?;
    let key = match OwnedRegKey::open(root, &subpath, KEY_READ) {
        Ok(k) => k,
        Err(ERROR_FILE_NOT_FOUND) => return Ok((false, None)),
        Err(e) => {
            return Err(TweakError::Registry(format!(
                "Failed to open registry key {}: {}",
                path,
                win32_to_io_error(e)
            )));
        }
    };

    let (vtype, bytes) = match query_raw_value(key.raw(), name) {
        Ok(v) => v,
        Err(ERROR_FILE_NOT_FOUND) => return Ok((true, None)),
        Err(e) => {
            return Err(TweakError::Registry(format!(
                "Failed to read registry value {}\\{}: {}",
                path,
                name,
                win32_to_io_error(e)
            )));
        }
    };

    let (kind_str, json_val) =
        reg_value_to_kind_and_value(vtype, bytes.as_slice()).map_err(|err| {
            let detail = match err {
                TweakError::Registry(msg) => msg,
                other => other.to_string(),
            };
            TweakError::Registry(format!(
                "Failed to decode registry value {}\\{}: {}",
                path, name, detail
            ))
        })?;
    Ok((true, Some((kind_str, json_val))))
}

pub fn reg_get_raw(path: &str, name: &str) -> Result<Option<(String, Value)>> {
    Ok(reg_get_raw_with_key_status(path, name)?.1)
}

enum CachedRegKey {
    Open(OwnedRegKey),
    NotFound,
}

type CachedRegReadResult = (bool, Option<(RegValueKind, Value)>);

/// Scan-scoped read-only registry cache that deduplicates `RegOpenKeyExW` handle opens
/// by normalized `(HKEY, subpath)` and `RegQueryValueExW` reads by canonical `(path, name)`.
///
/// Must only be used for read-only scans and dry-run diffs, and dropped when the scan ends.
/// Never use this cache for post-write verification reads.
#[derive(Default)]
pub struct RegistryReadCache {
    keys: HashMap<(usize, String), CachedRegKey>,
    values: HashMap<(String, String), CachedRegReadResult>,
}

impl RegistryReadCache {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    fn key_cache_id(root: HKEY, subpath: &str) -> (usize, String) {
        (
            root.0 as usize,
            subpath.trim_matches('\\').to_ascii_lowercase(),
        )
    }

    /// Reads `(key_existed, Option<(kind, value)>)` through the scan-scoped cache.
    pub fn get_raw_with_key_status(
        &mut self,
        path: &str,
        name: &str,
    ) -> Result<CachedRegReadResult> {
        let (root, subpath) = parse_registry_path(path)?;
        let value_id = crate::models::registry_value_identity(path, name);
        if let Some(cached) = self.values.get(&value_id) {
            return Ok(cached.clone());
        }

        let key_id = Self::key_cache_id(root, &subpath);
        if !self.keys.contains_key(&key_id) {
            match OwnedRegKey::open(root, &subpath, KEY_READ) {
                Ok(key) => {
                    self.keys.insert(key_id.clone(), CachedRegKey::Open(key));
                }
                Err(ERROR_FILE_NOT_FOUND) => {
                    self.keys.insert(key_id.clone(), CachedRegKey::NotFound);
                }
                Err(e) => {
                    return Err(TweakError::Registry(format!(
                        "Failed to open registry key {}: {}",
                        path,
                        win32_to_io_error(e)
                    )));
                }
            }
        }

        let result = match self.keys.get(&key_id) {
            Some(CachedRegKey::NotFound) => (false, None),
            Some(CachedRegKey::Open(key)) => match query_raw_value(key.raw(), name) {
                Ok((vtype, bytes)) => (
                    true,
                    Some(reg_value_to_kind_and_value(vtype, bytes.as_slice())?),
                ),
                Err(ERROR_FILE_NOT_FOUND) => (true, None),
                Err(e) => {
                    return Err(TweakError::Registry(format!(
                        "Failed to read registry value {}\\{}: {}",
                        path,
                        name,
                        win32_to_io_error(e)
                    )));
                }
            },
            None => unreachable!("key_id was just inserted"),
        };

        self.values.insert(value_id, result.clone());
        Ok(result)
    }

    /// Reads `Option<(kind, value)>` through the scan-scoped cache.
    pub fn get_raw(&mut self, path: &str, name: &str) -> Result<Option<(RegValueKind, Value)>> {
        Ok(self.get_raw_with_key_status(path, name)?.1)
    }

    #[cfg(test)]
    pub(crate) fn cached_key_count(&self) -> usize {
        self.keys.len()
    }

    #[cfg(test)]
    pub(crate) fn cached_value_count(&self) -> usize {
        self.values.len()
    }

    #[cfg(test)]
    pub(crate) fn insert_test_value(
        &mut self,
        path: &str,
        name: &str,
        result: CachedRegReadResult,
    ) {
        let value_id = crate::models::registry_value_identity(path, name);
        self.values.insert(value_id, result);
    }
}

pub fn reg_value_to_kind_and_value(vtype: REG_VALUE_TYPE, bytes: &[u8]) -> Result<(String, Value)> {
    let (kind_str, json_val) = match vtype {
        REG_DWORD => {
            let raw: [u8; 4] = bytes.try_into().map_err(|_| {
                TweakError::Registry(format!(
                    "Invalid REG_DWORD byte length: expected 4, got {}",
                    bytes.len()
                ))
            })?;
            ("DWord", Value::from(u32::from_ne_bytes(raw)))
        }
        REG_QWORD => {
            let raw: [u8; 8] = bytes.try_into().map_err(|_| {
                TweakError::Registry(format!(
                    "Invalid REG_QWORD byte length: expected 8, got {}",
                    bytes.len()
                ))
            })?;
            ("QWord", Value::from(u64::from_ne_bytes(raw)))
        }
        REG_SZ | REG_EXPAND_SZ => {
            let kind_str = if vtype == REG_SZ {
                "String"
            } else {
                "ExpandString"
            };
            let u16_slice: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[b0, b1]| u16::from_ne_bytes([b0, b1]))
                .collect();
            let mut s = String::from_utf16_lossy(&u16_slice);
            if let Some(nul_pos) = s.find('\0') {
                s.truncate(nul_pos);
            }
            (kind_str, Value::from(s))
        }
        REG_MULTI_SZ => {
            let u16_slice: Vec<u16> = bytes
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
            ("MultiString", Value::from(strings))
        }
        REG_BINARY => {
            let array: Vec<Value> = bytes.iter().copied().map(Value::from).collect();
            ("Binary", Value::Array(array))
        }
        _ => {
            return Err(TweakError::Registry(format!(
                "Unsupported registry value type: {}",
                vtype.0
            )));
        }
    };

    Ok((kind_str.to_string(), json_val))
}

pub fn reg_enum_values(path: &str) -> Result<Vec<(String, String, Value)>> {
    let (root, subpath) = parse_registry_path(path)?;
    let key = match OwnedRegKey::open(root, &subpath, KEY_READ) {
        Ok(k) => k,
        Err(ERROR_FILE_NOT_FOUND) => return Ok(Vec::new()),
        Err(e) => {
            return Err(TweakError::Registry(format!(
                "Failed to open registry key for enumeration '{}': {}",
                path,
                win32_to_io_error(e)
            )));
        }
    };

    let mut result = Vec::new();
    let mut name_buf = vec![0u16; 256];
    let mut data_buf = vec![0u8; 256];
    let mut index: u32 = 0;

    loop {
        let mut retries = 0usize;
        loop {
            let mut name_len = name_buf.len() as u32;
            let mut data_len = data_buf.len() as u32;
            let mut raw_type: u32 = 0;

            let err = unsafe {
                RegEnumValueW(
                    key.raw(),
                    index,
                    PWSTR(name_buf.as_mut_ptr()),
                    &mut name_len,
                    None,
                    Some(&mut raw_type),
                    Some(data_buf.as_mut_ptr()),
                    Some(&mut data_len),
                )
            };

            if err == ERROR_SUCCESS {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                if let Ok((kind, val)) = reg_value_to_kind_and_value(
                    REG_VALUE_TYPE(raw_type),
                    &data_buf[..data_len as usize],
                ) {
                    result.push((name, kind, val));
                }
                index = index.saturating_add(1);
                break;
            }
            if err == ERROR_NO_MORE_ITEMS {
                return Ok(result);
            }
            if err == ERROR_MORE_DATA && retries < MAX_RESIZE_RETRIES {
                retries += 1;
                let mut grew = false;
                if (data_len as usize) > data_buf.len() {
                    data_buf.resize(data_len as usize, 0);
                    grew = true;
                }
                if !grew && name_buf.len() < MAX_ENUM_VALUE_NAME_CHARS {
                    let new_len = (name_buf.len().saturating_mul(2)).min(MAX_ENUM_VALUE_NAME_CHARS);
                    name_buf.resize(new_len, 0);
                    grew = true;
                }
                if grew {
                    continue;
                }
            }

            // Skip individual unreadable entry (matching previous enum_values().flatten() behavior)
            index = index.saturating_add(1);
            break;
        }
    }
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

pub fn reg_values_equivalent(cur_kind: &str, prop_kind: &str, cur: &Value, prop: &Value) -> bool {
    if !cur_kind.eq_ignore_ascii_case(prop_kind) {
        return false;
    }
    if cur == prop {
        return true;
    }
    if prop_kind.eq_ignore_ascii_case("DWord") {
        let parse_u32 = |v: &Value| -> Option<u32> {
            if let Some(n) = v.as_u64() {
                Some(n as u32)
            } else if let Some(n) = v.as_i64() {
                Some(n as u32)
            } else if let Some(b) = v.as_bool() {
                Some(if b { 1 } else { 0 })
            } else if let Some(s) = v.as_str() {
                if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Ok(signed) = s.parse::<i64>() {
                    Some(signed as u32)
                } else {
                    s.parse::<u32>().ok()
                }
            } else {
                None
            }
        };
        match (parse_u32(cur), parse_u32(prop)) {
            (Some(c), Some(p)) => c == p,
            _ => false,
        }
    } else if prop_kind.eq_ignore_ascii_case("QWord") {
        let parse_u64 = |v: &Value| -> Option<u64> {
            if let Some(n) = v.as_u64() {
                Some(n)
            } else if let Some(n) = v.as_i64() {
                Some(n as u64)
            } else if let Some(b) = v.as_bool() {
                Some(if b { 1 } else { 0 })
            } else if let Some(s) = v.as_str() {
                if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    u64::from_str_radix(hex, 16).ok()
                } else if let Ok(signed) = s.parse::<i64>() {
                    Some(signed as u64)
                } else {
                    s.parse::<u64>().ok()
                }
            } else {
                None
            }
        };
        match (parse_u64(cur), parse_u64(prop)) {
            (Some(c), Some(p)) => c == p,
            _ => false,
        }
    } else if prop_kind.eq_ignore_ascii_case("String")
        || prop_kind.eq_ignore_ascii_case("ExpandString")
    {
        let coerce_str = |v: &Value| -> Option<String> {
            if let Some(s) = v.as_str() {
                Some(s.split('\0').next().unwrap_or("").to_string())
            } else if let Some(n) = v.as_i64() {
                Some(n.to_string())
            } else if let Some(n) = v.as_u64() {
                Some(n.to_string())
            } else {
                v.as_bool().map(|b| b.to_string())
            }
        };
        match (cur.as_str(), coerce_str(prop)) {
            (Some(c), Some(p)) => c.split('\0').next().unwrap_or("") == p,
            _ => false,
        }
    } else {
        false
    }
}

/// Classifies a registry or service write failure or post-write read-back mismatch
/// into a structured `WriteBlockCause` (Group Policy, Defender Tamper Protection,
/// insufficient privileges, or generic OS revert).
pub fn classify_write_block(
    target_path: &str,
    win32_code: Option<u32>,
    is_mismatch: bool,
    elevated: bool,
) -> crate::models::WriteBlockCause {
    use crate::models::WriteBlockCause;
    let lower = target_path.to_ascii_lowercase().replace('/', "\\");
    if lower.contains("\\windows defender")
        || lower.contains("\\windefend")
        || lower.contains("\\wdnis")
        || lower.contains("\\real-time protection")
        || lower.contains("\\exploit guard")
        || lower.contains("\\deviceguard")
    {
        return WriteBlockCause::DefenderTamperProtection;
    }
    if lower.contains("\\policies\\") {
        if !is_mismatch && win32_code == Some(ERROR_ACCESS_DENIED.0) && !elevated {
            return WriteBlockCause::InsufficientPrivileges;
        }
        return WriteBlockCause::GroupPolicy;
    }
    if win32_code == Some(ERROR_ACCESS_DENIED.0) {
        return WriteBlockCause::InsufficientPrivileges;
    }
    if is_mismatch {
        WriteBlockCause::RevertedByOs
    } else {
        WriteBlockCause::InsufficientPrivileges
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
    let (vtype, bytes) = encode_reg_value(path, name, value, kind)?;
    let target = format!("{path}\\{name}");
    let key = OwnedRegKey::create(root, &subpath, KEY_WRITE | KEY_READ).map_err(|e| {
        if e == ERROR_ACCESS_DENIED {
            let cause = classify_write_block(path, Some(e.0), false, crate::is_elevated());
            TweakError::WriteBlocked {
                cause,
                target: target.clone(),
                detail: format!(
                    "Access denied opening/creating key {} ({})",
                    path,
                    cause.description_en()
                ),
            }
        } else {
            TweakError::Registry(format!(
                "Failed to create/open key {}: {}",
                path,
                win32_to_io_error(e)
            ))
        }
    })?;

    let name_wide = to_wide_nul(name);
    let err = unsafe {
        RegSetValueExW(
            key.raw(),
            PCWSTR(name_wide.as_ptr()),
            0,
            vtype,
            Some(&bytes),
        )
    };
    if err != ERROR_SUCCESS {
        if err == ERROR_ACCESS_DENIED {
            let cause = classify_write_block(path, Some(err.0), false, crate::is_elevated());
            return Err(TweakError::WriteBlocked {
                cause,
                target,
                detail: format!(
                    "Access denied writing {} ({})",
                    name,
                    cause.description_en()
                ),
            });
        }
        return Err(TweakError::Registry(format!(
            "Failed to set registry value {}\\{}: {}",
            path,
            name,
            win32_to_io_error(err)
        )));
    }

    // Post-write read-back verification to detect silent reverts by Group Policy,
    // Defender Tamper Protection, or Windows OS policies.
    match query_raw_value(key.raw(), name) {
        Ok((read_vtype, read_bytes)) => {
            let (read_kind, read_val) =
                match reg_value_to_kind_and_value(read_vtype, read_bytes.as_slice()) {
                    Ok(decoded) => decoded,
                    Err(decode_err) => {
                        let cause = classify_write_block(path, None, true, crate::is_elevated());
                        return Err(TweakError::WriteBlocked {
                            cause,
                            target,
                            detail: format!(
                                "{} could not be decoded after write ({}): {}",
                                name,
                                cause.description_en(),
                                decode_err
                            ),
                        });
                    }
                };
            if !reg_values_equivalent(&read_kind, kind, &read_val, value) {
                let cause = classify_write_block(path, None, true, crate::is_elevated());
                return Err(TweakError::WriteBlocked {
                    cause,
                    target,
                    detail: format!(
                        "{} reverted by {} (expected {}, read back {})",
                        name,
                        cause.description_en(),
                        value,
                        read_val
                    ),
                });
            }
        }
        Err(read_err) => {
            let cause = classify_write_block(path, Some(read_err.0), true, crate::is_elevated());
            return Err(TweakError::WriteBlocked {
                cause,
                target,
                detail: format!(
                    "{} could not be read back after write ({}): {}",
                    name,
                    cause.description_en(),
                    win32_to_io_error(read_err)
                ),
            });
        }
    }

    Ok(())
}

pub(crate) fn encode_reg_value(
    path: &str,
    name: &str,
    value: &Value,
    kind: &str,
) -> Result<(REG_VALUE_TYPE, Vec<u8>)> {
    let encoded = match kind {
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
            (REG_DWORD, num.to_ne_bytes().to_vec())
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
            (REG_QWORD, num.to_ne_bytes().to_vec())
        }
        "String" => {
            let s_str = value_to_string_for_reg(value);
            (REG_SZ, encode_wide_nul_bytes(&s_str))
        }
        "ExpandString" => {
            let s_str = value_to_string_for_reg(value);
            (REG_EXPAND_SZ, encode_wide_nul_bytes(&s_str))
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
            (REG_MULTI_SZ, bytes)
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
            (REG_BINARY, bytes)
        }
        _ => {
            return Err(TweakError::Registry(format!(
                "Unsupported registry type '{}' for {}\\{}",
                kind, path, name
            )))
        }
    };

    Ok(encoded)
}

pub fn reg_remove_value(path: &str, name: &str) -> Result<()> {
    if name.contains('\0') {
        return Err(TweakError::Safety(
            "Registry value name must not contain NUL bytes".to_string(),
        ));
    }
    let (root, subpath) = parse_registry_path(path)?;
    validate_mutable_registry_subpath(path, &subpath)?;
    let key = match OwnedRegKey::open(root, &subpath, KEY_WRITE) {
        Ok(k) => k,
        Err(ERROR_FILE_NOT_FOUND) => return Ok(()),
        Err(e) => {
            return Err(TweakError::Registry(format!(
                "Failed to open registry key for value deletion {}: {}",
                path,
                win32_to_io_error(e)
            )));
        }
    };
    let name_wide = to_wide_nul(name);
    let err = unsafe { RegDeleteValueW(key.raw(), PCWSTR(name_wide.as_ptr())) };
    match err {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        other => Err(TweakError::Registry(format!(
            "Failed to delete registry value {}\\{}: {}",
            path,
            name,
            win32_to_io_error(other)
        ))),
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
    let key = match OwnedRegKey::open(root, trimmed, KEY_READ) {
        Ok(key) => key,
        Err(ERROR_FILE_NOT_FOUND) => return Ok(()),
        Err(e) => return Err(win32_to_io_error(e).into()),
    };
    if !has_any_value(key.raw())? && !has_any_subkey(key.raw())? {
        drop(key);
        let trimmed_wide = to_wide_nul(trimmed);
        let err = unsafe { RegDeleteKeyW(root, PCWSTR(trimmed_wide.as_ptr())) };
        match err {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => (),
            other => return Err(win32_to_io_error(other).into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_parse_registry_path_hives_and_nul() {
        let (root, sub) = parse_registry_path("HKCU:\\Software\\Test").unwrap();
        assert_eq!(root, HKEY_CURRENT_USER);
        assert_eq!(sub, "Software\\Test");

        let (root, sub) = parse_registry_path(
            "Microsoft.PowerShell.Core\\Registry::HKLM/System/CurrentControlSet",
        )
        .unwrap();
        assert_eq!(root, HKEY_LOCAL_MACHINE);
        assert_eq!(sub, "System\\CurrentControlSet");

        let (root, sub) = parse_registry_path("HKCU:").unwrap();
        assert_eq!(root, HKEY_CURRENT_USER);
        assert_eq!(sub, "");

        assert!(matches!(
            parse_registry_path("HKCU:\\Software\\Bad\0Key"),
            Err(TweakError::Safety(_))
        ));
    }

    #[test]
    fn test_normalize_registry_path_aliases_bare_roots_and_trailing_slashes() {
        for path in [
            r"HKLM:\Software\Test",
            r"HKLM\Software\Test",
            r"HKEY_LOCAL_MACHINE\Software\Test",
            r"HKLM:/Software/Test/",
            r"Registry::HKEY_LOCAL_MACHINE\Software\Test\",
            r"Microsoft.PowerShell.Core\Registry::HKEY_LOCAL_MACHINE\Software\Test",
            r"Microsoft.PowerShell.Core/Registry::HKLM:/Software/Test///",
        ] {
            let norm = normalize_registry_path(path).expect(path);
            assert_eq!(norm.hive, RegistryHive::Hklm);
            assert_eq!(norm.subpath.as_ref(), r"Software\Test");
            let (root, sub) = parse_registry_path(path).unwrap();
            assert_eq!(root, HKEY_LOCAL_MACHINE);
            assert_eq!(sub, r"Software\Test");
        }

        for path in [
            r"HKCU:\Software\Test",
            r"HKCU\Software\Test",
            r"HKEY_CURRENT_USER\Software\Test",
            r"HKCU:/Software/Test/",
            r"Registry::HKEY_CURRENT_USER\Software\Test\",
            r"Microsoft.PowerShell.Core\Registry::HKEY_CURRENT_USER\Software\Test",
        ] {
            let norm = normalize_registry_path(path).expect(path);
            assert_eq!(norm.hive, RegistryHive::Hkcu);
            assert_eq!(norm.subpath.as_ref(), r"Software\Test");
            let (root, sub) = parse_registry_path(path).unwrap();
            assert_eq!(root, HKEY_CURRENT_USER);
            assert_eq!(sub, r"Software\Test");
        }

        for root_path in [
            "HKCU",
            "HKCU:",
            r"HKCU:\",
            r"HKCU\",
            "HKEY_CURRENT_USER",
            r"HKEY_CURRENT_USER\",
        ] {
            let norm = normalize_registry_path(root_path).expect(root_path);
            assert_eq!(norm.hive, RegistryHive::Hkcu);
            assert_eq!(norm.subpath.as_ref(), "");
        }

        for root_path in [
            "HKLM",
            "HKLM:",
            r"HKLM:\",
            r"HKLM\",
            "HKEY_LOCAL_MACHINE",
            r"HKEY_LOCAL_MACHINE\",
        ] {
            let norm = normalize_registry_path(root_path).expect(root_path);
            assert_eq!(norm.hive, RegistryHive::Hklm);
            assert_eq!(norm.subpath.as_ref(), "");
        }

        for unsupported in [
            r"HKCR:\.exe",
            r"HKU\.DEFAULT",
            r"HKCC\System",
            r"HKLM::\Software\Test",
            "",
        ] {
            assert!(normalize_registry_path(unsupported).is_none());
        }
    }

    #[test]
    fn test_encode_decode_roundtrip_all_types() {
        let cases = [
            ("DWord", json!(42), REG_DWORD, json!(42u32)),
            (
                "QWord",
                json!(9_876_543_210u64),
                REG_QWORD,
                json!(9_876_543_210u64),
            ),
            ("String", json!("Hello"), REG_SZ, json!("Hello")),
            (
                "ExpandString",
                json!("%SystemRoot%\\System32"),
                REG_EXPAND_SZ,
                json!("%SystemRoot%\\System32"),
            ),
            (
                "MultiString",
                json!(["one", "two"]),
                REG_MULTI_SZ,
                json!(["one", "two"]),
            ),
            ("MultiString", json!([]), REG_MULTI_SZ, json!([])),
            ("Binary", json!([1, 2, 255]), REG_BINARY, json!([1, 2, 255])),
        ];

        for (kind, input, expected_type, expected_decoded) in cases {
            let (vtype, bytes) =
                encode_reg_value("HKCU:\\Software\\Test", "Val", &input, kind).unwrap();
            assert_eq!(vtype, expected_type);
            let (decoded_kind, decoded_val) = reg_value_to_kind_and_value(vtype, &bytes).unwrap();
            assert_eq!(decoded_kind, kind);
            assert_eq!(decoded_val, expected_decoded);
        }
    }

    #[test]
    fn test_reg_value_to_kind_and_value_rejects_unsupported_types() {
        use windows::Win32::System::Registry::{
            REG_DWORD_BIG_ENDIAN, REG_LINK, REG_NONE, REG_RESOURCE_LIST,
        };

        for unsupported in [
            REG_NONE,
            REG_LINK,
            REG_DWORD_BIG_ENDIAN,
            REG_RESOURCE_LIST,
            REG_VALUE_TYPE(999),
        ] {
            let err = reg_value_to_kind_and_value(unsupported, &[1, 2, 3, 4]).unwrap_err();
            assert!(
                matches!(err, TweakError::Registry(ref msg) if msg.contains("Unsupported registry value type")),
                "expected Registry error for {:?}, got {:?}",
                unsupported,
                err
            );
        }
    }

    #[test]
    fn test_reg_value_to_kind_and_value_rejects_malformed_numeric_lengths() {
        for bad_dword in [
            &[][..],
            &[1, 2][..],
            &[1, 2, 3][..],
            &[1, 2, 3, 4, 5][..],
            &[0; 8][..],
        ] {
            let err = reg_value_to_kind_and_value(REG_DWORD, bad_dword).unwrap_err();
            assert!(
                matches!(err, TweakError::Registry(ref msg) if msg.contains("Invalid REG_DWORD byte length")),
                "expected REG_DWORD length error for len {}, got {:?}",
                bad_dword.len(),
                err
            );
        }

        for bad_qword in [
            &[][..],
            &[1, 2, 3, 4][..],
            &[1, 2, 3, 4, 5, 6, 7][..],
            &[1, 2, 3, 4, 5, 6, 7, 8, 9][..],
            &[0; 16][..],
        ] {
            let err = reg_value_to_kind_and_value(REG_QWORD, bad_qword).unwrap_err();
            assert!(
                matches!(err, TweakError::Registry(ref msg) if msg.contains("Invalid REG_QWORD byte length")),
                "expected REG_QWORD length error for len {}, got {:?}",
                bad_qword.len(),
                err
            );
        }
    }

    #[test]
    fn test_encode_reg_value_rejects_unknown_kind_with_context() {
        let err =
            encode_reg_value("HKCU:\\Software\\Test", "Val", &Value::Null, "Unknown").unwrap_err();
        match err {
            TweakError::Registry(msg) => {
                assert!(msg.contains("Unsupported registry type"), "msg: {msg}");
                assert!(msg.contains("Unknown"), "msg: {msg}");
                assert!(msg.contains("HKCU:\\Software\\Test"), "msg: {msg}");
                assert!(msg.contains("Val"), "msg: {msg}");
            }
            other => panic!("expected TweakError::Registry, got {:?}", other),
        }
    }

    #[test]
    fn test_reg_values_equivalent_string_nul_truncation() {
        assert!(reg_values_equivalent(
            "String",
            "String",
            &json!("Hello"),
            &json!("Hello\0World"),
        ));
        assert!(reg_values_equivalent(
            "String",
            "String",
            &json!(""),
            &json!("\0Trailing"),
        ));
        assert!(reg_values_equivalent(
            "String",
            "String",
            &json!("Hello\0A"),
            &json!("Hello\0B"),
        ));
        assert!(!reg_values_equivalent(
            "String",
            "String",
            &json!("Hello"),
            &json!("World\0Hello"),
        ));

        assert!(reg_values_equivalent(
            "ExpandString",
            "ExpandString",
            &json!("%SystemRoot%\\System32"),
            &json!("%SystemRoot%\\System32\0extra"),
        ));
        assert!(!reg_values_equivalent(
            "ExpandString",
            "ExpandString",
            &json!("%SystemRoot%\\System32"),
            &json!("%ProgramFiles%\0System32"),
        ));
    }

    fn mock_query_from_bytes(
        vtype: REG_VALUE_TYPE,
        payload: &[u8],
    ) -> impl FnMut(&mut REG_VALUE_TYPE, &mut [u8], &mut u32) -> WIN32_ERROR + '_ {
        move |out_type, buf, len| {
            *out_type = vtype;
            let needed = payload.len() as u32;
            if (*len as usize) < payload.len() {
                *len = needed;
                return ERROR_MORE_DATA;
            }
            buf[..payload.len()].copy_from_slice(payload);
            *len = needed;
            ERROR_SUCCESS
        }
    }

    #[test]
    fn test_query_raw_value_stack_fast_path_all_types() {
        let sz_no_nul: Vec<u8> = "Hello"
            .encode_utf16()
            .flat_map(|w| w.to_ne_bytes())
            .collect();
        let sz_embedded_nul: Vec<u8> = "Hello\0Hidden\0"
            .encode_utf16()
            .flat_map(|w| w.to_ne_bytes())
            .collect();
        let expand_no_nul: Vec<u8> = "%SystemRoot%\\System32"
            .encode_utf16()
            .flat_map(|w| w.to_ne_bytes())
            .collect();

        let cases: Vec<(REG_VALUE_TYPE, Vec<u8>, &str, Value)> = vec![
            (
                REG_DWORD,
                42u32.to_ne_bytes().to_vec(),
                "DWord",
                json!(42u32),
            ),
            (
                REG_QWORD,
                9_876_543_210u64.to_ne_bytes().to_vec(),
                "QWord",
                json!(9_876_543_210u64),
            ),
            (
                REG_SZ,
                encode_wide_nul_bytes("ShortString"),
                "String",
                json!("ShortString"),
            ),
            (REG_SZ, sz_no_nul, "String", json!("Hello")),
            (REG_SZ, sz_embedded_nul, "String", json!("Hello")),
            (
                REG_EXPAND_SZ,
                encode_wide_nul_bytes("%SystemRoot%\\System32"),
                "ExpandString",
                json!("%SystemRoot%\\System32"),
            ),
            (
                REG_EXPAND_SZ,
                expand_no_nul,
                "ExpandString",
                json!("%SystemRoot%\\System32"),
            ),
            (
                REG_MULTI_SZ,
                encode_reg_value(
                    "HKCU:\\Software\\Test",
                    "M",
                    &json!(["a", "b"]),
                    "MultiString",
                )
                .unwrap()
                .1,
                "MultiString",
                json!(["a", "b"]),
            ),
            (
                REG_BINARY,
                vec![0u8, 1, 2, 255],
                "Binary",
                json!([0, 1, 2, 255]),
            ),
            (REG_BINARY, Vec::new(), "Binary", json!([])),
        ];

        for (vtype, payload, expected_kind, expected_val) in cases {
            assert!(payload.len() <= QUERY_STACK_BUF_SIZE);
            let mut calls = 0usize;
            let mut inner = mock_query_from_bytes(vtype, &payload);
            let (out_type, raw) = query_raw_value_with(|t, b, l| {
                calls += 1;
                inner(t, b, l)
            })
            .unwrap();

            assert_eq!(calls, 1, "values <= 256 bytes must finish in one syscall");
            assert!(raw.is_stack(), "values <= 256 bytes must stay on the stack");
            assert_eq!(out_type, vtype);
            let (kind, val) = reg_value_to_kind_and_value(out_type, raw.as_slice()).unwrap();
            assert_eq!(kind, expected_kind);
            assert_eq!(val, expected_val);
        }
    }

    #[test]
    fn test_query_raw_value_heap_fallback_on_more_data() {
        let long_str = "X".repeat(200); // 400+ UTF-16 bytes (> 256)
        let long_expand_no_nul: Vec<u8> = format!("%SystemRoot%\\{}", "A".repeat(180))
            .encode_utf16()
            .flat_map(|w| w.to_ne_bytes())
            .collect();
        let long_binary: Vec<u8> = (0..300).map(|i| (i % 251) as u8).collect();
        let long_multi = encode_reg_value(
            "HKCU:\\Software\\Test",
            "M",
            &json!(["A".repeat(80), "B".repeat(80)]),
            "MultiString",
        )
        .unwrap()
        .1;

        let cases: Vec<(REG_VALUE_TYPE, Vec<u8>, &str, Value)> = vec![
            (
                REG_SZ,
                encode_wide_nul_bytes(&long_str),
                "String",
                json!(long_str),
            ),
            (
                REG_EXPAND_SZ,
                long_expand_no_nul,
                "ExpandString",
                json!(format!("%SystemRoot%\\{}", "A".repeat(180))),
            ),
            (
                REG_MULTI_SZ,
                long_multi,
                "MultiString",
                json!(["A".repeat(80), "B".repeat(80)]),
            ),
            (
                REG_BINARY,
                long_binary.clone(),
                "Binary",
                Value::Array(long_binary.into_iter().map(Value::from).collect()),
            ),
        ];

        for (vtype, payload, expected_kind, expected_val) in cases {
            assert!(payload.len() > QUERY_STACK_BUF_SIZE);
            let mut calls = 0usize;
            let mut inner = mock_query_from_bytes(vtype, &payload);
            let (out_type, raw) = query_raw_value_with(|t, b, l| {
                calls += 1;
                inner(t, b, l)
            })
            .unwrap();

            assert_eq!(calls, 2, "oversized values should retry once after resize");
            assert!(!raw.is_stack(), "values > 256 bytes must fall back to heap");
            let (kind, val) = reg_value_to_kind_and_value(out_type, raw.as_slice()).unwrap();
            assert_eq!(kind, expected_kind);
            assert_eq!(val, expected_val);
        }
    }

    #[test]
    fn test_query_raw_value_error_and_retry_limit() {
        let mut calls = 0usize;
        let err = query_raw_value_with(|_, _, _| {
            calls += 1;
            ERROR_FILE_NOT_FOUND
        })
        .err()
        .unwrap();
        assert_eq!(err, ERROR_FILE_NOT_FOUND);
        assert_eq!(calls, 1);

        let mut retry_calls = 0usize;
        let err = query_raw_value_with(|_, _, len| {
            retry_calls += 1;
            *len = (*len).saturating_add(64);
            ERROR_MORE_DATA
        })
        .err()
        .unwrap();
        assert_eq!(err, ERROR_MORE_DATA);
        assert_eq!(retry_calls, 1 + MAX_RESIZE_RETRIES);
    }

    #[test]
    fn test_registry_read_cache_deduplicates_keys_and_values() {
        let mut cache = RegistryReadCache::new();

        // Invalid paths must still be rejected by parse_registry_path
        assert!(matches!(
            cache.get_raw_with_key_status("HKCU:\\Software\\Bad\0Key", "Val"),
            Err(TweakError::Safety(_))
        ));
        assert!(matches!(
            cache.get_raw_with_key_status("HKCR:\\Software\\Nope", "Val"),
            Err(TweakError::Registry(_))
        ));
        assert_eq!(cache.cached_key_count(), 0);
        assert_eq!(cache.cached_value_count(), 0);

        // Missing key across multiple path spellings and value names caches one NotFound key entry
        let missing_base = "Software\\Win10TweakTool_NonExistent_Cache_Test_9f8e7d6c";
        let r1 = cache
            .get_raw_with_key_status(&format!("HKCU:\\{missing_base}"), "Alpha")
            .unwrap();
        assert_eq!(r1, (false, None));
        assert_eq!(cache.cached_key_count(), 1);
        assert_eq!(cache.cached_value_count(), 1);

        let r2 = cache
            .get_raw_with_key_status(
                &format!("HKEY_CURRENT_USER/{}/", missing_base.to_ascii_lowercase()),
                "Beta",
            )
            .unwrap();
        assert_eq!(r2, (false, None));
        assert_eq!(
            cache.cached_key_count(),
            1,
            "normalized path variants must share one key cache entry"
        );
        assert_eq!(cache.cached_value_count(), 2);

        // Same canonical (path, name) reuses the cached value entry
        let r3 = cache
            .get_raw_with_key_status(
                &format!("hkcu\\{}", missing_base.to_ascii_uppercase()),
                "alpha",
            )
            .unwrap();
        assert_eq!(r3, (false, None));
        assert_eq!(cache.cached_key_count(), 1);
        assert_eq!(cache.cached_value_count(), 2);

        // Existing Windows key opens once across multiple value lookups
        let existing_path = "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion";
        let (exists1, _) = cache
            .get_raw_with_key_status(existing_path, "NonExistentProbeValueA")
            .unwrap();
        let (exists2, _) = cache
            .get_raw_with_key_status(
                "HKEY_CURRENT_USER/software/microsoft/windows/currentversion",
                "NonExistentProbeValueB",
            )
            .unwrap();
        assert!(exists1);
        assert!(exists2);
        assert_eq!(cache.cached_key_count(), 2);
        assert_eq!(cache.cached_value_count(), 4);
    }
}
