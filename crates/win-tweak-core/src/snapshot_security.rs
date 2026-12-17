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
use std::ptr::{addr_of_mut, copy_nonoverlapping};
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
    AclSizeInformation, GetAce, GetAclInformation, GetSecurityDescriptorControl, IsWellKnownSid,
    WinBuiltinAdministratorsSid, WinLocalSystemSid, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
    ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, SE_DACL_PRESENT, SE_DACL_PROTECTED,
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
const ACCESS_ALLOWED_OBJECT_ACE_TYPE_U8: u8 = 5;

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
        .join("WindowsTweakTool")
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

/// Verifies on an open kernel handle that:
/// 1. Owner is `BUILTIN\Administrators` or `NT AUTHORITY\SYSTEM`.
/// 2. DACL is present and non-NULL (and if `require_protected_dacl`, `SE_DACL_PROTECTED` is set).
/// 3. No `ACCESS_ALLOWED_ACE` grants write/modify/delete/ownership/ACL permissions to any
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

    let mut acl_info = ACL_SIZE_INFORMATION::default();
    unsafe {
        GetAclInformation(
            dacl as *const ACL,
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

    for i in 0..acl_info.AceCount {
        let mut ace_ptr: *mut c_void = std::ptr::null_mut();
        unsafe { GetAce(dacl as *const ACL, i, &mut ace_ptr) }.map_err(|e| {
            TweakError::Safety(format!(
                "Failed to read DACL entry {} for {:?}: {e}",
                i, label
            ))
        })?;
        if ace_ptr.is_null() {
            continue;
        }
        let header = unsafe { &*(ace_ptr as *const ACE_HEADER) };
        if header.AceType == ACCESS_ALLOWED_ACE_TYPE_U8 {
            let ace = unsafe { &*(ace_ptr as *const ACCESS_ALLOWED_ACE) };
            let sid = PSID(&ace.SidStart as *const u32 as *mut c_void);
            if !unsafe { is_admin_or_system_sid(sid) }
                && (ace.Mask & NON_ADMIN_DISALLOWED_WRITE_MASK) != 0
            {
                return Err(TweakError::Safety(format!(
                    "Refusing untrusted snapshot path {:?}: DACL grants write/modify access (mask=0x{:08x}) to a non-administrator principal",
                    label, ace.Mask
                )));
            }
        } else if header.AceType == ACCESS_ALLOWED_OBJECT_ACE_TYPE_U8 {
            return Err(TweakError::Safety(format!(
                "Refusing untrusted snapshot path {:?}: unexpected object allow ACE in DACL",
                label
            )));
        }
    }

    Ok(())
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
    let mut sd_guard: Option<LocalFreeSdGuard> = None;
    let elevated = crate::is_elevated();
    if elevated {
        sd_guard = Some(parse_sddl(SDDL_ADMIN_ONLY_DIR)?);
    }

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
            let sd_ptr = sd_guard
                .as_ref()
                .map(|g| g.0 .0)
                .unwrap_or(std::ptr::null_mut());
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

/// Creates a new WAL sidecar file with `CREATE_NEW`, `FILE_FLAG_OPEN_REPARSE_POINT`,
/// standard Windows share flags, and (when elevated) a protected Admin/SYSTEM-only DACL.
pub(crate) fn create_protected_wal_file(path: &Path) -> Result<fs::File> {
    validate_path_syntax(path)?;
    let wide = path_to_wide_checked(path)?;

    let sd_guard = if crate::is_elevated() {
        Some(parse_sddl(SDDL_ADMIN_ONLY_FILE)?)
    } else {
        None
    };
    let sa = sd_guard.as_ref().map(|sd| SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 .0,
        bInheritHandle: false.into(),
    });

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

    let sd_guard = if crate::is_elevated() {
        Some(parse_sddl(SDDL_ADMIN_ONLY_FILE)?)
    } else {
        None
    };
    let sa = sd_guard.as_ref().map(|sd| SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 .0,
        bInheritHandle: false.into(),
    });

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
