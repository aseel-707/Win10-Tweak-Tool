use crate::error::{Result, TweakError};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::process::Command;
use std::sync::OnceLock;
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


/// Parsed raw output of `bcdedit.exe /enum {current} /v` that can be shared across probes and audits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BcdCurrentSnapshot {
    raw_stdout: String,
}

impl BcdCurrentSnapshot {
    pub fn from_raw_stdout(raw_stdout: impl Into<String>) -> Self {
        Self {
            raw_stdout: raw_stdout.into(),
        }
    }

    pub fn raw_stdout(&self) -> &str {
        &self.raw_stdout
    }

    pub fn get_value(&self, name: &str) -> Option<String> {
        parse_bcd_enum_value(&self.raw_stdout, name)
    }
}

/// Outcome of querying `bcdedit.exe /enum {current} /v` once, shareable across threads.
#[derive(Debug, Clone)]
pub enum BcdSnapshotOutcome {
    Ok(BcdCurrentSnapshot),
    WriteBlocked {
        cause: crate::models::WriteBlockCause,
        detail: String,
    },
    Error(String),
}

/// Thread-safe, lazily populated `bcdedit.exe /enum {current} /v` snapshot shared across startup workers.
#[derive(Debug, Default)]
pub struct SharedBcdSnapshot {
    cell: OnceLock<BcdSnapshotOutcome>,
}

impl SharedBcdSnapshot {
    pub fn new() -> Self {
        Self {
            cell: OnceLock::new(),
        }
    }

    pub fn from_outcome(outcome: BcdSnapshotOutcome) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(outcome);
        Self { cell }
    }

    pub fn get_or_query(&self) -> &BcdSnapshotOutcome {
        self.cell.get_or_init(query_current_bcd_outcome)
    }

    pub fn get_or_query_with<F>(&self, query: F) -> &BcdSnapshotOutcome
    where
        F: FnOnce() -> BcdSnapshotOutcome,
    {
        self.cell.get_or_init(query)
    }

    pub fn query_value(&self, name: &str) -> Result<Option<String>> {
        if !crate::is_valid_bcd_element(name) {
            return Err(TweakError::Safety(format!(
                "Invalid or prohibited BCD element name: '{}'",
                name
            )));
        }
        query_bcd_value_from_outcome(self.get_or_query(), name)
    }
}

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

/// Executes `bcdedit.exe /enum {current} /v` once with `CREATE_NO_WINDOW` and classifies errors.
pub fn query_current_bcd_outcome() -> BcdSnapshotOutcome {
    let mut cmd = match crate::system32_command("bcdedit.exe") {
        Ok(c) => c,
        Err(e) => return BcdSnapshotOutcome::Error(e.to_string()),
    };
    let output = match cmd.args(["/enum", "{current}", "/v"]).output() {
        Ok(out) => out,
        Err(e) => {
            return BcdSnapshotOutcome::Error(format!("Failed to execute bcdedit /enum: {}", e));
        }
    };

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
            return BcdSnapshotOutcome::WriteBlocked {
                cause: crate::models::WriteBlockCause::InsufficientPrivileges,
                detail,
            };
        }
        return BcdSnapshotOutcome::Error(format!(
            "bcdedit /enum {{current}} failed (exit code {:?}): {}",
            output.status.code(),
            detail
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    BcdSnapshotOutcome::Ok(BcdCurrentSnapshot::from_raw_stdout(stdout))
}

pub fn query_bcd_value_from_outcome(
    outcome: &BcdSnapshotOutcome,
    name: &str,
) -> Result<Option<String>> {
    query_bcd_value_from_outcome_with(outcome, name, read_bcd_boolean_element_from_store)
}

fn query_bcd_value_from_outcome_with(
    outcome: &BcdSnapshotOutcome,
    name: &str,
    read_value: impl FnOnce(&str, &str, &str) -> Result<Option<String>>,
) -> Result<Option<String>> {
    if !crate::is_valid_bcd_element(name) {
        return Err(TweakError::Safety(format!(
            "Invalid or prohibited BCD element name: '{}'",
            name
        )));
    }
    match outcome {
        BcdSnapshotOutcome::Ok(snap) => {
            let element_id = bcd_boolean_element_id(name).ok_or_else(|| {
                TweakError::Safety(format!("Unsupported BCD boolean element name: '{}'", name))
            })?;
            let guid = parse_bcd_current_guid(snap.raw_stdout()).ok_or_else(|| {
                TweakError::Bcd(
                    "Failed to resolve {current} boot loader GUID from bcdedit /enum {current} /v"
                        .to_string(),
                )
            })?;
            read_value(&guid, element_id, name)
        }
        BcdSnapshotOutcome::WriteBlocked { cause, detail } => Err(TweakError::WriteBlocked {
            cause: *cause,
            target: format!("BCD\\{name}"),
            detail: detail.clone(),
        }),
        BcdSnapshotOutcome::Error(msg) => Err(TweakError::Bcd(msg.clone())),
    }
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
    query_bcd_value_from_outcome(&query_current_bcd_outcome(), name)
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

    #[test]
    fn test_shared_bcd_snapshot_queries_once_across_concurrent_threads() {
        use super::{BcdCurrentSnapshot, BcdSnapshotOutcome, SharedBcdSnapshot};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Barrier};

        let shared = Arc::new(SharedBcdSnapshot::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(2));

        let sample = "Windows Boot Loader\n---\nidentifier {11111111-1111-1111-1111-111111111111}\ndisabledynamictick UnknownLocalizedToken\n";
        let (res_a, res_b) = std::thread::scope(|s| {
            let shared_a = Arc::clone(&shared);
            let calls_a = Arc::clone(&calls);
            let barrier_a = Arc::clone(&barrier);
            let h1 = s.spawn(move || {
                barrier_a.wait();
                shared_a
                    .get_or_query_with(|| {
                        calls_a.fetch_add(1, Ordering::SeqCst);
                        BcdSnapshotOutcome::Ok(BcdCurrentSnapshot::from_raw_stdout(sample))
                    })
                    .clone()
            });

            let shared_b = Arc::clone(&shared);
            let calls_b = Arc::clone(&calls);
            let barrier_b = Arc::clone(&barrier);
            let h2 = s.spawn(move || {
                barrier_b.wait();
                shared_b
                    .get_or_query_with(|| {
                        calls_b.fetch_add(1, Ordering::SeqCst);
                        BcdSnapshotOutcome::Ok(BcdCurrentSnapshot::from_raw_stdout(sample))
                    })
                    .clone()
            });

            (h1.join().unwrap(), h2.join().unwrap())
        });

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        for outcome in [res_a, res_b] {
            let value = super::query_bcd_value_from_outcome_with(
                &outcome,
                "disabledynamictick",
                |guid, element, name| {
                    assert_eq!(guid, "{11111111-1111-1111-1111-111111111111}");
                    assert_eq!(element, "260000a5");
                    assert_eq!(name, "disabledynamictick");
                    Ok(Some("yes".to_string()))
                },
            )
            .unwrap();
            assert_eq!(value.as_deref(), Some("yes"));
        }
    }

    #[test]
    fn test_query_bcd_value_from_outcome_preserves_safety_and_write_blocked() {
        use super::{query_bcd_value_from_outcome, BcdSnapshotOutcome};
        use crate::error::TweakError;
        use crate::models::WriteBlockCause;

        let blocked = BcdSnapshotOutcome::WriteBlocked {
            cause: WriteBlockCause::InsufficientPrivileges,
            detail: "Access is denied".to_string(),
        };
        assert!(matches!(
            query_bcd_value_from_outcome(&blocked, "disabledynamictick"),
            Err(TweakError::WriteBlocked {
                cause: WriteBlockCause::InsufficientPrivileges,
                ref target,
                ..
            }) if target == "BCD\\disabledynamictick"
        ));
        assert!(matches!(
            query_bcd_value_from_outcome(&blocked, "testsigning"),
            Err(TweakError::Safety(_))
        ));
    }
}
