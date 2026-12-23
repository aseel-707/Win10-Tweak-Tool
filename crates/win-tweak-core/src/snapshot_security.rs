//! Windows security hardening for snapshot directories and files.
//!
//! - Resolves `%ProgramData%\WindowsTweakTool\Backups` via `SHGetKnownFolderPath(FOLDERID_ProgramData)`.
//! - Creates directories and snapshot files with an explicit protected DACL (`SE_DACL_PROTECTED`)
//!   granting access only to `NT AUTHORITY\SYSTEM` and `BUILTIN\Administrators`.
//! - Verifies ownership, DACL protection, non-admin write absence, and reparse-point absence
//!   directly on open kernel handles (and pinned ancestor handles) to eliminate TOCTOU races.

use crate::cleaner::{lock_local_directory, SafeHandle, FILE_ATTRIBUTE_REPARSE_POINT_MASK};
use crate::error::{Result, TweakError};
use std::ffi::{c_void, OsString};
use std::fs;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::path::{Component, Path, PathBuf};
use std::ptr::{addr_of_mut, copy_nonoverlapping, read_unaligned};
use std::sync::OnceLock;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Wdk::Storage::FileSystem::{FileRenameInformation, NtSetInformationFile};
use windows::Win32::Foundation::{
    LocalFree, BOOLEAN, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE,
    HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    AclSizeInformation, GetAce, GetAclInformation, GetLengthSid, GetSecurityDescriptorControl,
    IsValidSid, IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid, ACCESS_ALLOWED_ACE,
    ACCESS_DENIED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, SE_DACL_PRESENT,
    SE_DACL_PROTECTED,
};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    CREATE_NEW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_RENAME_INFO,
    FILE_SHARE_DELETE, FILE_SHARE_NONE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::IO::IO_STATUS_BLOCK;
use windows::Win32::UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

/// Folder under `%ProgramData%` that belongs to this app.
const APP_DATA_DIR_NAME: &str = "WindowsTweakTool";

/// Protected DACL for backup directories: SYSTEM (Full, OI/CI) + Administrators (Full, OI/CI).
const SDDL_ADMIN_ONLY_DIR: PCWSTR = w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");

/// Protected DACL for snapshot files: SYSTEM (Full) + Administrators (Full).
const SDDL_ADMIN_ONLY_FILE: PCWSTR = w!("D:P(A;;FA;;;SY)(A;;FA;;;BA)");

/// Access mask bits that allow modifying, creating, deleting, or taking over a directory or file.
const NON_ADMIN_DISALLOWED_WRITE_MASK: u32 = 0x1000_0000 // GENERIC_ALL
    | 0x4000_0000 // GENERIC_WRITE
    | 0x0004_0000 // WRITE_DAC
    | 0x0008_0000 // WRITE_OWNER
    | 0x0001_0000 // DELETE
    | 0x0000_0002 // FILE_WRITE_DATA / FILE_ADD_FILE
    | 0x0000_0004 // FILE_APPEND_DATA / FILE_ADD_SUBDIRECTORY
    | 0x0000_0010 // FILE_WRITE_EA
    | 0x0000_0040 // FILE_DELETE_CHILD
    | 0x0000_0100; // FILE_WRITE_ATTRIBUTES

const DELETE_ACCESS: u32 = 0x0001_0000;
const READ_CONTROL_ACCESS: u32 = 0x0002_0000;
const FILE_READ_ATTRIBUTES_ACCESS: u32 = 0x0000_0080;
const STATUS_SHARING_VIOLATION_RAW: u32 = 0xC000_0043;
const ACCESS_ALLOWED_ACE_TYPE_U8: u8 = 0;
const ACCESS_DENIED_ACE_TYPE_U8: u8 = 1;
const SYSTEM_AUDIT_ACE_TYPE_U8: u8 = 2;
const SYSTEM_ALARM_ACE_TYPE_U8: u8 = 3;
const ACCESS_ALLOWED_COMPOUND_ACE_TYPE_U8: u8 = 4;
const ACCESS_ALLOWED_OBJECT_ACE_TYPE_U8: u8 = 5;
const ACCESS_DENIED_OBJECT_ACE_TYPE_U8: u8 = 6;
const SYSTEM_AUDIT_OBJECT_ACE_TYPE_U8: u8 = 7;
const SYSTEM_ALARM_OBJECT_ACE_TYPE_U8: u8 = 8;
const ACCESS_ALLOWED_CALLBACK_ACE_TYPE_U8: u8 = 9;
const ACCESS_DENIED_CALLBACK_ACE_TYPE_U8: u8 = 10;
const ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE_U8: u8 = 11;
const ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE_U8: u8 = 12;
const SYSTEM_AUDIT_CALLBACK_ACE_TYPE_U8: u8 = 13;
const SYSTEM_ALARM_CALLBACK_ACE_TYPE_U8: u8 = 14;
const SYSTEM_AUDIT_CALLBACK_OBJECT_ACE_TYPE_U8: u8 = 15;
const SYSTEM_ALARM_CALLBACK_OBJECT_ACE_TYPE_U8: u8 = 16;
const SYSTEM_MANDATORY_LABEL_ACE_TYPE_U8: u8 = 17;
const SYSTEM_RESOURCE_ATTRIBUTE_ACE_TYPE_U8: u8 = 18;
const SYSTEM_SCOPED_POLICY_ID_ACE_TYPE_U8: u8 = 19;
const SYSTEM_PROCESS_TRUST_LABEL_ACE_TYPE_U8: u8 = 20;
const SYSTEM_ACCESS_FILTER_ACE_TYPE_U8: u8 = 21;

/// Minimum byte length of a Windows SID header (`Revision` + `SubAuthorityCount` + 6-byte authority).
const MIN_SID_HEADER_BYTES: usize = 8;

fn ace_type_name(ace_type: u8) -> &'static str {
    match ace_type {
        ACCESS_ALLOWED_ACE_TYPE_U8 => "ACCESS_ALLOWED_ACE_TYPE",
        ACCESS_DENIED_ACE_TYPE_U8 => "ACCESS_DENIED_ACE_TYPE",
        SYSTEM_AUDIT_ACE_TYPE_U8 => "SYSTEM_AUDIT_ACE_TYPE",
        SYSTEM_ALARM_ACE_TYPE_U8 => "SYSTEM_ALARM_ACE_TYPE",
        ACCESS_ALLOWED_COMPOUND_ACE_TYPE_U8 => "ACCESS_ALLOWED_COMPOUND_ACE_TYPE",
        ACCESS_ALLOWED_OBJECT_ACE_TYPE_U8 => "ACCESS_ALLOWED_OBJECT_ACE_TYPE",
        ACCESS_DENIED_OBJECT_ACE_TYPE_U8 => "ACCESS_DENIED_OBJECT_ACE_TYPE",
        SYSTEM_AUDIT_OBJECT_ACE_TYPE_U8 => "SYSTEM_AUDIT_OBJECT_ACE_TYPE",
        SYSTEM_ALARM_OBJECT_ACE_TYPE_U8 => "SYSTEM_ALARM_OBJECT_ACE_TYPE",
        ACCESS_ALLOWED_CALLBACK_ACE_TYPE_U8 => "ACCESS_ALLOWED_CALLBACK_ACE_TYPE",
        ACCESS_DENIED_CALLBACK_ACE_TYPE_U8 => "ACCESS_DENIED_CALLBACK_ACE_TYPE",
        ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE_U8 => "ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE",
        ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE_U8 => "ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE",
        SYSTEM_AUDIT_CALLBACK_ACE_TYPE_U8 => "SYSTEM_AUDIT_CALLBACK_ACE_TYPE",
        SYSTEM_ALARM_CALLBACK_ACE_TYPE_U8 => "SYSTEM_ALARM_CALLBACK_ACE_TYPE",
        SYSTEM_AUDIT_CALLBACK_OBJECT_ACE_TYPE_U8 => "SYSTEM_AUDIT_CALLBACK_OBJECT_ACE_TYPE",
        SYSTEM_ALARM_CALLBACK_OBJECT_ACE_TYPE_U8 => "SYSTEM_ALARM_CALLBACK_OBJECT_ACE_TYPE",
        SYSTEM_MANDATORY_LABEL_ACE_TYPE_U8 => "SYSTEM_MANDATORY_LABEL_ACE_TYPE",
        SYSTEM_RESOURCE_ATTRIBUTE_ACE_TYPE_U8 => "SYSTEM_RESOURCE_ATTRIBUTE_ACE_TYPE",
        SYSTEM_SCOPED_POLICY_ID_ACE_TYPE_U8 => "SYSTEM_SCOPED_POLICY_ID_ACE_TYPE",
        SYSTEM_PROCESS_TRUST_LABEL_ACE_TYPE_U8 => "SYSTEM_PROCESS_TRUST_LABEL_ACE_TYPE",
        SYSTEM_ACCESS_FILTER_ACE_TYPE_U8 => "SYSTEM_ACCESS_FILTER_ACE_TYPE",
        _ => "UNKNOWN_ACE_TYPE",
    }
}

struct CoTaskMemGuard(PWSTR);
impl Drop for CoTaskMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(Some(self.0 .0 as *const c_void));
            }
        }
    }
}

struct LocalFreeSdGuard(PSECURITY_DESCRIPTOR);
impl Drop for LocalFreeSdGuard {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = LocalFree(HLOCAL(self.0 .0));
            }
        }
    }
}

/// Process-lifetime cached self-relative security descriptor parsed from a static SDDL string.
struct CachedSecurityDescriptor(PSECURITY_DESCRIPTOR);

// SAFETY: Self-relative security descriptors returned by
// `ConvertStringSecurityDescriptorToSecurityDescriptorW` are immutable after creation
// and are only read by Win32 `CreateFileW` / `CreateDirectoryW` via `SECURITY_ATTRIBUTES`.
unsafe impl Send for CachedSecurityDescriptor {}
unsafe impl Sync for CachedSecurityDescriptor {}

static CACHED_DIR_SD: OnceLock<CachedSecurityDescriptor> = OnceLock::new();
static CACHED_FILE_SD: OnceLock<CachedSecurityDescriptor> = OnceLock::new();

fn path_to_wide_checked(path: &Path) -> Result<Vec<u16>> {
    let raw = path.as_os_str();
    if raw.is_empty() {
        return Err(TweakError::Safety("Snapshot path cannot be empty".into()));
    }
    let mut wide = Vec::new();
    for unit in raw.encode_wide() {
        if unit == 0 {
            return Err(TweakError::Safety(format!(
                "Snapshot path contains interior NUL byte: {:?}",
                path
            )));
        }
        wide.push(unit);
    }
    wide.push(0);
    Ok(wide)
}

fn validate_path_syntax(path: &Path) -> Result<()> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() || raw.contains('\0') {
        return Err(TweakError::Safety(
            "Snapshot path must not be empty or contain NUL bytes".into(),
        ));
    }
    if !path.is_absolute() {
        return Err(TweakError::Safety(format!(
            "Snapshot path must be absolute: {:?}",
            path
        )));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(TweakError::Safety(format!(
            "Snapshot path must not contain '..' traversal: {:?}",
            path
        )));
    }
    Ok(())
}

fn parse_sddl(sddl: PCWSTR) -> Result<LocalFreeSdGuard> {
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &mut sd, None)
    }
    .map_err(|e| {
        TweakError::Safety(format!(
            "Failed to construct protected security descriptor: {e}"
        ))
    })?;
    if sd.0.is_null() {
        return Err(TweakError::Safety(
            "Windows returned a null security descriptor".into(),
        ));
    }
    Ok(LocalFreeSdGuard(sd))
}

fn cached_sddl(
    slot: &'static OnceLock<CachedSecurityDescriptor>,
    sddl: PCWSTR,
) -> Result<PSECURITY_DESCRIPTOR> {
    if let Some(cached) = slot.get() {
        return Ok(cached.0);
    }
    let parsed = parse_sddl(sddl)?;
    let raw = parsed.0;
    if slot.set(CachedSecurityDescriptor(raw)).is_ok() {
        std::mem::forget(parsed);
        Ok(raw)
    } else {
        Ok(slot.get().unwrap().0)
    }
}

fn cached_dir_security_descriptor() -> Result<PSECURITY_DESCRIPTOR> {
    cached_sddl(&CACHED_DIR_SD, SDDL_ADMIN_ONLY_DIR)
}

fn cached_file_security_descriptor() -> Result<PSECURITY_DESCRIPTOR> {
    cached_sddl(&CACHED_FILE_SD, SDDL_ADMIN_ONLY_FILE)
}

/// Resolves `%ProgramData%` via `SHGetKnownFolderPath(&FOLDERID_ProgramData, ...)`.
pub fn resolve_program_data_dir() -> Result<PathBuf> {
    let pwstr = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_DEFAULT, None) }
        .map_err(|e| {
            TweakError::System(format!(
                "Cannot resolve FOLDERID_ProgramData via SHGetKnownFolderPath: {e}"
            ))
        })?;
    let _guard = CoTaskMemGuard(pwstr);
    let slice = unsafe { pwstr.as_wide() };
    let path = PathBuf::from(OsString::from_wide(slice));
    validate_path_syntax(&path)?;
    Ok(path)
}

/// Resolves the machine-protected default backup directory:
/// `%ProgramData%\WindowsTweakTool\Backups`.
pub fn default_backup_dir() -> PathBuf {
    resolve_program_data_dir()
        .unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData"))
        .join(APP_DATA_DIR_NAME)
        .join("Backups")
}

/// Checks if a SID is `BUILTIN\Administrators` or `NT AUTHORITY\SYSTEM`.
unsafe fn is_admin_or_system_sid(sid: PSID) -> bool {
    if sid.0.is_null() {
        return false;
    }
    unsafe {
        IsWellKnownSid(sid, WinBuiltinAdministratorsSid).as_bool()
            || IsWellKnownSid(sid, WinLocalSystemSid).as_bool()
    }
}

/// Validates that a standard allow or deny ACE has sufficient size for its fixed fields and
/// contains a valid SID whose full byte length fits within `ace_size`.
unsafe fn validate_standard_ace_sid(
    ace_ptr: *const c_void,
    ace_size: usize,
    min_struct_size: usize,
    sid_offset: usize,
    ace_type: u8,
    index: u32,
    label: &Path,
) -> Result<PSID> {
    let min_required = min_struct_size.max(sid_offset + MIN_SID_HEADER_BYTES);
    if ace_size < min_required {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: truncated {} ({}) in DACL entry {} ({} bytes < {} minimum)",
            label,
            ace_type_name(ace_type),
            ace_type,
            index,
            ace_size,
            min_required
        )));
    }

    let sid_ptr = unsafe { (ace_ptr as *const u8).add(sid_offset) };
    let sid = PSID(sid_ptr as *mut c_void);
    if !unsafe { IsValidSid(sid) }.as_bool() {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: invalid SID in {} ({}) at DACL entry {}",
            label,
            ace_type_name(ace_type),
            ace_type,
            index
        )));
    }

    let sid_len = unsafe { GetLengthSid(sid) } as usize;
    if sid_len < MIN_SID_HEADER_BYTES
        || sid_offset
            .checked_add(sid_len)
            .is_none_or(|end| end > ace_size)
    {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: SID length ({} bytes) exceeds ACE size ({} bytes) in {} ({}) at DACL entry {}",
            label,
            sid_len,
            ace_size,
            ace_type_name(ace_type),
            ace_type,
            index
        )));
    }

    Ok(sid)
}

/// Validates a single DACL ACE entry using a strict fail-closed allowlist.
/// Only well-formed standard `ACCESS_ALLOWED_ACE` and `ACCESS_DENIED_ACE` entries are accepted.
unsafe fn verify_ace_entry(
    ace_ptr: *const c_void,
    dacl_data_start: usize,
    dacl_end: usize,
    index: u32,
    label: &Path,
) -> Result<()> {
    if ace_ptr.is_null() {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: DACL entry {} returned a null ACE pointer",
            label, index
        )));
    }

    let ace_addr = ace_ptr as usize;
    if ace_addr < dacl_data_start
        || ace_addr
            .checked_add(size_of::<ACE_HEADER>())
            .is_none_or(|end| end > dacl_end)
    {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: DACL entry {} pointer is outside DACL bounds",
            label, index
        )));
    }

    let header = unsafe { read_unaligned(ace_ptr as *const ACE_HEADER) };
    let ace_size = usize::from(header.AceSize);
    if ace_size < size_of::<ACE_HEADER>()
        || ace_addr
            .checked_add(ace_size)
            .is_none_or(|end| end > dacl_end)
    {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: malformed ACE size ({} bytes) in DACL entry {} (type={} [{}])",
            label,
            ace_size,
            index,
            ace_type_name(header.AceType),
            header.AceType
        )));
    }

    match header.AceType {
        ACCESS_ALLOWED_ACE_TYPE_U8 => {
            let sid = unsafe {
                validate_standard_ace_sid(
                    ace_ptr,
                    ace_size,
                    size_of::<ACCESS_ALLOWED_ACE>(),
                    offset_of!(ACCESS_ALLOWED_ACE, SidStart),
                    header.AceType,
                    index,
                    label,
                )
            }?;
            let ace = unsafe { read_unaligned(ace_ptr as *const ACCESS_ALLOWED_ACE) };
            if !unsafe { is_admin_or_system_sid(sid) }
                && (ace.Mask & NON_ADMIN_DISALLOWED_WRITE_MASK) != 0
            {
                return Err(TweakError::Safety(format!(
                    "Refusing untrusted snapshot path {:?}: DACL grants write/modify access (mask=0x{:08x}) to a non-administrator principal",
                    label, ace.Mask
                )));
            }
            Ok(())
        }
        ACCESS_DENIED_ACE_TYPE_U8 => {
            let _ = unsafe {
                validate_standard_ace_sid(
                    ace_ptr,
                    ace_size,
                    size_of::<ACCESS_DENIED_ACE>(),
                    offset_of!(ACCESS_DENIED_ACE, SidStart),
                    header.AceType,
                    index,
                    label,
                )
            }?;
            Ok(())
        }
        other => Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: unsupported ACE type {} ({}) in DACL entry {}",
            label,
            ace_type_name(other),
            other,
            index
        ))),
    }
}

/// Inspects every ACE in `dacl` using a fail-closed allowlist.
fn verify_dacl_entries(dacl: *const ACL, label: &Path) -> Result<()> {
    if dacl.is_null() {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: DACL is missing or NULL",
            label
        )));
    }

    let mut acl_info = ACL_SIZE_INFORMATION::default();
    unsafe {
        GetAclInformation(
            dacl,
            &mut acl_info as *mut _ as *mut c_void,
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    }
    .map_err(|e| {
        TweakError::Safety(format!(
            "Failed to inspect DACL entries for {:?}: {e}",
            label
        ))
    })?;

    let dacl_bytes_in_use = acl_info.AclBytesInUse as usize;
    if dacl_bytes_in_use < size_of::<ACL>() {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: malformed DACL size ({} bytes)",
            label, dacl_bytes_in_use
        )));
    }
    let dacl_start = dacl as usize;
    let dacl_data_start = dacl_start.checked_add(size_of::<ACL>()).ok_or_else(|| {
        TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: DACL pointer overflow",
            label
        ))
    })?;
    let dacl_end = dacl_start.checked_add(dacl_bytes_in_use).ok_or_else(|| {
        TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: DACL bounds overflow",
            label
        ))
    })?;

    for i in 0..acl_info.AceCount {
        let mut ace_ptr: *mut c_void = std::ptr::null_mut();
        unsafe { GetAce(dacl, i, &mut ace_ptr) }.map_err(|e| {
            TweakError::Safety(format!(
                "Failed to read DACL entry {} for {:?}: {e}",
                i, label
            ))
        })?;
        unsafe {
            verify_ace_entry(
                ace_ptr as *const c_void,
                dacl_data_start,
                dacl_end,
                i,
                label,
            )
        }?;
    }

    Ok(())
}

/// Verifies on an open kernel handle that:
/// 1. Owner is `BUILTIN\Administrators` or `NT AUTHORITY\SYSTEM`.
/// 2. DACL is present and non-NULL (and if `require_protected_dacl`, `SE_DACL_PROTECTED` is set).
/// 3. Every DACL entry is a well-formed standard `ACCESS_ALLOWED_ACE` or `ACCESS_DENIED_ACE`
///    (callback, compound, object, and unknown ACE types fail closed).
/// 4. No `ACCESS_ALLOWED_ACE` grants write/modify/delete/ownership/ACL permissions to any
///    principal other than `BUILTIN\Administrators` or `NT AUTHORITY\SYSTEM`.
pub(crate) fn verify_handle_admin_only_security(
    handle: HANDLE,
    require_protected_dacl: bool,
    label: &Path,
) -> Result<()> {
    let mut owner_sid = PSID::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();

    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner_sid),
            None,
            Some(&mut dacl),
            None,
            Some(&mut sd),
        )
    };
    if status.is_err() {
        return Err(TweakError::Safety(format!(
            "Failed to query Windows security descriptor for {:?}: {:?}",
            label, status
        )));
    }
    let _sd_guard = LocalFreeSdGuard(sd);

    if !unsafe { is_admin_or_system_sid(owner_sid) } {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: owner is not Administrators or SYSTEM",
            label
        )));
    }

    let mut control: u16 = 0;
    let mut revision = 0u32;
    unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut revision) }.map_err(|e| {
        TweakError::Safety(format!(
            "Failed to query security descriptor control flags for {:?}: {e}",
            label
        ))
    })?;

    if (control & SE_DACL_PRESENT.0) == 0 || dacl.is_null() {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot path {:?}: DACL is missing or NULL",
            label
        )));
    }

    if require_protected_dacl && (control & SE_DACL_PROTECTED.0) == 0 {
        return Err(TweakError::Safety(format!(
            "Refusing untrusted snapshot directory {:?}: DACL is not protected (PROTECTED_DACL_SECURITY_INFORMATION required)",
            label
        )));
    }

    verify_dacl_entries(dacl as *const ACL, label)
}

/// Opens a directory handle without following reparse points and verifies it is a real directory.
fn open_dir_handle_for_security_check(dir: &Path) -> Result<SafeHandle> {
    let wide = path_to_wide_checked(dir)?;
    let handle_raw = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            FILE_READ_ATTRIBUTES_ACCESS | READ_CONTROL_ACCESS,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };
    let handle = match handle_raw {
        Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
        Err(e) => {
            return Err(TweakError::Safety(format!(
                "Failed to open snapshot directory handle {:?}: {e}",
                dir
            )));
        }
        _ => {
            return Err(TweakError::Safety(format!(
                "Invalid handle returned for snapshot directory {:?}",
                dir
            )));
        }
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle.0, &mut info) }.map_err(|e| {
        TweakError::Safety(format!(
            "Failed to query snapshot directory attributes for {:?}: {e}",
            dir
        ))
    })?;

    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Err(TweakError::Safety(format!(
            "Refusing snapshot directory that is a reparse point or symlink: {:?}",
            dir
        )));
    }
    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) == 0 {
        return Err(TweakError::Safety(format!(
            "Snapshot path is not a directory: {:?}",
            dir
        )));
    }

    Ok(handle)
}

/// Unconditionally verifies that `dir` has no reparse-point ancestors, is a real directory,
/// is owned by Administrators or SYSTEM, has `SE_DACL_PROTECTED` set, and grants no
/// non-administrator write/modify/delete/ACL permissions.
///
/// Returns pinned handles for every ancestor and `dir` itself to prevent TOCTOU swaps.
pub fn verify_admin_only_directory_security(dir: &Path) -> Result<Vec<SafeHandle>> {
    validate_path_syntax(dir)?;
    let mut guards = lock_local_directory(dir)?;
    let dir_handle = open_dir_handle_for_security_check(dir)?;
    verify_handle_admin_only_security(dir_handle.0, true, dir)?;
    guards.push(dir_handle);
    Ok(guards)
}

#[cfg(test)]
thread_local! {
    static TEST_DIR_VERIFY_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static TEST_WAL_OPEN_ATTEMPT_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_test_security_counters() {
    TEST_DIR_VERIFY_COUNT.with(|c| c.set(0));
    TEST_WAL_OPEN_ATTEMPT_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn test_dir_verify_count() -> usize {
    TEST_DIR_VERIFY_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn test_wal_open_attempt_count() -> usize {
    TEST_WAL_OPEN_ATTEMPT_COUNT.with(std::cell::Cell::get)
}

/// Verifies a journal directory: always pins ancestors and rejects reparse points,
/// and when elevated enforces strict Administrators/SYSTEM-only ownership and protected DACL.
pub(crate) fn verify_directory_for_journal(dir: &Path) -> Result<Vec<SafeHandle>> {
    #[cfg(test)]
    TEST_DIR_VERIFY_COUNT.with(|c| c.set(c.get() + 1));

    validate_path_syntax(dir)?;
    if crate::is_elevated() {
        verify_admin_only_directory_security(dir)
    } else {
        let mut guards = lock_local_directory(dir)?;
        let dir_handle = open_dir_handle_for_security_check(dir)?;
        guards.push(dir_handle);
        Ok(guards)
    }
}

/// A batch-verified journal directory session that pins the backup directory and all of its
/// ancestor handles for the full duration of a scan or rollback, preventing TOCTOU directory
/// swaps without repeating ancestor locking or DACL audits on every file open.
pub(crate) struct VerifiedJournalDir {
    dir: PathBuf,
    #[allow(dead_code)]
    _guards: Vec<SafeHandle>,
}

impl VerifiedJournalDir {
    /// Pins and verifies `dir` and all of its ancestors once via `verify_directory_for_journal`.
    pub(crate) fn open(dir: &Path) -> Result<Self> {
        let guards = verify_directory_for_journal(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            _guards: guards,
        })
    }

    /// Validates `path` syntax, resolves its parent directory, and opens a verified session for it.
    pub(crate) fn open_parent_of(path: &Path) -> Result<Self> {
        validate_path_syntax(path)?;
        let parent = path.parent().ok_or_else(|| {
            TweakError::Safety(format!("Snapshot path has no parent directory: {:?}", path))
        })?;
        Self::open(parent)
    }

    /// Returns `true` when `path` is a direct child of this verified directory.
    pub(crate) fn contains_direct_child(&self, path: &Path) -> bool {
        path.parent() == Some(self.dir.as_path())
    }

    fn ensure_direct_child(&self, path: &Path, kind: &str) -> Result<()> {
        validate_path_syntax(path)?;
        let parent = path.parent().ok_or_else(|| {
            TweakError::Safety(format!("{kind} path has no parent directory: {:?}", path))
        })?;
        if parent != self.dir {
            return Err(TweakError::Safety(format!(
                "{kind} path {:?} does not reside in verified directory {:?}",
                path, self.dir
            )));
        }
        Ok(())
    }

    /// Opens a snapshot file inside this already-verified directory via a single kernel handle:
    /// 1. Validates path syntax and ensures `path` is a direct child of this verified directory.
    /// 2. Opens the snapshot file with `FILE_FLAG_OPEN_REPARSE_POINT`.
    /// 3. Verifies on the opened handle that it is a regular file (not a directory or reparse point).
    /// 4. When elevated, verifies on the opened handle that owner is Admin/SYSTEM and DACL permits
    ///    no non-administrator writes.
    pub(crate) fn open_verified_snapshot_file(&self, path: &Path) -> Result<fs::File> {
        self.ensure_direct_child(path, "Snapshot")?;

        let wide = path_to_wide_checked(path)?;
        let handle_raw = unsafe {
            CreateFileW(
                PCWSTR::from_raw(wide.as_ptr()),
                FILE_GENERIC_READ.0 | READ_CONTROL_ACCESS,
                FILE_SHARE_READ,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        };
        let handle = match handle_raw {
            Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
            Err(e) => {
                return Err(TweakError::Io(std::io::Error::other(format!(
                    "Failed to open snapshot file {:?}: {e}",
                    path
                ))));
            }
            _ => {
                return Err(TweakError::Safety(format!(
                    "Invalid handle returned for snapshot file {:?}",
                    path
                )));
            }
        };

        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(handle.0, &mut info) }.map_err(|e| {
            TweakError::Safety(format!(
                "Failed to query snapshot file attributes for {:?}: {e}",
                path
            ))
        })?;

        if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
            return Err(TweakError::Safety(format!(
                "Refusing to read snapshot from reparse point or symlink: {:?}",
                path
            )));
        }
        if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
            return Err(TweakError::Safety(format!(
                "Refusing to read directory as snapshot file: {:?}",
                path
            )));
        }

        if crate::is_elevated() {
            verify_handle_admin_only_security(handle.0, false, path)?;
        }

        let raw_handle = handle.0 .0 as RawHandle;
        std::mem::forget(handle);
        Ok(unsafe { fs::File::from_raw_handle(raw_handle) })
    }

    /// Opens an optional WAL sidecar file inside this already-verified directory via a single
    /// kernel handle (no TOCTOU). Returns `Ok(None)` if the WAL file does not exist; otherwise
    /// verifies non-reparse/non-directory attributes and (when elevated) Admin/SYSTEM ownership
    /// and DACL on the opened handle.
    pub(crate) fn open_verified_optional_wal_file(&self, path: &Path) -> Result<Option<fs::File>> {
        #[cfg(test)]
        TEST_WAL_OPEN_ATTEMPT_COUNT.with(|c| c.set(c.get() + 1));

        self.ensure_direct_child(path, "WAL")?;

        let wide = path_to_wide_checked(path)?;
        let handle_raw = unsafe {
            CreateFileW(
                PCWSTR::from_raw(wide.as_ptr()),
                FILE_GENERIC_READ.0 | READ_CONTROL_ACCESS,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        };
        let handle = match handle_raw {
            Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
            Err(e)
                if e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
                    || e.code() == ERROR_PATH_NOT_FOUND.to_hresult() =>
            {
                return Ok(None);
            }
            Err(e) => {
                return Err(TweakError::Io(std::io::Error::other(format!(
                    "Failed to open WAL file {:?}: {e}",
                    path
                ))));
            }
            _ => {
                return Err(TweakError::Safety(format!(
                    "Invalid handle returned for WAL file {:?}",
                    path
                )));
            }
        };

        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(handle.0, &mut info) }.map_err(|e| {
            TweakError::Safety(format!(
                "Failed to query WAL file attributes for {:?}: {e}",
                path
            ))
        })?;

        if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
            return Err(TweakError::Safety(format!(
                "Refusing to replay WAL from reparse point or symlink: {:?}",
                path
            )));
        }
        if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
            return Err(TweakError::Safety(format!(
                "Refusing to replay directory as WAL file: {:?}",
                path
            )));
        }

        if crate::is_elevated() {
            verify_handle_admin_only_security(handle.0, false, path)?;
        }

        let raw_handle = handle.0 .0 as RawHandle;
        std::mem::forget(handle);
        Ok(Some(unsafe { fs::File::from_raw_handle(raw_handle) }))
    }
}

/// Creates `dir` and any missing parent components.
/// When elevated, every newly created directory component is created with an explicit
/// protected DACL (`D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`).
/// Existing ancestor components are verified not to be reparse points before creation.
pub(crate) fn create_protected_dir_all(dir: &Path) -> Result<()> {
    validate_path_syntax(dir)?;

    let mut current = PathBuf::new();
    let elevated = crate::is_elevated();
    let sd_ptr = if elevated {
        cached_dir_security_descriptor()?.0
    } else {
        std::ptr::null_mut()
    };

    for comp in dir.components() {
        current.push(comp.as_os_str());
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }

        if fs::symlink_metadata(&current).is_ok() {
            // Existing ancestor component: must be a real directory, never a reparse point.
            let _h = open_dir_handle_for_security_check(&current)?;
            continue;
        }

        if elevated {
            let wide = path_to_wide_checked(&current)?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd_ptr,
                bInheritHandle: false.into(),
            };
            if let Err(e) = unsafe { CreateDirectoryW(PCWSTR::from_raw(wide.as_ptr()), Some(&sa)) }
            {
                if e.code() != ERROR_ALREADY_EXISTS.to_hresult() {
                    return Err(TweakError::Io(std::io::Error::other(format!(
                        "Failed to create protected backup directory {:?}: {e}",
                        current
                    ))));
                }
            }
        } else {
            fs::create_dir(&current)?;
        }
    }

    Ok(())
}

/// Moves an untrusted backup directory aside and creates a fresh protected one in its place.
///
/// Running the app without elevation creates `%ProgramData%\WindowsTweakTool\Backups` owned by the
/// user, which elevated runs must not trust. Nothing in it is read, trusted or deleted: it is only
/// renamed. The app's own `WindowsTweakTool` folder is moved as a whole when it is untrusted too,
/// because its owner could otherwise swap `Backups` later.
///
/// Returns guards for the new verified directory and the path the old one was moved to.
pub(crate) fn replace_untrusted_backup_dir(dir: &Path) -> Result<(Vec<SafeHandle>, PathBuf)> {
    validate_path_syntax(dir)?;
    // Reject reparse points in `dir` and its ancestors; the handles must be closed to rename.
    drop(lock_local_directory(dir)?);
    drop(open_dir_handle_for_security_check(dir)?);

    let app_root = dir
        .parent()
        .filter(|root| root.file_name().is_some_and(|n| n == APP_DATA_DIR_NAME));
    let target = match app_root {
        Some(root) => {
            let handle = open_dir_handle_for_security_check(root)?;
            if verify_handle_admin_only_security(handle.0, true, root).is_err() {
                root
            } else {
                dir
            }
        }
        None => dir,
    };

    let mut name = target
        .file_name()
        .ok_or_else(|| TweakError::Safety(format!("Backup path has no name: {:?}", target)))?
        .to_os_string();
    name.push(format!(
        ".untrusted-{}-{}",
        chrono::Local::now().format("%Y%m%d_%H%M%S"),
        uuid::Uuid::new_v4().simple()
    ));
    let moved_to = target.with_file_name(name);
    fs::rename(target, &moved_to)?;

    let guards = create_protected_dir_all(dir)
        .and_then(|()| verify_directory_for_journal(dir))
        .map_err(|e| {
            TweakError::Safety(format!(
                "Moved untrusted backups to {:?}, but could not create a protected folder: {e}",
                moved_to
            ))
        })?;
    Ok((guards, moved_to))
}

/// Creates a new WAL sidecar file with `CREATE_NEW`, `FILE_FLAG_OPEN_REPARSE_POINT`,
/// standard Windows share flags, and (when elevated) a protected Admin/SYSTEM-only DACL.
pub(crate) fn create_protected_wal_file(path: &Path) -> Result<fs::File> {
    validate_path_syntax(path)?;
    let wide = path_to_wide_checked(path)?;

    let sa = if crate::is_elevated() {
        let sd = cached_file_security_descriptor()?;
        Some(SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        })
    } else {
        None
    };

    let handle_raw = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            FILE_GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            sa.as_ref().map(|attrs| attrs as *const SECURITY_ATTRIBUTES),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };
    let handle = match handle_raw {
        Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
        Err(e) => {
            return Err(TweakError::Io(std::io::Error::other(format!(
                "Failed to create protected WAL file {:?}: {e}",
                path
            ))));
        }
        _ => {
            return Err(TweakError::Safety(format!(
                "Invalid handle returned when creating WAL file {:?}",
                path
            )));
        }
    };

    let raw_handle = handle.0 .0 as RawHandle;
    std::mem::forget(handle);
    Ok(unsafe { fs::File::from_raw_handle(raw_handle) })
}

/// Creates a new temporary snapshot file with `DELETE` access (required for in-place
/// handle-based NT rename) and, when elevated, a protected Admin/SYSTEM-only DACL.
pub(crate) fn create_protected_snapshot_temp_file(path: &Path) -> Result<fs::File> {
    validate_path_syntax(path)?;
    let wide = path_to_wide_checked(path)?;

    let sa = if crate::is_elevated() {
        let sd = cached_file_security_descriptor()?;
        Some(SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        })
    } else {
        None
    };

    let handle_raw = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            FILE_GENERIC_WRITE.0 | DELETE_ACCESS,
            FILE_SHARE_NONE,
            sa.as_ref().map(|attrs| attrs as *const SECURITY_ATTRIBUTES),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };
    let handle = match handle_raw {
        Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
        Err(e) => {
            return Err(TweakError::Io(std::io::Error::other(format!(
                "Failed to create protected snapshot file {:?}: {e}",
                path
            ))));
        }
        _ => {
            return Err(TweakError::Safety(format!(
                "Invalid handle returned when creating snapshot file {:?}",
                path
            )));
        }
    };

    let raw_handle = handle.0 .0 as RawHandle;
    std::mem::forget(handle);
    Ok(unsafe { fs::File::from_raw_handle(raw_handle) })
}

/// Atomically renames an open temporary snapshot file to `dst` within the same parent directory
/// using native NT `NtSetInformationFile(FileRenameInformation)` with `RootDirectory = NULL` and
/// the bare destination file name (`ReplaceIfExists = true`).
///
/// Unlike Win32 `std::fs::rename` / `SetFileInformationByHandle(FileRenameInfo)` on a full path
/// (which invokes `IopOpenLinkOrRenameTarget` to reopen the parent directory with `FILE_ADD_FILE`
/// and conflicts with `lock_local_directory`'s `FILE_SHARE_READ`-only handle), a native NT simple
/// rename operates in-place within the file's parent directory and eliminates the post-close
/// window where antivirus minifilters can transiently lock the temp file.
pub(crate) fn rename_open_snapshot_file(file: &fs::File, dst: &Path) -> Result<()> {
    validate_path_syntax(dst)?;
    let dst_name = dst.file_name().ok_or_else(|| {
        TweakError::Safety(format!(
            "Destination snapshot path must include a file name: {:?}",
            dst
        ))
    })?;
    let dst_wide: Vec<u16> = dst_name.encode_wide().collect();
    if dst_wide.is_empty()
        || dst_wide.contains(&0)
        || dst_wide.contains(&(b'\\' as u16))
        || dst_wide.contains(&(b'/' as u16))
        || dst_wide.contains(&(b':' as u16))
        || dst_wide.as_slice() == [b'.' as u16]
        || dst_wide.as_slice() == [b'.' as u16, b'.' as u16]
    {
        return Err(TweakError::Safety(format!(
            "Destination snapshot file name is invalid for same-directory rename: {:?}",
            dst
        )));
    }

    let file_name_bytes = dst_wide
        .len()
        .checked_mul(size_of::<u16>())
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| {
            TweakError::Safety(format!(
                "Destination snapshot file name is too long: {:?}",
                dst
            ))
        })?;

    let header_offset = offset_of!(FILE_RENAME_INFO, FileName);
    let required_bytes = header_offset
        .checked_add((dst_wide.len() + 1) * size_of::<u16>())
        .ok_or_else(|| {
            TweakError::Safety(format!(
                "Destination snapshot file name is too long: {:?}",
                dst
            ))
        })?;
    let info_size = required_bytes.max(size_of::<FILE_RENAME_INFO>());
    let info_size_u32 = u32::try_from(info_size).map_err(|_| {
        TweakError::Safety(format!(
            "Destination snapshot file name is too long: {:?}",
            dst
        ))
    })?;

    // 8-byte aligned zeroed buffer satisfying align_of::<FILE_RENAME_INFO>().
    let mut buf = vec![0u64; info_size.div_ceil(size_of::<u64>())];
    let rename_ptr = buf.as_mut_ptr() as *mut FILE_RENAME_INFO;

    unsafe {
        (*rename_ptr).Anonymous.ReplaceIfExists = BOOLEAN(1);
        (*rename_ptr).RootDirectory = HANDLE::default();
        (*rename_ptr).FileNameLength = file_name_bytes;
        let name_ptr = addr_of_mut!((*rename_ptr).FileName) as *mut u16;
        copy_nonoverlapping(dst_wide.as_ptr(), name_ptr, dst_wide.len());
        *name_ptr.add(dst_wide.len()) = 0;
    }

    let handle = HANDLE(file.as_raw_handle());
    let mut last_status = 0u32;
    for attempt in 0..5u32 {
        let mut iosb = IO_STATUS_BLOCK::default();
        let status = unsafe {
            NtSetInformationFile(
                handle,
                &mut iosb,
                rename_ptr as *const c_void,
                info_size_u32,
                FileRenameInformation,
            )
        };
        if status.is_ok() {
            return Ok(());
        }
        last_status = status.0 as u32;
        if last_status == STATUS_SHARING_VIOLATION_RAW && attempt + 1 < 5 {
            std::thread::sleep(std::time::Duration::from_millis(10u64 << attempt));
            continue;
        }
        break;
    }

    Err(TweakError::Io(std::io::Error::other(format!(
        "Failed to atomically rename snapshot to {:?}: NTSTATUS(0x{:08X})",
        dst, last_status
    ))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::Security::GetSecurityDescriptorDacl;

    fn verify_sddl_dacl(sddl: PCWSTR, label: &Path) -> Result<()> {
        let sd = parse_sddl(sddl)?;
        let mut dacl_present = BOOL(0);
        let mut dacl_ptr: *mut ACL = std::ptr::null_mut();
        let mut dacl_defaulted = BOOL(0);
        unsafe {
            GetSecurityDescriptorDacl(sd.0, &mut dacl_present, &mut dacl_ptr, &mut dacl_defaulted)
        }
        .map_err(|e| TweakError::Safety(format!("GetSecurityDescriptorDacl failed: {e}")))?;
        assert!(dacl_present.as_bool(), "Test SDDL must include a DACL");
        verify_dacl_entries(dacl_ptr as *const ACL, label)
    }

    #[test]
    fn test_verify_dacl_entries_allows_standard_admin_and_deny_aces() {
        let label = Path::new(r"C:\ProgramData\WindowsTweakTool\Backups");

        assert!(verify_sddl_dacl(SDDL_ADMIN_ONLY_DIR, label).is_ok());
        assert!(verify_sddl_dacl(SDDL_ADMIN_ONLY_FILE, label).is_ok());

        // Standard deny ACE + standard admin allow ACEs must pass.
        assert!(verify_sddl_dacl(
            w!("D:P(D;OICI;FW;;;BU)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"),
            label,
        )
        .is_ok());

        // Read-only standard allow ACE for Users does not grant write bits.
        assert!(verify_sddl_dacl(
            w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FR;;;BU)"),
            label,
        )
        .is_ok());
    }

    #[test]
    fn test_verify_dacl_entries_rejects_non_admin_write_and_conditional_aces() {
        let label = Path::new(r"C:\ProgramData\WindowsTweakTool\Backups");

        // Standard allow ACE granting write to BUILTIN\Users must be rejected.
        let standard_user_write = verify_sddl_dacl(
            w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FW;;;BU)"),
            label,
        );
        assert!(matches!(standard_user_write, Err(TweakError::Safety(_))));

        // Conditional callback allow ACE (XA) for BUILTIN\Users must be rejected and name the ACE type and path.
        let callback_user_write = verify_sddl_dacl(
            w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(XA;OICI;FW;;;BU;(Member_of {SID(BU)}))"),
            label,
        );
        match callback_user_write {
            Err(TweakError::Safety(msg)) => {
                assert!(
                    msg.contains("ACCESS_ALLOWED_CALLBACK_ACE_TYPE"),
                    "Expected rejected ACE type name in error: {msg}"
                );
                assert!(
                    msg.contains("Backups"),
                    "Expected target path in error: {msg}"
                );
            }
            other => panic!("Expected TweakError::Safety for XA ACE, got: {other:?}"),
        }

        // Benign/admin-scoped conditional allow ACE (XA) must still fail closed.
        let callback_admin = verify_sddl_dacl(
            w!("D:P(A;OICI;FA;;;SY)(XA;OICI;FA;;;BA;(Member_of {SID(BA)}))"),
            label,
        );
        assert!(matches!(callback_admin, Err(TweakError::Safety(_))));

        // Conditional callback deny ACE (XD) must also fail closed under the strict allowlist.
        let callback_deny = verify_sddl_dacl(
            w!("D:P(XD;OICI;FW;;;BU;(Member_of {SID(BU)}))(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"),
            label,
        );
        assert!(matches!(callback_deny, Err(TweakError::Safety(_))));
    }

    #[test]
    fn test_verify_ace_entry_fails_closed_on_null_malformed_and_disallowed_aces() {
        let label = Path::new(r"C:\ProgramData\WindowsTweakTool\Backups\snap.json");

        // 1. Null ACE pointer fails closed.
        let null_res = unsafe { verify_ace_entry(std::ptr::null(), 0x1000, 0x2000, 0, label) };
        assert!(matches!(null_res, Err(TweakError::Safety(_))));

        // 2. Non-standard ACE types (compound, object, callback object, unknown) fail closed with type name.
        for (ace_type, expected_name) in [
            (
                ACCESS_ALLOWED_COMPOUND_ACE_TYPE_U8,
                "ACCESS_ALLOWED_COMPOUND_ACE_TYPE",
            ),
            (
                ACCESS_ALLOWED_OBJECT_ACE_TYPE_U8,
                "ACCESS_ALLOWED_OBJECT_ACE_TYPE",
            ),
            (
                ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE_U8,
                "ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE",
            ),
            (0xFE, "UNKNOWN_ACE_TYPE"),
        ] {
            #[repr(C, align(4))]
            struct RawAce([u8; 24]);

            let mut raw = RawAce([0u8; 24]);
            raw.0[0] = ace_type;
            raw.0[2..4].copy_from_slice(&(24u16).to_le_bytes());

            let ptr = raw.0.as_ptr() as *const c_void;
            let start = ptr as usize;
            let end = start + raw.0.len();
            let res = unsafe { verify_ace_entry(ptr, start, end, 0, label) };
            match res {
                Err(TweakError::Safety(msg)) => {
                    assert!(
                        msg.contains(expected_name),
                        "Expected {expected_name} in error: {msg}"
                    );
                    assert!(
                        msg.contains("snap.json"),
                        "Expected target path in error: {msg}"
                    );
                }
                other => {
                    panic!("Expected TweakError::Safety for ACE type {ace_type}, got: {other:?}")
                }
            }
        }

        // 3. Truncated ACCESS_ALLOWED_ACE (AceSize < minimum) fails closed.
        #[repr(C, align(4))]
        struct SmallAce([u8; 16]);
        let mut truncated = SmallAce([0u8; 16]);
        truncated.0[0] = ACCESS_ALLOWED_ACE_TYPE_U8;
        truncated.0[2..4].copy_from_slice(&(8u16).to_le_bytes());
        let ptr = truncated.0.as_ptr() as *const c_void;
        let start = ptr as usize;
        let res = unsafe { verify_ace_entry(ptr, start, start + truncated.0.len(), 0, label) };
        assert!(matches!(res, Err(TweakError::Safety(_))));

        // 4. Invalid SID (bad Revision = 99) fails closed.
        let mut bad_sid = SmallAce([0u8; 16]);
        bad_sid.0[0] = ACCESS_ALLOWED_ACE_TYPE_U8;
        bad_sid.0[2..4].copy_from_slice(&(16u16).to_le_bytes());
        bad_sid.0[8] = 99; // invalid SID revision
        let ptr = bad_sid.0.as_ptr() as *const c_void;
        let start = ptr as usize;
        let res = unsafe { verify_ace_entry(ptr, start, start + bad_sid.0.len(), 0, label) };
        assert!(matches!(res, Err(TweakError::Safety(_))));

        // 5. SID whose declared length (8 + 4*4 = 24 bytes) exceeds AceSize (16 bytes) fails closed.
        let mut oversized_sid = SmallAce([0u8; 16]);
        oversized_sid.0[0] = ACCESS_ALLOWED_ACE_TYPE_U8;
        oversized_sid.0[2..4].copy_from_slice(&(16u16).to_le_bytes());
        oversized_sid.0[8] = 1; // SID_REVISION
        oversized_sid.0[9] = 4; // SubAuthorityCount = 4 -> 24-byte SID, does not fit in 16-byte ACE
        oversized_sid.0[15] = 5; // SECURITY_NT_AUTHORITY
        let ptr = oversized_sid.0.as_ptr() as *const c_void;
        let start = ptr as usize;
        let res = unsafe { verify_ace_entry(ptr, start, start + oversized_sid.0.len(), 0, label) };
        assert!(matches!(res, Err(TweakError::Safety(_))));
    }

    #[test]
    fn test_replace_untrusted_backup_dir_keeps_old_files_and_creates_trusted_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(APP_DATA_DIR_NAME);
        let dir = root.join("Backups");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("snapshot_old.json"), "old").unwrap();
        assert!(verify_admin_only_directory_security(&dir).is_err());

        let (guards, moved_to) = replace_untrusted_backup_dir(&dir).unwrap();
        drop(guards);

        // The whole app folder is untrusted, so it moves as one piece with its files intact.
        assert_eq!(moved_to.parent(), Some(tmp.path()));
        assert_eq!(
            fs::read_to_string(moved_to.join("Backups").join("snapshot_old.json")).unwrap(),
            "old"
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        if crate::is_elevated() {
            verify_admin_only_directory_security(&dir).unwrap();
            verify_admin_only_directory_security(&root).unwrap();
        }
    }

    #[test]
    fn test_replace_untrusted_backup_dir_never_moves_a_foreign_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("SomeoneElse");
        let dir = parent.join("Backups");
        fs::create_dir_all(&dir).unwrap();
        fs::write(parent.join("keep.txt"), "keep").unwrap();

        let (guards, moved_to) = replace_untrusted_backup_dir(&dir).unwrap();
        drop(guards);

        assert_eq!(moved_to.parent(), Some(parent.as_path()));
        assert!(parent.join("keep.txt").is_file());
        assert!(dir.is_dir());
    }
}
