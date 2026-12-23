use crate::error::{Result, TweakError};
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::core::{PCWSTR, PWSTR};
use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    FileDispositionInformation, NtCreateFile, NtSetInformationFile, FILE_DIRECTORY_FILE,
    FILE_DISPOSITION_INFORMATION, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_REPARSE_POINT,
    FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_OPTIONS,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_NO_MORE_FILES, HANDLE, INVALID_HANDLE_VALUE, NTSTATUS, UNICODE_STRING,
};
#[cfg(test)]
use windows::Win32::Foundation::{
    ERROR_DELETE_PENDING, ERROR_DIR_NOT_EMPTY, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FileDispositionInfo, FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo,
    GetFileInformationByHandle, GetFileInformationByHandleEx, SetFileInformationByHandle,
    BY_HANDLE_FILE_INFORMATION, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_DIRECTORY,
    FILE_DISPOSITION_INFO, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO, FILE_SHARE_DELETE, FILE_SHARE_MODE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;

const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
pub(crate) const STATUS_ACCESS_DENIED_RAW: i32 = 0xC000_0022_u32 as i32;
pub(crate) const STATUS_OBJECT_NAME_NOT_FOUND_RAW: i32 = 0xC000_0034_u32 as i32;
pub(crate) const STATUS_OBJECT_PATH_NOT_FOUND_RAW: i32 = 0xC000_003A_u32 as i32;
pub(crate) const STATUS_SHARING_VIOLATION_RAW: i32 = 0xC000_0043_u32 as i32;
pub(crate) const STATUS_LOCK_NOT_GRANTED_RAW: i32 = 0xC000_0055_u32 as i32;
pub(crate) const STATUS_DELETE_PENDING_RAW: i32 = 0xC000_0056_u32 as i32;
pub(crate) const STATUS_DIRECTORY_NOT_EMPTY_RAW: i32 = 0xC000_0101_u32 as i32;
pub(crate) const STATUS_CANNOT_DELETE_RAW: i32 = 0xC000_0121_u32 as i32;
pub(crate) const STATUS_FILE_DELETED_RAW: i32 = 0xC000_0123_u32 as i32;
const MAX_CLEANUP_DEPTH: usize = 128;

pub const FILE_ATTRIBUTE_REPARSE_POINT_MASK: u32 = 0x00000400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeletionFailureKind {
    TransientLock,
    HardSafety,
}

pub(crate) fn classify_deletion_ntstatus(status: NTSTATUS) -> DeletionFailureKind {
    match status.0 {
        STATUS_SHARING_VIOLATION_RAW
        | STATUS_LOCK_NOT_GRANTED_RAW
        | STATUS_DELETE_PENDING_RAW
        | STATUS_CANNOT_DELETE_RAW => DeletionFailureKind::TransientLock,
        STATUS_ACCESS_DENIED_RAW => DeletionFailureKind::HardSafety,
        _ => DeletionFailureKind::HardSafety,
    }
}

#[cfg(test)]
pub(crate) fn classify_disposition_error(err: &windows::core::Error) -> DeletionFailureKind {
    let code = err.code();
    if code == ERROR_SHARING_VIOLATION.to_hresult()
        || code == ERROR_LOCK_VIOLATION.to_hresult()
        || code == ERROR_DELETE_PENDING.to_hresult()
    {
        DeletionFailureKind::TransientLock
    } else {
        DeletionFailureKind::HardSafety
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CleanupStats {
    pub bytes_freed: u64,
    pub files_removed: u64,
    pub dirs_removed: u64,
    pub files_failed: u64,
    pub dirs_failed: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BestEffortCleanupStats {
    pub bytes_freed: u64,
    pub files_removed: u64,
    pub dirs_removed: u64,
    pub files_skipped_locked: u64,
    pub dirs_skipped_locked: u64,
    pub dirs_skipped_non_empty: u64,
    pub warnings: Vec<String>,
}

impl BestEffortCleanupStats {
    pub fn merge(&mut self, other: Self) {
        self.bytes_freed = self.bytes_freed.saturating_add(other.bytes_freed);
        self.files_removed = self.files_removed.saturating_add(other.files_removed);
        self.dirs_removed = self.dirs_removed.saturating_add(other.dirs_removed);
        self.files_skipped_locked = self
            .files_skipped_locked
            .saturating_add(other.files_skipped_locked);
        self.dirs_skipped_locked = self
            .dirs_skipped_locked
            .saturating_add(other.dirs_skipped_locked);
        self.dirs_skipped_non_empty = self
            .dirs_skipped_non_empty
            .saturating_add(other.dirs_skipped_non_empty);
        self.warnings.extend(other.warnings);
    }

    pub fn has_skipped(&self) -> bool {
        self.files_skipped_locked > 0
            || self.dirs_skipped_locked > 0
            || self.dirs_skipped_non_empty > 0
    }

    pub fn partial_skip_warning(&self, label: &str) -> Option<String> {
        if !self.has_skipped() {
            return None;
        }
        let mut parts = Vec::new();
        if self.files_skipped_locked > 0 {
            parts.push(format!("{} locked file(s)", self.files_skipped_locked));
        }
        if self.dirs_skipped_locked > 0 {
            parts.push(format!("{} locked folder(s)", self.dirs_skipped_locked));
        }
        if self.dirs_skipped_non_empty > 0 {
            parts.push(format!(
                "{} non-empty folder(s)",
                self.dirs_skipped_non_empty
            ));
        }
        Some(format!(
            "{}: skipped {} still in use by running processes",
            label,
            parts.join(", ")
        ))
    }
}

pub fn is_reparse_point(path: &Path) -> bool {
    if let Ok(meta) = fs::symlink_metadata(path) {
        (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0
    } else {
        false
    }
}

/// Returns true if `path` has no `..` traversal components and contains a `Temp` directory component.
pub fn is_scoped_temp_path(path: &Path) -> bool {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    path.components().any(|c| {
        matches!(
            c,
            std::path::Component::Normal(s) if s.to_string_lossy().eq_ignore_ascii_case("temp")
        )
    })
}

pub(crate) fn shell_folder(id: u32) -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::UI::Shell::SHGetFolderPathW;
    let mut buffer = [0u16; 260];
    unsafe { SHGetFolderPathW(None, id as i32, None, 0, &mut buffer) }
        .map_err(|e| TweakError::System(format!("Cannot resolve Windows folder {id}: {e}")))?;
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..end]));
    if !path.is_absolute() {
        return Err(TweakError::Safety(format!(
            "Invalid Windows folder path: {path:?}"
        )));
    }
    Ok(path)
}

pub(crate) fn local_app_data() -> Result<PathBuf> {
    shell_folder(windows::Win32::UI::Shell::CSIDL_LOCAL_APPDATA)
}

pub(crate) fn program_data() -> Result<PathBuf> {
    shell_folder(windows::Win32::UI::Shell::CSIDL_COMMON_APPDATA)
}

pub(crate) fn windows_directory() -> Result<PathBuf> {
    shell_folder(windows::Win32::UI::Shell::CSIDL_WINDOWS)
}

pub fn temporary_cache_dirs() -> Result<Vec<PathBuf>> {
    Ok(vec![
        local_app_data()?.join("Temp"),
        windows_directory()?.join("Temp"),
    ])
}

pub struct SafeHandle(pub HANDLE);
impl Drop for SafeHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn path_to_wide_checked(path: &Path) -> Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = Vec::new();
    for unit in path.as_os_str().encode_wide() {
        if unit == 0 {
            return Err(TweakError::Safety(format!(
                "Path contains interior NUL byte: {:?}",
                path
            )));
        }
        wide.push(unit);
    }
    wide.push(0);
    Ok(wide)
}

fn open_handle_with_info(
    path: &Path,
    desired_access: u32,
    share_mode: FILE_SHARE_MODE,
    extra_flags: FILE_FLAGS_AND_ATTRIBUTES,
    context: &str,
) -> Result<(SafeHandle, BY_HANDLE_FILE_INFORMATION)> {
    let wide = path_to_wide_checked(path)?;

    let handle_raw = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            desired_access,
            share_mode,
            None,
            OPEN_EXISTING,
            extra_flags | FILE_FLAG_OPEN_REPARSE_POINT, // DO NOT FOLLOW REPARSE POINTS!
            None,
        )
    };

    let handle = match handle_raw {
        Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
        Err(e) => {
            return Err(TweakError::Safety(format!(
                "Failed to open handle for {} {:?}: {}",
                context, path, e
            )));
        }
        _ => {
            return Err(TweakError::Safety(format!(
                "Invalid handle returned for {} {:?}",
                context, path
            )));
        }
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query information by handle for {} {:?}: {}",
            context, path, e
        )));
    }

    Ok((handle, info))
}

fn child_name_to_wide_checked(child_name: &OsStr) -> Result<Vec<u16>> {
    let mut wide: Vec<u16> = Vec::new();
    for unit in child_name.encode_wide() {
        if unit == 0 || unit == b'\\' as u16 || unit == b'/' as u16 {
            return Err(TweakError::Safety(format!(
                "Invalid direct child name: {:?}",
                child_name
            )));
        }
        wide.push(unit);
    }
    if wide.is_empty()
        || wide.as_slice() == [b'.' as u16]
        || wide.as_slice() == [b'.' as u16, b'.' as u16]
    {
        return Err(TweakError::Safety(format!(
            "Invalid direct child name: {:?}",
            child_name
        )));
    }
    if wide.len() * 2 > u16::MAX as usize {
        return Err(TweakError::Safety(format!(
            "Child name exceeds UNICODE_STRING limit: {:?}",
            child_name
        )));
    }
    Ok(wide)
}

pub(crate) fn open_child_handle_relative(
    parent_handle: HANDLE,
    child_name: &OsStr,
    desired_access: u32,
    share_access: FILE_SHARE_MODE,
    create_options: NTCREATEFILE_CREATE_OPTIONS,
) -> Result<std::result::Result<SafeHandle, NTSTATUS>> {
    let mut wide = child_name_to_wide_checked(child_name)?;
    let byte_len = (wide.len() * 2) as u16;
    let unicode_name = UNICODE_STRING {
        Length: byte_len,
        MaximumLength: byte_len,
        Buffer: PWSTR::from_raw(wide.as_mut_ptr()),
    };
    let obj_attrs = OBJECT_ATTRIBUTES {
        Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent_handle,
        ObjectName: &unicode_name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut handle = HANDLE::default();
    let mut iosb = IO_STATUS_BLOCK::default();
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            FILE_ACCESS_RIGHTS(desired_access),
            &obj_attrs,
            &mut iosb,
            None,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            share_access,
            FILE_OPEN,
            create_options,
            None,
            0,
        )
    };
    if status.is_err() {
        return Ok(Err(status));
    }
    if handle.is_invalid() || handle == INVALID_HANDLE_VALUE {
        return Err(TweakError::Safety(format!(
            "Invalid handle returned for relative open of {:?}",
            child_name
        )));
    }
    Ok(Ok(SafeHandle(handle)))
}

struct DirEntryInfo {
    name: OsString,
    attributes: u32,
}

fn enumerate_dir_entries_by_handle(dir_handle: HANDLE) -> Result<Vec<DirEntryInfo>> {
    // 64 KiB buffer aligned to 8 bytes as required by FILE_ID_BOTH_DIR_INFO.
    let mut buffer = vec![0u64; 8192];
    let buf_bytes = buffer.len() * std::mem::size_of::<u64>();
    let mut entries = Vec::new();
    let mut first = true;
    let fixed_offset = std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
    let align = std::mem::align_of::<FILE_ID_BOTH_DIR_INFO>();

    loop {
        let info_class = if first {
            first = false;
            FileIdBothDirectoryRestartInfo
        } else {
            FileIdBothDirectoryInfo
        };

        let res = unsafe {
            GetFileInformationByHandleEx(
                dir_handle,
                info_class,
                buffer.as_mut_ptr() as *mut std::ffi::c_void,
                buf_bytes as u32,
            )
        };

        if let Err(e) = res {
            if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                break;
            }
            return Err(TweakError::Safety(format!(
                "Failed to enumerate directory via handle: {}",
                e
            )));
        }

        let base_ptr = buffer.as_ptr() as *const u8;
        let mut offset = 0usize;
        loop {
            if !offset.is_multiple_of(align)
                || offset > buf_bytes
                || buf_bytes - offset < std::mem::size_of::<FILE_ID_BOTH_DIR_INFO>()
            {
                return Err(TweakError::Safety(
                    "Corrupted directory enumeration buffer from GetFileInformationByHandleEx"
                        .to_string(),
                ));
            }

            let entry_ptr = unsafe { base_ptr.add(offset) as *const FILE_ID_BOTH_DIR_INFO };
            let (next_offset, attributes, name_len_bytes) = unsafe {
                (
                    (*entry_ptr).NextEntryOffset,
                    (*entry_ptr).FileAttributes,
                    (*entry_ptr).FileNameLength as usize,
                )
            };

            if name_len_bytes % 2 != 0
                || offset
                    .checked_add(fixed_offset)
                    .and_then(|v| v.checked_add(name_len_bytes))
                    .is_none_or(|end| end > buf_bytes)
            {
                return Err(TweakError::Safety(
                    "Corrupted file name length in GetFileInformationByHandleEx buffer".to_string(),
                ));
            }

            let name_units = name_len_bytes / 2;
            let name_slice = unsafe {
                let name_ptr = std::ptr::addr_of!((*entry_ptr).FileName) as *const u16;
                std::slice::from_raw_parts(name_ptr, name_units)
            };

            if name_slice != [b'.' as u16] && name_slice != [b'.' as u16, b'.' as u16] {
                entries.push(DirEntryInfo {
                    name: OsString::from_wide(name_slice),
                    attributes,
                });
            }

            if next_offset == 0 {
                break;
            }
            offset = match offset.checked_add(next_offset as usize) {
                Some(next) if next <= buf_bytes => next,
                _ => {
                    return Err(TweakError::Safety(
                        "Invalid NextEntryOffset in GetFileInformationByHandleEx buffer"
                            .to_string(),
                    ));
                }
            };
        }
    }

    Ok(entries)
}

pub(crate) fn open_verified_dir_handle_relative_status(
    parent_handle: HANDLE,
    child_name: &OsStr,
    display_path: &Path,
) -> Result<std::result::Result<SafeHandle, NTSTATUS>> {
    let handle = match open_child_handle_relative(
        parent_handle,
        child_name,
        0x0001 | 0x0080 | 0x0010_0000, // FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE
        FILE_SHARE_READ,
        FILE_DIRECTORY_FILE
            | FILE_OPEN_FOR_BACKUP_INTENT
            | FILE_OPEN_REPARSE_POINT
            | FILE_SYNCHRONOUS_IO_NONALERT,
    )? {
        Ok(h) => h,
        Err(status) => return Ok(Err(status)),
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query directory information for {:?}: {}",
            display_path, e
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Err(TweakError::Safety(format!(
            "Directory {:?} is a reparse point or junction",
            display_path
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) == 0 {
        return Err(TweakError::Safety(format!(
            "Path {:?} is not a directory",
            display_path
        )));
    }

    Ok(Ok(handle))
}

fn open_verified_dir_handle_relative(
    parent_handle: HANDLE,
    child_name: &OsStr,
    display_path: &Path,
) -> Result<SafeHandle> {
    match open_verified_dir_handle_relative_status(parent_handle, child_name, display_path)? {
        Ok(h) => Ok(h),
        Err(status) => Err(TweakError::Safety(format!(
            "Failed to open directory handle for {:?}: NTSTATUS(0x{:08X})",
            display_path, status.0 as u32
        ))),
    }
}

enum FileDeleteOutcome {
    Removed(u64),
    NotFound,
    SkippedLocked(String),
    NonRegularTarget(String),
}

enum DirDeleteOutcome {
    Removed,
    NotFound,
    SkippedLocked(String),
    NotEmpty(String),
    NonRegularTarget(String),
}

fn set_delete_disposition_ntstatus(handle: HANDLE) -> NTSTATUS {
    let mut iosb = IO_STATUS_BLOCK::default();
    let disp = FILE_DISPOSITION_INFORMATION {
        DeleteFile: windows::Win32::Foundation::BOOLEAN(1),
    };
    unsafe {
        NtSetInformationFile(
            handle,
            &mut iosb,
            &disp as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFORMATION>() as u32,
            FileDispositionInformation,
        )
    }
}

fn delete_opened_file_handle_classified(
    handle: SafeHandle,
    parent_handle: HANDLE,
    child_name: &OsStr,
    display_path: &Path,
    file_size: u64,
    allow_not_found: bool,
) -> Result<FileDeleteOutcome> {
    let status = set_delete_disposition_ntstatus(handle.0);
    if status.is_err() {
        if allow_not_found && status.0 == STATUS_FILE_DELETED_RAW {
            return Ok(FileDeleteOutcome::NotFound);
        }
        if classify_deletion_ntstatus(status) == DeletionFailureKind::TransientLock {
            return Ok(FileDeleteOutcome::SkippedLocked(format!(
                "Skipped locked file {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
        return Err(TweakError::Safety(format!(
            "Handle-based deletion (FileDispositionInformation) failed for {:?}: NTSTATUS(0x{:08X})",
            display_path, status.0 as u32
        )));
    }

    // Close our handle so NTFS unlinks the file immediately if no other handle is open.
    // If another process holds the file open with FILE_SHARE_DELETE, the entry remains in
    // STATUS_DELETE_PENDING until that handle closes; probing relative to parent_handle
    // distinguishes completed removal from a pending deletion.
    drop(handle);

    match open_child_handle_relative(
        parent_handle,
        child_name,
        0x0080 | 0x0010_0000, // FILE_READ_ATTRIBUTES | SYNCHRONIZE
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )? {
        Err(status)
            if status.0 == STATUS_OBJECT_NAME_NOT_FOUND_RAW
                || status.0 == STATUS_OBJECT_PATH_NOT_FOUND_RAW =>
        {
            Ok(FileDeleteOutcome::Removed(file_size))
        }
        Err(status) if classify_deletion_ntstatus(status) == DeletionFailureKind::TransientLock => {
            Ok(FileDeleteOutcome::SkippedLocked(format!(
                "Skipped file {:?} pending deletion (held open by another process): NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )))
        }
        Ok(_reopened_handle) => Ok(FileDeleteOutcome::SkippedLocked(format!(
            "Skipped file {:?} still present after deletion disposition",
            display_path
        ))),
        Err(status) => Err(TweakError::Safety(format!(
            "Failed to verify deletion of {:?}: NTSTATUS(0x{:08X})",
            display_path, status.0 as u32
        ))),
    }
}

fn safe_delete_file_via_handle_classified(
    parent_handle: HANDLE,
    child_name: &OsStr,
    display_path: &Path,
    allow_not_found: bool,
) -> Result<FileDeleteOutcome> {
    let handle = match open_child_handle_relative(
        parent_handle,
        child_name,
        0x0001_0000 | 0x0080 | 0x0010_0000, // DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )? {
        Ok(h) => h,
        Err(status)
            if allow_not_found
                && (status.0 == STATUS_OBJECT_NAME_NOT_FOUND_RAW
                    || status.0 == STATUS_OBJECT_PATH_NOT_FOUND_RAW) =>
        {
            return Ok(FileDeleteOutcome::NotFound);
        }
        Err(status) if classify_deletion_ntstatus(status) == DeletionFailureKind::TransientLock => {
            return Ok(FileDeleteOutcome::SkippedLocked(format!(
                "Skipped locked file {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
        Err(status) => {
            return Err(TweakError::Safety(format!(
                "Failed to open handle for file deletion {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query file information by handle for {:?}: {}",
            display_path, e
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Ok(FileDeleteOutcome::NonRegularTarget(format!(
            "Target {:?} is a reparse point or junction",
            display_path
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
        return Ok(FileDeleteOutcome::NonRegularTarget(format!(
            "Target {:?} is a directory, not a regular file",
            display_path
        )));
    }

    let file_size = ((info.nFileSizeHigh as u64) << 32) | (info.nFileSizeLow as u64);

    delete_opened_file_handle_classified(
        handle,
        parent_handle,
        child_name,
        display_path,
        file_size,
        allow_not_found,
    )
}

fn safe_delete_dir_via_parent_handle_classified(
    parent_handle: HANDLE,
    child_name: &OsStr,
    display_path: &Path,
    allow_not_found: bool,
) -> Result<DirDeleteOutcome> {
    let handle = match open_child_handle_relative(
        parent_handle,
        child_name,
        0x0001_0000 | 0x0080 | 0x0010_0000, // DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN_FOR_BACKUP_INTENT | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )? {
        Ok(h) => h,
        Err(status)
            if allow_not_found
                && (status.0 == STATUS_OBJECT_NAME_NOT_FOUND_RAW
                    || status.0 == STATUS_OBJECT_PATH_NOT_FOUND_RAW) =>
        {
            return Ok(DirDeleteOutcome::NotFound);
        }
        Err(status) if classify_deletion_ntstatus(status) == DeletionFailureKind::TransientLock => {
            return Ok(DirDeleteOutcome::SkippedLocked(format!(
                "Skipped locked directory {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
        Err(status) => {
            return Err(TweakError::Safety(format!(
                "Failed to open handle for directory deletion {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query directory information by handle for {:?}: {}",
            display_path, e
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Ok(DirDeleteOutcome::NonRegularTarget(format!(
            "Directory {:?} is a reparse point or junction",
            display_path
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) == 0 {
        return Ok(DirDeleteOutcome::NonRegularTarget(format!(
            "Path {:?} is not a directory",
            display_path
        )));
    }

    let status = set_delete_disposition_ntstatus(handle.0);
    if status.is_err() {
        if status.0 == STATUS_DIRECTORY_NOT_EMPTY_RAW {
            return Ok(DirDeleteOutcome::NotEmpty(format!(
                "Skipped non-empty directory {:?} containing locked entries",
                display_path
            )));
        }
        if allow_not_found && status.0 == STATUS_FILE_DELETED_RAW {
            return Ok(DirDeleteOutcome::NotFound);
        }
        if classify_deletion_ntstatus(status) == DeletionFailureKind::TransientLock {
            return Ok(DirDeleteOutcome::SkippedLocked(format!(
                "Skipped locked directory {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
        return Err(TweakError::Safety(format!(
            "Handle-based directory deletion (FileDispositionInformation) failed for {:?}: NTSTATUS(0x{:08X})",
            display_path, status.0 as u32
        )));
    }

    Ok(DirDeleteOutcome::Removed)
}

/// Internal helper: deletes a file safely relative to an open parent directory handle without
/// following reparse points, returning `Ok(Some(file_size))` if removed or `Ok(None)` if skipped
/// (reparse point or directory).
fn safe_delete_file_via_handle_with_size(
    parent_handle: HANDLE,
    child_name: &OsStr,
    display_path: &Path,
) -> Result<Option<u64>> {
    let handle = match open_child_handle_relative(
        parent_handle,
        child_name,
        0x0001_0000 | 0x0080 | 0x0010_0000, // DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )? {
        Ok(h) => h,
        Err(status) => {
            return Err(TweakError::Safety(format!(
                "Failed to open handle for file deletion {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
    };

    // Verify handle identity and attributes directly on open kernel handle
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query file information by handle for {:?}: {}",
            display_path, e
        )));
    }

    // Reparse point check: MUST NOT be a reparse point
    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Ok(None);
    }

    // Must be a file, not a directory
    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
        return Ok(None);
    }

    let file_size = ((info.nFileSizeHigh as u64) << 32) | (info.nFileSizeLow as u64);

    // Delete directly via handle using FileDispositionInfo
    let disp = FILE_DISPOSITION_INFO {
        DeleteFile: windows::Win32::Foundation::BOOLEAN(1),
    };

    let set_res = unsafe {
        SetFileInformationByHandle(
            handle.0,
            FileDispositionInfo,
            &disp as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };

    if let Err(e) = set_res {
        return Err(TweakError::Safety(format!(
            "Handle-based deletion (FileDispositionInfo) failed for {:?}: {}",
            display_path, e
        )));
    }

    Ok(Some(file_size))
}

fn safe_delete_optional_file_relative(
    parent_handle: HANDLE,
    child_name: &OsStr,
    display_path: &Path,
) -> Result<()> {
    let handle = match open_child_handle_relative(
        parent_handle,
        child_name,
        0x0001_0000 | 0x0080 | 0x0010_0000, // DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )? {
        Ok(h) => h,
        Err(status)
            if status.0 == STATUS_OBJECT_NAME_NOT_FOUND_RAW
                || status.0 == STATUS_OBJECT_PATH_NOT_FOUND_RAW =>
        {
            return Ok(());
        }
        Err(status) => {
            return Err(TweakError::Safety(format!(
                "Failed to open handle for file deletion {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query file information by handle for {:?}: {}",
            display_path, e
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0
    {
        return Err(TweakError::Safety(format!(
            "Skipped non-cache file: {display_path:?}"
        )));
    }

    let disp = FILE_DISPOSITION_INFO {
        DeleteFile: windows::Win32::Foundation::BOOLEAN(1),
    };
    let set_res = unsafe {
        SetFileInformationByHandle(
            handle.0,
            FileDispositionInfo,
            &disp as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if let Err(e) = set_res {
        return Err(TweakError::Safety(format!(
            "Handle-based deletion (FileDispositionInfo) failed for {:?}: {}",
            display_path, e
        )));
    }

    Ok(())
}

fn has_dot_or_parent_segment(path: &Path) -> bool {
    if path.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir | std::path::Component::CurDir
        ) || matches!(c, std::path::Component::Normal(s) if s == "." || s == "..")
    }) {
        return true;
    }

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let rest = if wide.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16])
        || wide.starts_with(&[b'\\' as u16, b'\\' as u16, b'.' as u16, b'\\' as u16])
    {
        &wide[4..]
    } else {
        &wide[..]
    };

    rest.split(|&u| u == b'\\' as u16 || u == b'/' as u16)
        .any(|seg| seg == [b'.' as u16] || seg == [b'.' as u16, b'.' as u16])
}

fn lock_deletion_parent<'a>(
    path: &'a Path,
    context: &str,
) -> Result<(Vec<SafeHandle>, HANDLE, &'a OsStr)> {
    if !path.is_absolute() {
        return Err(TweakError::Safety(format!(
            "Failed to open handle for {} {:?}: path must be absolute",
            context, path
        )));
    }
    if has_dot_or_parent_segment(path) {
        return Err(TweakError::Safety(format!(
            "Failed to open handle for {} {:?}: path must not contain '.' or '..' components",
            context, path
        )));
    }
    let parent = path.parent().ok_or_else(|| {
        TweakError::Safety(format!(
            "Failed to open handle for {} {:?}: missing parent directory",
            context, path
        ))
    })?;
    let child_name = path.file_name().ok_or_else(|| {
        TweakError::Safety(format!(
            "Failed to open handle for {} {:?}: missing target name",
            context, path
        ))
    })?;
    let parent_guard = lock_local_directory(parent)?;
    let parent_handle = parent_guard
        .last()
        .ok_or_else(|| {
            TweakError::Safety(format!(
                "Failed to lock parent directory for {} {:?}",
                context, path
            ))
        })?
        .0;
    Ok((parent_guard, parent_handle, child_name))
}

/// Deletes a file safely using an open Windows handle without following reparse points.
/// Locks and verifies every ancestor directory from the volume root before opening the target.
/// Checks reparse attributes on the opened handle.
/// Returns Ok(true) if removed, Ok(false) if skipped (e.g. reparse point or directory detected on handle),
/// or Err on I/O failure.
pub fn safe_delete_file_via_handle(path: &Path) -> Result<bool> {
    let (parent_guard, parent_handle, child_name) = lock_deletion_parent(path, "file deletion")?;
    let deleted = safe_delete_file_via_handle_with_size(parent_handle, child_name, path)?.is_some();
    drop(parent_guard);
    Ok(deleted)
}

/// Deletes an empty directory safely relative to an open parent directory handle without
/// following reparse points.
/// Checks reparse attributes on the opened handle.
/// Returns Ok(true) if removed, Ok(false) if skipped (e.g. reparse point or non-directory detected on handle),
/// or Err on I/O failure.
fn safe_delete_dir_via_parent_handle(
    parent_handle: HANDLE,
    child_name: &OsStr,
    display_path: &Path,
) -> Result<bool> {
    let handle = match open_child_handle_relative(
        parent_handle,
        child_name,
        0x0001_0000 | 0x0080 | 0x0010_0000, // DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN_FOR_BACKUP_INTENT | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )? {
        Ok(h) => h,
        Err(status) => {
            return Err(TweakError::Safety(format!(
                "Failed to open handle for directory deletion {:?}: NTSTATUS(0x{:08X})",
                display_path, status.0 as u32
            )));
        }
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query directory information by handle for {:?}: {}",
            display_path, e
        )));
    }

    // Reparse point check on the open handle: MUST NOT be a reparse point
    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Ok(false);
    }

    // Must be a directory
    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) == 0 {
        return Ok(false);
    }

    let disp = FILE_DISPOSITION_INFO {
        DeleteFile: windows::Win32::Foundation::BOOLEAN(1),
    };

    let set_res = unsafe {
        SetFileInformationByHandle(
            handle.0,
            FileDispositionInfo,
            &disp as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };

    if let Err(e) = set_res {
        return Err(TweakError::Safety(format!(
            "Handle-based directory deletion (FileDispositionInfo) failed for {:?}: {}",
            display_path, e
        )));
    }

    Ok(true)
}

/// Deletes an empty directory safely using an open Windows handle without following reparse points.
/// Locks and verifies every ancestor directory from the volume root before opening the target.
/// Checks reparse attributes on the opened handle.
/// Returns Ok(true) if removed, Ok(false) if skipped (e.g. reparse point or non-directory detected on handle),
/// or Err on I/O failure.
pub fn safe_delete_dir_via_handle(path: &Path) -> Result<bool> {
    let (parent_guard, parent_handle, child_name) =
        lock_deletion_parent(path, "directory deletion")?;
    let deleted = safe_delete_dir_via_parent_handle(parent_handle, child_name, path)?;
    drop(parent_guard);
    Ok(deleted)
}

fn normalize_path_key(p: &Path) -> String {
    let raw = p.to_string_lossy();
    let replaced = raw.replace('/', "\\");
    let stripped = replaced.strip_prefix("\\\\?\\").unwrap_or(&replaced);
    stripped.trim_end_matches('\\').to_ascii_lowercase()
}

#[inline]
fn is_same_or_descendant_norm(child: &str, ancestor: &str) -> bool {
    if child == ancestor {
        return true;
    }
    child.len() > ancestor.len()
        && child.starts_with(ancestor)
        && child.as_bytes()[ancestor.len()] == b'\\'
}

#[derive(PartialEq, Eq)]
struct ProtectedEnvKey {
    vars: [Option<String>; 9],
}

impl ProtectedEnvKey {
    fn current() -> Self {
        const ENV_NAMES: [&str; 9] = [
            "USERPROFILE",
            "SystemRoot",
            "WINDIR",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "LOCALAPPDATA",
            "APPDATA",
            "ProgramData",
        ];
        Self {
            vars: ENV_NAMES.map(|name| std::env::var(name).ok()),
        }
    }
}

struct ProtectedPathsCache {
    protected_dirs: Vec<String>,
    strictly_protected_prefixes: Vec<String>,
}

fn get_protected_paths_cache() -> Arc<ProtectedPathsCache> {
    static CACHE: Mutex<Option<(ProtectedEnvKey, Arc<ProtectedPathsCache>)>> = Mutex::new(None);
    let key = ProtectedEnvKey::current();
    {
        let guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((ref cached_key, ref arc)) = *guard {
            if *cached_key == key {
                return Arc::clone(arc);
            }
        }
    }

    let mut protected_dirs: Vec<String> = Vec::new();
    let mut strictly_protected_prefixes: Vec<String> = Vec::new();

    let push_unique = |list: &mut Vec<String>, s: String| {
        if !s.is_empty() && !list.iter().any(|existing| existing == &s) {
            list.push(s);
        }
    };

    for val in key.vars.iter().flatten() {
        let p = PathBuf::from(val);
        if let Ok(c) = dunce::canonicalize(&p) {
            push_unique(&mut protected_dirs, normalize_path_key(&c));
        }
        if p.is_absolute() {
            push_unique(&mut protected_dirs, normalize_path_key(&p));
        }
    }

    if let Some(ref sysroot) = key.vars[1] {
        let s = PathBuf::from(sysroot);
        for sub in &["System32", "SysWOW64", "WinSxS", "Boot"] {
            let p = s.join(sub);
            if let Ok(c) = dunce::canonicalize(&p) {
                let norm = normalize_path_key(&c);
                push_unique(&mut strictly_protected_prefixes, norm.clone());
                push_unique(&mut protected_dirs, norm);
            }
            if p.is_absolute() {
                let norm = normalize_path_key(&p);
                push_unique(&mut strictly_protected_prefixes, norm.clone());
                push_unique(&mut protected_dirs, norm);
            }
        }
    }

    // Protect application directory
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            if let Ok(c) = dunce::canonicalize(parent) {
                let norm = normalize_path_key(&c);
                push_unique(&mut strictly_protected_prefixes, norm.clone());
                push_unique(&mut protected_dirs, norm);
            }
        }
    }

    // Protect machine-wide backup directory under %ProgramData%\WindowsTweakTool
    let default_backup = crate::journal::Journal::default_dir();
    for bkp in [
        Some(default_backup.clone()),
        default_backup.parent().map(Path::to_path_buf),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(c) = dunce::canonicalize(&bkp) {
            let norm = normalize_path_key(&c);
            push_unique(&mut strictly_protected_prefixes, norm.clone());
            push_unique(&mut protected_dirs, norm);
        }
        let norm = normalize_path_key(&bkp);
        push_unique(&mut strictly_protected_prefixes, norm.clone());
        push_unique(&mut protected_dirs, norm);
    }

    // Protect legacy user-profile backup directory and personal user directories
    if let Some(ref up) = key.vars[0] {
        let up_path = PathBuf::from(up);
        let bkp = up_path.join("WindowsTweakTool_Backup");
        if let Ok(c) = dunce::canonicalize(&bkp) {
            let norm = normalize_path_key(&c);
            push_unique(&mut strictly_protected_prefixes, norm.clone());
            push_unique(&mut protected_dirs, norm);
        } else {
            let norm = normalize_path_key(&bkp);
            push_unique(&mut strictly_protected_prefixes, norm.clone());
            push_unique(&mut protected_dirs, norm);
        }

        for personal_sub in &[
            "Desktop",
            "Documents",
            "Downloads",
            "Pictures",
            "Music",
            "Videos",
            "OneDrive",
        ] {
            let p = up_path.join(personal_sub);
            if let Ok(c) = dunce::canonicalize(&p) {
                let norm = normalize_path_key(&c);
                push_unique(&mut strictly_protected_prefixes, norm.clone());
                push_unique(&mut protected_dirs, norm);
            } else {
                let norm = normalize_path_key(&p);
                push_unique(&mut strictly_protected_prefixes, norm.clone());
                push_unique(&mut protected_dirs, norm);
            }
        }
    }

    let built = Arc::new(ProtectedPathsCache {
        protected_dirs,
        strictly_protected_prefixes,
    });
    let mut guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    *guard = Some((key, Arc::clone(&built)));
    built
}

/// Validates that a path is fully qualified, absolute local drive path (no UNC or device namespace),
/// not a volume root, not a protected system/user directory or ancestor thereof,
/// does not contain the application or its backups,
/// and neither the target nor any of its ancestors are reparse points or junctions.
pub fn validate_safe_cleanup_path(target_path: &Path) -> Result<PathBuf> {
    let raw_str = target_path
        .to_str()
        .ok_or_else(|| TweakError::Safety("Path contains invalid UTF-8 characters".to_string()))?;

    if raw_str.trim().is_empty() {
        return Err(TweakError::Safety(
            "Cleanup path cannot be empty".to_string(),
        ));
    }

    if raw_str.contains('\0') {
        return Err(TweakError::Safety(
            "Cleanup path must not contain NUL bytes".to_string(),
        ));
    }

    // Reject UNC paths (\\server\...) and Win32 device namespace (\\.\, \\?\)
    let bytes = raw_str.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'\\' && bytes[1] == b'\\') || (bytes[0] == b'/' && bytes[1] == b'/'))
    {
        return Err(TweakError::Safety(format!(
            "UNC and Win32 device paths are prohibited in cleanup: {:?}",
            target_path
        )));
    }

    // Must be a fully-qualified local drive absolute path (e.g. C:\...)
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');

    if !is_drive {
        return Err(TweakError::Safety(format!(
            "Cleanup requires a fully qualified local drive directory path: {:?}",
            target_path
        )));
    }

    // Reject drive-relative syntax or relative traversal components before canonicalization
    if target_path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(TweakError::Safety(format!(
            "Path traversal '..' is prohibited in cleanup path: {:?}",
            target_path
        )));
    }

    // Reject volume root (e.g. "C:\", "D:\") before canonicalization
    let non_prefix_count = target_path
        .components()
        .filter(|c| !matches!(c, std::path::Component::Prefix(_)))
        .count();
    if target_path.parent().is_none() || non_prefix_count <= 1 {
        return Err(TweakError::Safety(format!(
            "Refusing to clean volume root: {:?}",
            target_path
        )));
    }

    // Pre-canonicalization reparse check on target and all its original ancestors
    // NOTE: check via symlink_metadata directly (without gating on .exists()) so dangling junctions/symlinks are caught!
    if is_reparse_point(target_path) {
        return Err(TweakError::Safety(format!(
            "Target path is a reparse point or junction: {:?}",
            target_path
        )));
    }

    let mut orig_anc = target_path.parent();
    while let Some(anc) = orig_anc {
        if is_reparse_point(anc) {
            return Err(TweakError::Safety(format!(
                "Original path component {:?} is a reparse point or junction: {:?}",
                anc, target_path
            )));
        }
        orig_anc = anc.parent();
    }

    let protected_cache = get_protected_paths_cache();

    let check_against_protected = |p: &Path| -> Result<()> {
        let p_norm = normalize_path_key(p);
        for prot in &protected_cache.protected_dirs {
            if p_norm == *prot {
                return Err(TweakError::Safety(format!(
                    "Refusing to clean protected directory: {:?}",
                    p
                )));
            }

            // Target must not be an ancestor of any protected directory
            if is_same_or_descendant_norm(prot, &p_norm) {
                return Err(TweakError::Safety(format!(
                    "Cleanup would contain protected directory or application/backups {:?}: {:?}",
                    prot, p
                )));
            }
        }
        for strict in &protected_cache.strictly_protected_prefixes {
            if is_same_or_descendant_norm(&p_norm, strict) {
                return Err(TweakError::Safety(format!(
                    "Refusing to clean protected system subtree {:?}: {:?}",
                    strict, p
                )));
            }
        }
        Ok(())
    };

    check_against_protected(target_path)?;

    if fs::symlink_metadata(target_path).is_err() {
        return Ok(target_path.to_path_buf());
    }

    // Canonicalize path
    let canonical = dunce::canonicalize(target_path).map_err(|e| {
        TweakError::Safety(format!(
            "Failed to canonicalize path {:?}: {}",
            target_path, e
        ))
    })?;

    // Post-canonicalization reparse check on target
    if is_reparse_point(&canonical) {
        return Err(TweakError::Safety(format!(
            "Target path is a reparse point or junction: {:?}",
            canonical
        )));
    }

    // Check all ancestors for reparse points/junctions up to drive root
    let mut ancestor = canonical.parent();
    while let Some(anc) = ancestor {
        if is_reparse_point(anc) {
            return Err(TweakError::Safety(format!(
                "Refusing path with reparse point / junction in ancestor {:?}: {:?}",
                anc, canonical
            )));
        }
        ancestor = anc.parent();
    }

    check_against_protected(&canonical)?;

    Ok(canonical)
}

/// Specifically validates that `target_path` points to the designated Windows print spool queue directory:
/// `<system_root>\System32\spool\PRINTERS`
/// Rejects any other path in System32, parent directories, relative paths, or reparse points.
pub fn validate_spool_cleanup_path(target_path: &Path) -> Result<PathBuf> {
    validate_spool_cleanup_path_with_root(target_path, &windows_directory()?)
}

pub fn validate_spool_cleanup_path_with_root(
    target_path: &Path,
    system_root: &Path,
) -> Result<PathBuf> {
    let raw_str = target_path
        .to_str()
        .ok_or_else(|| TweakError::Safety("Path contains invalid UTF-8 characters".to_string()))?;

    if raw_str.trim().is_empty() {
        return Err(TweakError::Safety(
            "Cleanup path cannot be empty".to_string(),
        ));
    }

    if raw_str.contains('\0') {
        return Err(TweakError::Safety(
            "Spool path must not contain NUL bytes".to_string(),
        ));
    }

    if target_path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(TweakError::Safety(format!(
            "Path traversal '..' is prohibited in spool path: {:?}",
            target_path
        )));
    }

    let expected_spool = system_root.join("System32\\spool\\PRINTERS");

    // Pre-canonicalization reparse checks on target and ancestors (catches dangling junctions too)
    if is_reparse_point(target_path) {
        return Err(TweakError::Safety(format!(
            "Target spool path is a reparse point or junction: {:?}",
            target_path
        )));
    }

    let mut orig_anc = target_path.parent();
    while let Some(anc) = orig_anc {
        if is_reparse_point(anc) {
            return Err(TweakError::Safety(format!(
                "Original path component {:?} is a reparse point or junction: {:?}",
                anc, target_path
            )));
        }
        orig_anc = anc.parent();
    }

    let norm_target = if fs::symlink_metadata(target_path).is_ok() {
        dunce::canonicalize(target_path).map_err(|e| {
            TweakError::Safety(format!(
                "Failed to canonicalize spool path {:?}: {}",
                target_path, e
            ))
        })?
    } else {
        target_path.to_path_buf()
    };

    let norm_expected = if fs::symlink_metadata(&expected_spool).is_ok() {
        dunce::canonicalize(&expected_spool).unwrap_or_else(|_| expected_spool.clone())
    } else {
        expected_spool.clone()
    };

    if normalize_path_key(&norm_target) != normalize_path_key(&norm_expected) {
        return Err(TweakError::Safety(format!(
            "Refusing spool cleanup: {:?} does not match authorized spool queue directory {:?}",
            target_path, norm_expected
        )));
    }

    if is_reparse_point(&norm_target) {
        return Err(TweakError::Safety(format!(
            "Target spool path is a reparse point or junction: {:?}",
            norm_target
        )));
    }

    Ok(norm_target)
}

pub fn clear_spool_queue_with_stats(target_path: &Path) -> Result<CleanupStats> {
    clear_spool_queue_with_stats_with_root(target_path, &windows_directory()?)
}

pub fn clear_spool_queue_with_stats_with_root(
    target_path: &Path,
    system_root: &Path,
) -> Result<CleanupStats> {
    let canonical = validate_spool_cleanup_path_with_root(target_path, system_root)?;
    clear_directory_contents_internal(&canonical)
}

pub fn clear_safe_directory_with_stats(target_path: &Path) -> Result<CleanupStats> {
    let canonical = validate_safe_cleanup_path(target_path)?;
    clear_directory_contents_internal(&canonical)
}

/// Verifies using Windows kernel handles that neither the given path nor any of its ancestors
/// up to `canonical_root` are reparse points or junctions, and that all ancestors are valid directories.
pub fn verify_ancestor_chain_handles(path: &Path, canonical_root: &Path) -> Result<()> {
    if !path.starts_with(canonical_root) {
        return Err(TweakError::Safety(format!(
            "Path {:?} has escaped sandbox root {:?}",
            path, canonical_root
        )));
    }

    let mut curr = if path == canonical_root {
        Some(path)
    } else {
        path.parent()
    };

    while let Some(anc) = curr {
        let (_handle, info) = open_handle_with_info(
            anc,
            0x0080, // FILE_READ_ATTRIBUTES
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_FLAG_BACKUP_SEMANTICS,
            "ancestor directory",
        )?;

        if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
            return Err(TweakError::Safety(format!(
                "Ancestor directory {:?} is a reparse point or junction",
                anc
            )));
        }

        if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) == 0 {
            return Err(TweakError::Safety(format!(
                "Ancestor path {:?} is not a directory",
                anc
            )));
        }

        if anc == canonical_root {
            break;
        }
        curr = anc.parent();
    }

    Ok(())
}

/// Opens an existing directory verifying on the kernel handle that it is not a reparse point.
pub fn open_verified_dir_handle(path: &Path) -> Result<SafeHandle> {
    let (handle, info) = open_handle_with_info(
        path,
        0x0001 | 0x0080, // FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES
        FILE_SHARE_READ,
        FILE_FLAG_BACKUP_SEMANTICS,
        "directory",
    )?;

    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Err(TweakError::Safety(format!(
            "Directory {:?} is a reparse point or junction",
            path
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) == 0 {
        return Err(TweakError::Safety(format!(
            "Path {:?} is not a directory",
            path
        )));
    }

    Ok(handle)
}

fn lock_directory_chain(path: &Path, root: &Path) -> Result<Vec<SafeHandle>> {
    let mut paths: Vec<_> = path
        .ancestors()
        .take_while(|p| p.starts_with(root) && *p != root)
        .collect();
    paths.reverse();
    paths.into_iter().map(open_verified_dir_handle).collect()
}

pub(crate) fn lock_local_directory(path: &Path) -> Result<Vec<SafeHandle>> {
    let volume = path
        .ancestors()
        .last()
        .filter(|root| root.has_root() && *root != path)
        .ok_or_else(|| {
            TweakError::Safety(format!("Expected a directory on a local volume: {path:?}"))
        })?;
    lock_directory_chain(path, volume)
}

pub fn clear_explorer_caches(local: &Path) -> Result<()> {
    let icon_file = local.join("IconCache.db");
    validate_safe_cleanup_path(&icon_file)?;
    let local_guard = lock_local_directory(local)?;
    let local_handle = local_guard
        .last()
        .ok_or_else(|| TweakError::Safety(format!("Failed to lock directory: {local:?}")))?
        .0;

    safe_delete_optional_file_relative(local_handle, OsStr::new("IconCache.db"), &icon_file)?;

    let explorer = local.join(r"Microsoft\Windows\Explorer");
    validate_safe_cleanup_path(&explorer)?;

    let mut current_handle = local_handle;
    let mut current_path = local.to_path_buf();
    let mut sub_guards = Vec::with_capacity(3);
    for component in ["Microsoft", "Windows", "Explorer"] {
        current_path.push(component);
        match open_verified_dir_handle_relative_status(
            current_handle,
            OsStr::new(component),
            &current_path,
        )? {
            Ok(guard) => {
                current_handle = guard.0;
                sub_guards.push(guard);
            }
            Err(status)
                if status.0 == STATUS_OBJECT_NAME_NOT_FOUND_RAW
                    || status.0 == STATUS_OBJECT_PATH_NOT_FOUND_RAW =>
            {
                return Ok(());
            }
            Err(status) => {
                return Err(TweakError::Safety(format!(
                    "Failed to open directory handle for {:?}: NTSTATUS(0x{:08X})",
                    current_path, status.0 as u32
                )));
            }
        }
    }

    for entry in enumerate_dir_entries_by_handle(current_handle)? {
        if (entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0
            || (entry.attributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0
        {
            continue;
        }
        let name = entry.name.to_string_lossy().to_ascii_lowercase();
        if (name.starts_with("iconcache_") || name.starts_with("thumbcache_"))
            && name.ends_with(".db")
        {
            let entry_path = explorer.join(&entry.name);
            if safe_delete_file_via_handle_with_size(current_handle, &entry.name, &entry_path)?
                .is_none()
            {
                return Err(TweakError::Safety(format!(
                    "Skipped non-cache file: {entry_path:?}"
                )));
            }
        }
    }
    Ok(())
}

pub fn clear_explorer_caches_best_effort(local: &Path) -> Result<BestEffortCleanupStats> {
    let mut stats = BestEffortCleanupStats::default();
    let icon_file = local.join("IconCache.db");
    validate_safe_cleanup_path(&icon_file)?;
    let local_guard = lock_local_directory(local)?;
    let local_handle = local_guard
        .last()
        .ok_or_else(|| TweakError::Safety(format!("Failed to lock directory: {local:?}")))?
        .0;

    match safe_delete_file_via_handle_classified(
        local_handle,
        OsStr::new("IconCache.db"),
        &icon_file,
        true,
    )? {
        FileDeleteOutcome::Removed(size) => {
            stats.bytes_freed = stats.bytes_freed.saturating_add(size);
            stats.files_removed += 1;
        }
        FileDeleteOutcome::NotFound => {}
        FileDeleteOutcome::SkippedLocked(reason) => {
            stats.files_skipped_locked += 1;
            stats.warnings.push(reason);
        }
        FileDeleteOutcome::NonRegularTarget(reason) => {
            return Err(TweakError::Safety(format!(
                "Skipped non-cache file: {icon_file:?} ({reason})"
            )));
        }
    }

    let explorer = local.join(r"Microsoft\Windows\Explorer");
    validate_safe_cleanup_path(&explorer)?;

    let mut current_handle = local_handle;
    let mut current_path = local.to_path_buf();
    let mut sub_guards = Vec::with_capacity(3);
    for component in ["Microsoft", "Windows", "Explorer"] {
        current_path.push(component);
        match open_verified_dir_handle_relative_status(
            current_handle,
            OsStr::new(component),
            &current_path,
        )? {
            Ok(guard) => {
                current_handle = guard.0;
                sub_guards.push(guard);
            }
            Err(status)
                if status.0 == STATUS_OBJECT_NAME_NOT_FOUND_RAW
                    || status.0 == STATUS_OBJECT_PATH_NOT_FOUND_RAW =>
            {
                return Ok(stats);
            }
            Err(status) => {
                return Err(TweakError::Safety(format!(
                    "Failed to open directory handle for {:?}: NTSTATUS(0x{:08X})",
                    current_path, status.0 as u32
                )));
            }
        }
    }

    for entry in enumerate_dir_entries_by_handle(current_handle)? {
        let name = entry.name.to_string_lossy().to_ascii_lowercase();
        if !((name.starts_with("iconcache_") || name.starts_with("thumbcache_"))
            && name.ends_with(".db"))
        {
            continue;
        }

        let entry_path = explorer.join(&entry.name);
        if (entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
            return Err(TweakError::Safety(format!(
                "Explorer cache target is a reparse point or junction: {entry_path:?}"
            )));
        }
        if (entry.attributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
            return Err(TweakError::Safety(format!(
                "Skipped non-cache file: {entry_path:?}"
            )));
        }

        match safe_delete_file_via_handle_classified(
            current_handle,
            &entry.name,
            &entry_path,
            true,
        )? {
            FileDeleteOutcome::Removed(size) => {
                stats.bytes_freed = stats.bytes_freed.saturating_add(size);
                stats.files_removed += 1;
            }
            FileDeleteOutcome::NotFound => {}
            FileDeleteOutcome::SkippedLocked(reason) => {
                stats.files_skipped_locked += 1;
                stats.warnings.push(reason);
            }
            FileDeleteOutcome::NonRegularTarget(reason) => {
                return Err(TweakError::Safety(format!(
                    "Skipped non-cache file: {entry_path:?} ({reason})"
                )));
            }
        }
    }

    Ok(stats)
}

fn record_dir_delete_outcome(
    outcome: DirDeleteOutcome,
    subdir_path: &Path,
    subdir_had_locked_descendant: bool,
    stats: &mut BestEffortCleanupStats,
) -> Result<()> {
    match outcome {
        DirDeleteOutcome::Removed => {
            stats.dirs_removed += 1;
            Ok(())
        }
        DirDeleteOutcome::NotFound => Ok(()),
        DirDeleteOutcome::SkippedLocked(reason) => {
            stats.dirs_skipped_locked += 1;
            stats.warnings.push(reason);
            Ok(())
        }
        DirDeleteOutcome::NotEmpty(reason) if subdir_had_locked_descendant => {
            stats.dirs_skipped_non_empty += 1;
            stats.warnings.push(reason);
            Ok(())
        }
        DirDeleteOutcome::NotEmpty(_) => {
            stats.dirs_skipped_non_empty += 1;
            stats.warnings.push(format!(
                "Skipped non-empty directory {:?} modified concurrently by another process",
                subdir_path
            ));
            Ok(())
        }
        DirDeleteOutcome::NonRegularTarget(reason) => Err(TweakError::Safety(reason)),
    }
}

fn clear_dir_handle_best_effort_recursive(
    dir_handle: HANDLE,
    dir_path: &Path,
    depth: usize,
    stats: &mut BestEffortCleanupStats,
) -> Result<()> {
    if depth >= MAX_CLEANUP_DEPTH {
        return Err(TweakError::Safety(format!(
            "Maximum cleanup recursion depth ({}) exceeded at {:?}",
            MAX_CLEANUP_DEPTH, dir_path
        )));
    }

    let entries = enumerate_dir_entries_by_handle(dir_handle)?;
    let mut subdirs = Vec::new();

    for entry in entries {
        let entry_path = dir_path.join(&entry.name);

        if (entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
            return Err(TweakError::Safety(format!(
                "Refusing to clean reparse point or symlink entry: {:?}",
                entry_path
            )));
        }

        if (entry.attributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
            subdirs.push(entry.name);
        } else {
            match safe_delete_file_via_handle_classified(
                dir_handle,
                &entry.name,
                &entry_path,
                true,
            )? {
                FileDeleteOutcome::Removed(size) => {
                    stats.bytes_freed = stats.bytes_freed.saturating_add(size);
                    stats.files_removed += 1;
                }
                FileDeleteOutcome::NotFound => {}
                FileDeleteOutcome::SkippedLocked(reason) => {
                    stats.files_skipped_locked += 1;
                    stats.warnings.push(reason);
                }
                FileDeleteOutcome::NonRegularTarget(reason) => {
                    return Err(TweakError::Safety(reason));
                }
            }
        }
    }

    for subdir_name in subdirs {
        let subdir_path = dir_path.join(&subdir_name);

        let child_guard =
            match open_verified_dir_handle_relative_status(dir_handle, &subdir_name, &subdir_path)?
            {
                Ok(h) => h,
                Err(status)
                    if status.0 == STATUS_OBJECT_NAME_NOT_FOUND_RAW
                        || status.0 == STATUS_OBJECT_PATH_NOT_FOUND_RAW =>
                {
                    continue;
                }
                Err(status)
                    if classify_deletion_ntstatus(status) == DeletionFailureKind::TransientLock =>
                {
                    stats.dirs_skipped_locked += 1;
                    stats.warnings.push(format!(
                        "Skipped locked directory {:?}: NTSTATUS(0x{:08X})",
                        subdir_path, status.0 as u32
                    ));
                    continue;
                }
                Err(status) => {
                    return Err(TweakError::Safety(format!(
                        "Failed to open directory handle for {:?}: NTSTATUS(0x{:08X})",
                        subdir_path, status.0 as u32
                    )));
                }
            };

        let locked_before = stats.files_skipped_locked + stats.dirs_skipped_locked;
        clear_dir_handle_best_effort_recursive(child_guard.0, &subdir_path, depth + 1, stats)?;

        // Release the FILE_SHARE_READ-only handle before opening with DELETE access relative to dir_handle.
        drop(child_guard);

        let subdir_had_locked_descendant =
            (stats.files_skipped_locked + stats.dirs_skipped_locked) > locked_before;

        let outcome = safe_delete_dir_via_parent_handle_classified(
            dir_handle,
            &subdir_name,
            &subdir_path,
            true,
        )?;
        record_dir_delete_outcome(outcome, &subdir_path, subdir_had_locked_descendant, stats)?;
    }

    Ok(())
}

pub fn clear_safe_directory_best_effort(target_path: &Path) -> Result<BestEffortCleanupStats> {
    let canonical = validate_safe_cleanup_path(target_path)?;
    match fs::symlink_metadata(&canonical) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(BestEffortCleanupStats::default());
        }
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }

    let root_guard = lock_local_directory(&canonical)?;
    let root_handle = root_guard
        .last()
        .ok_or_else(|| {
            TweakError::Safety(format!("Failed to lock root directory: {:?}", canonical))
        })?
        .0;

    let mut stats = BestEffortCleanupStats::default();
    clear_dir_handle_best_effort_recursive(root_handle, &canonical, 0, &mut stats)?;
    Ok(stats)
}

fn clear_dir_handle_recursive(
    dir_handle: HANDLE,
    dir_path: &Path,
    depth: usize,
    stats: &mut CleanupStats,
) {
    if depth >= MAX_CLEANUP_DEPTH {
        stats.dirs_failed += 1;
        stats.errors.push(format!(
            "Maximum cleanup recursion depth ({}) exceeded at {:?}",
            MAX_CLEANUP_DEPTH, dir_path
        ));
        return;
    }

    let entries = match enumerate_dir_entries_by_handle(dir_handle) {
        Ok(e) => e,
        Err(e) => {
            stats.dirs_failed += 1;
            stats
                .errors
                .push(format!("Failed to read directory {:?}: {}", dir_path, e));
            return;
        }
    };

    let mut subdirs = Vec::new();

    for entry in entries {
        let entry_path = dir_path.join(&entry.name);

        if (entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
            stats.files_failed += 1;
            stats.errors.push(format!(
                "Skipping reparse point or symlink entry: {:?}",
                entry_path
            ));
            continue;
        }

        if (entry.attributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
            subdirs.push(entry.name);
        } else {
            match safe_delete_file_via_handle_with_size(dir_handle, &entry.name, &entry_path) {
                Ok(Some(size)) => {
                    stats.bytes_freed += size;
                    stats.files_removed += 1;
                }
                Ok(None) => {
                    stats.files_failed += 1;
                    stats.errors.push(format!(
                        "File {:?} was skipped by handle deletion",
                        entry_path
                    ));
                }
                Err(e) => {
                    stats.files_failed += 1;
                    stats
                        .errors
                        .push(format!("Failed to remove file {:?}: {}", entry_path, e));
                }
            }
        }
    }

    for subdir_name in subdirs {
        let subdir_path = dir_path.join(&subdir_name);

        let child_guard =
            match open_verified_dir_handle_relative(dir_handle, &subdir_name, &subdir_path) {
                Ok(h) => h,
                Err(e) => {
                    stats.dirs_failed += 1;
                    stats.errors.push(format!(
                        "Directory handle verification failed for {:?}: {}",
                        subdir_path, e
                    ));
                    continue;
                }
            };

        clear_dir_handle_recursive(child_guard.0, &subdir_path, depth + 1, stats);

        // Release the FILE_SHARE_READ-only handle before opening with DELETE access relative to dir_handle.
        drop(child_guard);

        match safe_delete_dir_via_parent_handle(dir_handle, &subdir_name, &subdir_path) {
            Ok(true) => {
                stats.dirs_removed += 1;
            }
            Ok(false) => {
                stats.dirs_failed += 1;
                stats.errors.push(format!(
                    "Directory {:?} was skipped by handle deletion",
                    subdir_path
                ));
            }
            Err(e) => {
                stats.dirs_failed += 1;
                stats.errors.push(format!(
                    "Failed to remove directory {:?}: {}",
                    subdir_path, e
                ));
            }
        }
    }
}

fn clear_directory_contents_internal(canonical_root: &Path) -> Result<CleanupStats> {
    match fs::symlink_metadata(canonical_root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(CleanupStats::default()),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let root_guard = lock_local_directory(canonical_root)?;
    let root_handle = root_guard
        .last()
        .ok_or_else(|| {
            TweakError::Safety(format!(
                "Failed to lock root directory: {:?}",
                canonical_root
            ))
        })?
        .0;

    let mut stats = CleanupStats::default();
    clear_dir_handle_recursive(root_handle, canonical_root, 0, &mut stats);

    Ok(stats)
}

pub fn clear_safe_directory(target_path: &Path) -> Result<u64> {
    let stats = clear_safe_directory_with_stats(target_path)?;
    if stats.files_failed > 0 || stats.dirs_failed > 0 {
        return Err(TweakError::Safety(format!(
            "Cleanup incomplete: {}",
            stats.errors.join("; ")
        )));
    }
    Ok(stats.bytes_freed)
}

#[cfg(windows)]
pub fn empty_recycle_bin() -> Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{E_UNEXPECTED, HWND};
    use windows::Win32::UI::Shell::{
        SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
    };
    let res = unsafe {
        let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
        SHEmptyRecycleBinW(HWND(std::ptr::null_mut()), PCWSTR::null(), flags)
    };
    match res {
        Ok(()) => Ok(()),
        // SHEmptyRecycleBinW returns E_UNEXPECTED (0x8000FFFF) when the Recycle Bin is already empty
        Err(e) if e.code() == E_UNEXPECTED => Ok(()),
        Err(e) => Err(TweakError::System(format!(
            "Failed to empty Recycle Bin: {}",
            e
        ))),
    }
}

#[cfg(not(windows))]
pub fn empty_recycle_bin() -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod explorer_tests {
    use super::*;

    #[test]
    fn removes_only_named_explorer_cache_databases() {
        let fixture = tempfile::tempdir().unwrap();
        let explorer = fixture.path().join(r"Microsoft\Windows\Explorer");
        fs::create_dir_all(&explorer).unwrap();
        for file in [
            "ICONCACHE_16.DB",
            "thumbcache_32.db",
            "iconcache_notes.txt",
            "settings.db",
        ] {
            fs::write(explorer.join(file), b"fixture").unwrap();
        }
        clear_explorer_caches(fixture.path()).unwrap();
        assert!(!explorer.join("ICONCACHE_16.DB").exists());
        assert!(!explorer.join("thumbcache_32.db").exists());
        assert!(explorer.join("iconcache_notes.txt").exists());
        assert!(explorer.join("settings.db").exists());
    }

    #[test]
    fn classifies_transient_lock_ntstatus_vs_hard_safety() {
        assert_eq!(
            classify_deletion_ntstatus(NTSTATUS(STATUS_SHARING_VIOLATION_RAW)),
            DeletionFailureKind::TransientLock
        );
        assert_eq!(
            classify_deletion_ntstatus(NTSTATUS(STATUS_LOCK_NOT_GRANTED_RAW)),
            DeletionFailureKind::TransientLock
        );
        assert_eq!(
            classify_deletion_ntstatus(NTSTATUS(STATUS_DELETE_PENDING_RAW)),
            DeletionFailureKind::TransientLock
        );
        assert_eq!(
            classify_deletion_ntstatus(NTSTATUS(STATUS_CANNOT_DELETE_RAW)),
            DeletionFailureKind::TransientLock
        );

        assert_eq!(
            classify_deletion_ntstatus(NTSTATUS(STATUS_ACCESS_DENIED_RAW)),
            DeletionFailureKind::HardSafety
        );
        assert_eq!(
            classify_deletion_ntstatus(NTSTATUS(STATUS_OBJECT_NAME_NOT_FOUND_RAW)),
            DeletionFailureKind::HardSafety
        );
        assert_eq!(
            classify_deletion_ntstatus(NTSTATUS(0xC000_0001_u32 as i32)),
            DeletionFailureKind::HardSafety
        );
    }

    #[test]
    fn classifies_disposition_errors_strictly() {
        use windows::Win32::Foundation::ERROR_ACCESS_DENIED;

        let sharing = windows::core::Error::from(ERROR_SHARING_VIOLATION.to_hresult());
        let lock = windows::core::Error::from(ERROR_LOCK_VIOLATION.to_hresult());
        let delete_pending = windows::core::Error::from(ERROR_DELETE_PENDING.to_hresult());
        let access_denied = windows::core::Error::from(ERROR_ACCESS_DENIED.to_hresult());
        let dir_not_empty = windows::core::Error::from(ERROR_DIR_NOT_EMPTY.to_hresult());

        assert_eq!(
            classify_disposition_error(&sharing),
            DeletionFailureKind::TransientLock
        );
        assert_eq!(
            classify_disposition_error(&lock),
            DeletionFailureKind::TransientLock
        );
        assert_eq!(
            classify_disposition_error(&delete_pending),
            DeletionFailureKind::TransientLock
        );
        assert_eq!(
            classify_disposition_error(&access_denied),
            DeletionFailureKind::HardSafety
        );
        assert_eq!(
            classify_disposition_error(&dir_not_empty),
            DeletionFailureKind::HardSafety
        );
    }

    #[test]
    fn best_effort_clears_unlocked_files_and_tolerates_locked_nested_parent() {
        use std::os::windows::fs::OpenOptionsExt;

        let fixture = tempfile::tempdir().unwrap();
        let nested = fixture.path().join("nested").join("deep");
        fs::create_dir_all(&nested).unwrap();

        let unlocked_root = fixture.path().join("unlocked.tmp");
        let unlocked_nested = nested.join("deletable.tmp");
        let locked_nested = nested.join("locked.tmp");
        fs::write(&unlocked_root, b"12345").unwrap();
        fs::write(&unlocked_nested, b"abcdef").unwrap();
        fs::write(&locked_nested, b"held_open").unwrap();

        let _lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&locked_nested)
            .unwrap();

        let stats = clear_safe_directory_best_effort(fixture.path()).unwrap();
        assert_eq!(stats.files_removed, 2);
        assert_eq!(stats.bytes_freed, 11);
        assert_eq!(stats.files_skipped_locked, 1);
        assert_eq!(stats.dirs_skipped_locked, 0);
        assert_eq!(stats.dirs_skipped_non_empty, 2);
        assert!(stats.has_skipped());
        assert!(stats.partial_skip_warning("cleanup").is_some());
        assert!(!unlocked_root.exists());
        assert!(!unlocked_nested.exists());
        assert!(locked_nested.exists());
    }

    #[test]
    fn best_effort_handles_file_share_delete_pending_deletion_without_safety_error() {
        use std::os::windows::fs::OpenOptionsExt;

        let fixture = tempfile::tempdir().unwrap();
        let nested = fixture.path().join("nested").join("deep");
        fs::create_dir_all(&nested).unwrap();

        let unlocked = nested.join("deletable.tmp");
        let shared_delete = nested.join("pending_delete.tmp");
        fs::write(&unlocked, b"abcdef").unwrap();
        fs::write(&shared_delete, b"held_with_share_delete").unwrap();

        // FILE_SHARE_READ (1) | FILE_SHARE_WRITE (2) | FILE_SHARE_DELETE (4) = 7
        let _lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(7)
            .open(&shared_delete)
            .unwrap();

        let stats = clear_safe_directory_best_effort(fixture.path()).unwrap();
        assert_eq!(stats.files_removed, 1);
        assert_eq!(stats.bytes_freed, 6);
        assert_eq!(stats.files_skipped_locked, 1);
        assert_eq!(stats.dirs_skipped_locked, 0);
        assert_eq!(stats.dirs_skipped_non_empty, 2);
        assert!(stats.has_skipped());
        assert!(stats.partial_skip_warning("cleanup").is_some());
        assert!(!unlocked.exists());
        assert!(nested.exists());
    }

    #[test]
    fn best_effort_stats_separates_locked_and_non_empty_dirs() {
        let mut a = BestEffortCleanupStats {
            files_skipped_locked: 1,
            dirs_skipped_locked: 2,
            dirs_skipped_non_empty: 0,
            ..Default::default()
        };
        assert!(a.has_skipped());
        let warn_a = a.partial_skip_warning("cleanup").unwrap();
        assert!(warn_a.contains("1 locked file(s)"));
        assert!(warn_a.contains("2 locked folder(s)"));
        assert!(!warn_a.contains("non-empty folder(s)"));

        let b = BestEffortCleanupStats {
            dirs_skipped_locked: 1,
            dirs_skipped_non_empty: 3,
            ..Default::default()
        };
        assert!(b.has_skipped());
        a.merge(b);
        assert_eq!(a.files_skipped_locked, 1);
        assert_eq!(a.dirs_skipped_locked, 3);
        assert_eq!(a.dirs_skipped_non_empty, 3);
        let warn_merged = a.partial_skip_warning("extcleanup").unwrap();
        assert!(warn_merged.contains("1 locked file(s)"));
        assert!(warn_merged.contains("3 locked folder(s)"));
        assert!(warn_merged.contains("3 non-empty folder(s)"));
    }

    #[test]
    fn best_effort_explorer_caches_skips_locked_db_and_removes_unlocked() {
        use std::os::windows::fs::OpenOptionsExt;

        let fixture = tempfile::tempdir().unwrap();
        let explorer = fixture.path().join(r"Microsoft\Windows\Explorer");
        fs::create_dir_all(&explorer).unwrap();

        let unlocked = explorer.join("iconcache_32.db");
        let locked = explorer.join("thumbcache_96.db");
        let unrelated = explorer.join("keep.txt");
        fs::write(&unlocked, b"unlocked_cache").unwrap();
        fs::write(&locked, b"locked_cache").unwrap();
        fs::write(&unrelated, b"keep").unwrap();

        let _lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&locked)
            .unwrap();

        let stats = clear_explorer_caches_best_effort(fixture.path()).unwrap();
        assert_eq!(stats.files_removed, 1);
        assert_eq!(stats.bytes_freed, 14);
        assert_eq!(stats.files_skipped_locked, 1);
        assert!(!unlocked.exists());
        assert!(locked.exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn best_effort_still_rejects_protected_paths_and_junctions() {
        let sys_err = clear_safe_directory_best_effort(Path::new(r"C:\Windows\System32"));
        assert!(matches!(sys_err, Err(TweakError::Safety(_))));

        let fixture = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let junction = fixture.path().join("link_out");
        let status = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                junction.to_str().unwrap(),
                outside.path().to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");

        let dir_err = clear_safe_directory_best_effort(fixture.path());
        assert!(matches!(dir_err, Err(TweakError::Safety(_))));

        let explorer_root = tempfile::tempdir().unwrap();
        let windows_dir = explorer_root.path().join(r"Microsoft\Windows");
        fs::create_dir_all(&windows_dir).unwrap();
        let explorer_junction = windows_dir.join("Explorer");
        let status2 = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                explorer_junction.to_str().unwrap(),
                outside.path().to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(status2.success(), "mklink /J for Explorer failed");

        let exp_err = clear_explorer_caches_best_effort(explorer_root.path());
        assert!(matches!(exp_err, Err(TweakError::Safety(_))));
    }

    #[test]
    fn classified_delete_helpers_handle_not_found_only_when_allowed() {
        let fixture = tempfile::tempdir().unwrap();
        let guard = lock_local_directory(fixture.path()).unwrap();
        let parent_handle = guard.last().unwrap().0;

        let missing_file = fixture.path().join("vanished_file.tmp");
        let file_allowed = safe_delete_file_via_handle_classified(
            parent_handle,
            OsStr::new("vanished_file.tmp"),
            &missing_file,
            true,
        )
        .unwrap();
        assert!(matches!(file_allowed, FileDeleteOutcome::NotFound));

        let file_strict = safe_delete_file_via_handle_classified(
            parent_handle,
            OsStr::new("vanished_file.tmp"),
            &missing_file,
            false,
        );
        assert!(matches!(file_strict, Err(TweakError::Safety(_))));

        let missing_dir = fixture.path().join("vanished_dir");
        let dir_allowed = safe_delete_dir_via_parent_handle_classified(
            parent_handle,
            OsStr::new("vanished_dir"),
            &missing_dir,
            true,
        )
        .unwrap();
        assert!(matches!(dir_allowed, DirDeleteOutcome::NotFound));

        let dir_strict = safe_delete_dir_via_parent_handle_classified(
            parent_handle,
            OsStr::new("vanished_dir"),
            &missing_dir,
            false,
        );
        assert!(matches!(dir_strict, Err(TweakError::Safety(_))));
    }

    #[test]
    fn classified_dir_delete_returns_not_empty_without_locked_descendants() {
        let fixture = tempfile::tempdir().unwrap();
        let subdir = fixture.path().join("refilled_sub");
        fs::create_dir_all(&subdir).unwrap();
        let new_file = subdir.join("concurrent_write.tmp");
        fs::write(&new_file, b"written_concurrently").unwrap();

        let guard = lock_local_directory(fixture.path()).unwrap();
        let parent_handle = guard.last().unwrap().0;

        let outcome = safe_delete_dir_via_parent_handle_classified(
            parent_handle,
            OsStr::new("refilled_sub"),
            &subdir,
            true,
        )
        .unwrap();
        assert!(
            matches!(outcome, DirDeleteOutcome::NotEmpty(_)),
            "Expected DirDeleteOutcome::NotEmpty for non-empty unlocked directory"
        );
        assert!(subdir.exists());
        assert!(new_file.exists());
    }

    #[test]
    fn record_dir_delete_outcome_handles_not_found_and_concurrent_not_empty_without_aborting() {
        let subdir = Path::new(r"C:\Temp\race_sub");

        // Vanished subdirectory is a clean no-op
        let mut stats = BestEffortCleanupStats::default();
        record_dir_delete_outcome(DirDeleteOutcome::NotFound, subdir, false, &mut stats).unwrap();
        assert_eq!(stats.dirs_removed, 0);
        assert_eq!(stats.dirs_skipped_locked, 0);
        assert_eq!(stats.dirs_skipped_non_empty, 0);
        assert!(stats.warnings.is_empty());

        // NotEmpty without locked descendants skips with concurrent-modification warning
        record_dir_delete_outcome(
            DirDeleteOutcome::NotEmpty("non-empty".to_string()),
            subdir,
            false,
            &mut stats,
        )
        .unwrap();
        assert_eq!(stats.dirs_skipped_non_empty, 1);
        assert_eq!(stats.warnings.len(), 1);
        assert!(
            stats.warnings[0].contains("modified concurrently"),
            "Expected concurrent modification warning, got: {}",
            stats.warnings[0]
        );

        // NotEmpty with locked descendants skips with locked-entries warning
        record_dir_delete_outcome(
            DirDeleteOutcome::NotEmpty(format!(
                "Skipped non-empty directory {:?} containing locked entries",
                subdir
            )),
            subdir,
            true,
            &mut stats,
        )
        .unwrap();
        assert_eq!(stats.dirs_skipped_non_empty, 2);
        assert_eq!(stats.warnings.len(), 2);
        assert!(
            stats.warnings[1].contains("containing locked entries"),
            "Expected locked entries warning, got: {}",
            stats.warnings[1]
        );

        // NonRegularTarget (reparse point/junction) remains a hard Safety error
        let err = record_dir_delete_outcome(
            DirDeleteOutcome::NonRegularTarget("reparse point".to_string()),
            subdir,
            false,
            &mut stats,
        );
        assert!(matches!(err, Err(TweakError::Safety(_))));
    }

    #[test]
    fn best_effort_tolerates_concurrent_removals_and_refills() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().to_path_buf();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let root_bg = root.clone();

        let worker = std::thread::spawn(move || {
            let mut tick: u32 = 0;
            while !stop_bg.load(Ordering::Relaxed) {
                let sub = root_bg.join(format!("sub_{}", tick % 8));
                let _ = fs::create_dir_all(&sub);
                let file = sub.join(format!("item_{}.tmp", tick % 4));
                let _ = fs::write(&file, b"transient");
                let root_file = root_bg.join(format!("root_{}.tmp", tick % 8));
                let _ = fs::write(&root_file, b"transient_root");
                if tick.is_multiple_of(2) {
                    let _ = fs::remove_file(&file);
                    let _ = fs::remove_file(&root_file);
                    let _ = fs::remove_dir(&sub);
                }
                tick = tick.wrapping_add(1);
            }
        });

        for _ in 0..25 {
            let stats = clear_safe_directory_best_effort(&root)
                .expect("best-effort directory cleanup must tolerate concurrent mutations");
            if stats.dirs_skipped_non_empty > 0
                && stats.files_skipped_locked == 0
                && stats.dirs_skipped_locked == 0
            {
                assert!(
                    stats
                        .warnings
                        .iter()
                        .any(|w| w.contains("modified concurrently")),
                    "Expected concurrent modification warning, got: {:?}",
                    stats.warnings
                );
            }
        }

        stop.store(true, Ordering::Relaxed);
        worker.join().unwrap();

        // Also exercise concurrent Explorer cache removals
        let exp_fixture = tempfile::tempdir().unwrap();
        let explorer = exp_fixture.path().join(r"Microsoft\Windows\Explorer");
        fs::create_dir_all(&explorer).unwrap();

        let stop_exp = Arc::new(AtomicBool::new(false));
        let stop_exp_bg = Arc::clone(&stop_exp);
        let explorer_bg = explorer.clone();

        let exp_worker = std::thread::spawn(move || {
            let mut tick: u32 = 0;
            while !stop_exp_bg.load(Ordering::Relaxed) {
                let cache = explorer_bg.join(format!("thumbcache_{}.db", tick % 8));
                let _ = fs::write(&cache, b"cache_bytes");
                let _ = fs::remove_file(&cache);
                tick = tick.wrapping_add(1);
            }
        });

        for _ in 0..25 {
            clear_explorer_caches_best_effort(exp_fixture.path())
                .expect("best-effort Explorer cache cleanup must tolerate concurrent removals");
        }

        stop_exp.store(true, Ordering::Relaxed);
        exp_worker.join().unwrap();
    }

    #[test]
    fn classified_file_disposition_tolerates_concurrent_unlink_and_delete_pending_but_rejects_access_denied(
    ) {
        let fixture = tempfile::tempdir().unwrap();
        let guard = lock_local_directory(fixture.path()).unwrap();
        let parent_handle = guard.last().unwrap().0;

        // 1. Deterministic FileDispositionInformation race: another thread/process removes the
        // file (e.g. POSIX unlink via fs::remove_file) after open_child_handle_relative succeeds
        // and before NtSetInformationFile(FileDispositionInformation) runs.
        // Win32 SetFileInformationByHandle maps STATUS_FILE_DELETED (0xC0000123) to
        // ERROR_ACCESS_DENIED (0x80070005); calling NtSetInformationFile directly preserves the
        // exact NTSTATUS so allow_not_found = true treats it as NotFound instead of Safety error.
        let unlinked_path = fixture.path().join("concurrently_unlinked.db");
        fs::write(&unlinked_path, b"cache_bytes").unwrap();
        let opened_handle = open_child_handle_relative(
            parent_handle,
            OsStr::new("concurrently_unlinked.db"),
            0x0001_0000 | 0x0080 | 0x0010_0000, // DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        )
        .unwrap()
        .unwrap();

        fs::remove_file(&unlinked_path).unwrap();

        let race_outcome = delete_opened_file_handle_classified(
            opened_handle,
            parent_handle,
            OsStr::new("concurrently_unlinked.db"),
            &unlinked_path,
            11,
            true,
        )
        .expect("concurrent unlink between handle open and disposition must not abort with Safety");
        assert!(
            matches!(
                race_outcome,
                FileDeleteOutcome::NotFound
                    | FileDeleteOutcome::Removed(_)
                    | FileDeleteOutcome::SkippedLocked(_)
            ),
            "unexpected outcome for concurrently unlinked handle"
        );

        // 2. File already marked DeletePending on another open handle when
        // safe_delete_file_via_handle_classified(..., allow_not_found = true) runs.
        let pending_path = fixture.path().join("already_delete_pending.db");
        fs::write(&pending_path, b"pending_bytes").unwrap();
        let other_handle = open_child_handle_relative(
            parent_handle,
            OsStr::new("already_delete_pending.db"),
            0x0001_0000 | 0x0080 | 0x0010_0000,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        )
        .unwrap()
        .unwrap();
        let disp_status = set_delete_disposition_ntstatus(other_handle.0);
        assert!(
            disp_status.is_ok(),
            "failed to mark other_handle DeletePending: 0x{:08X}",
            disp_status.0 as u32
        );

        let pending_outcome = safe_delete_file_via_handle_classified(
            parent_handle,
            OsStr::new("already_delete_pending.db"),
            &pending_path,
            true,
        )
        .expect("already DeletePending file must not abort with Safety");
        assert!(
            matches!(pending_outcome, FileDeleteOutcome::SkippedLocked(_)),
            "expected SkippedLocked for file held open in DeletePending state"
        );
        drop(other_handle);

        // 3. Security invariant: genuine STATUS_ACCESS_DENIED (0xC0000022) on
        // FileDispositionInformation (here via a handle lacking DELETE access) MUST remain a
        // hard TweakError::Safety even when allow_not_found is true.
        let denied_path = fixture.path().join("no_delete_right.db");
        fs::write(&denied_path, b"protected").unwrap();
        let no_delete_handle = open_child_handle_relative(
            parent_handle,
            OsStr::new("no_delete_right.db"),
            0x0080 | 0x0010_0000, // FILE_READ_ATTRIBUTES | SYNCHRONIZE (no DELETE right)
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        )
        .unwrap()
        .unwrap();

        let denied_err = delete_opened_file_handle_classified(
            no_delete_handle,
            parent_handle,
            OsStr::new("no_delete_right.db"),
            &denied_path,
            9,
            true,
        );
        match denied_err {
            Err(TweakError::Safety(msg)) => {
                assert!(
                    msg.contains("0xC0000022"),
                    "expected STATUS_ACCESS_DENIED (0xC0000022) in Safety error, got: {msg}"
                );
            }
            Ok(_) => panic!("genuine STATUS_ACCESS_DENIED must never succeed"),
            Err(other) => panic!("expected TweakError::Safety, got: {other:?}"),
        }
        assert!(denied_path.exists());
    }
}
