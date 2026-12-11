use crate::error::{Result, TweakError};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_DISPOSITION_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};

pub const FILE_ATTRIBUTE_REPARSE_POINT_MASK: u32 = 0x00000400;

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

pub fn safe_user_temp_dirs() -> Vec<PathBuf> {
    local_app_data()
        .into_iter()
        .map(|p| p.join("Temp"))
        .collect()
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

/// Internal helper: deletes a file safely via open kernel handle without following reparse points,
/// returning `Ok(Some(file_size))` if removed, `Ok(None)` if skipped (reparse point or directory).
fn safe_delete_file_via_handle_with_size(path: &Path) -> Result<Option<u64>> {
    let wide = path_to_wide_checked(path)?;

    let handle_raw = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x00010000 | 0x0080, // DELETE | FILE_READ_ATTRIBUTES
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT, // DO NOT FOLLOW REPARSE POINTS!
            None,
        )
    };

    let handle = match handle_raw {
        Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
        Err(e) => {
            return Err(TweakError::Safety(format!(
                "Failed to open handle for file deletion {:?}: {}",
                path, e
            )));
        }
        _ => {
            return Err(TweakError::Safety(format!(
                "Invalid handle returned for file deletion {:?}",
                path
            )));
        }
    };

    // Verify handle identity and attributes directly on open kernel handle
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query file information by handle for {:?}: {}",
            path, e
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
            path, e
        )));
    }

    Ok(Some(file_size))
}

/// Deletes a file safely using an open Windows handle without following reparse points.
/// Checks reparse attributes on the opened handle.
/// Returns Ok(true) if removed, Ok(false) if skipped (e.g. reparse point or directory detected on handle),
/// or Err on I/O failure.
pub fn safe_delete_file_via_handle(path: &Path) -> Result<bool> {
    Ok(safe_delete_file_via_handle_with_size(path)?.is_some())
}

/// Deletes an empty directory safely using an open Windows handle without following reparse points.
/// Checks reparse attributes on the opened handle.
/// Returns Ok(true) if removed, Ok(false) if skipped (e.g. reparse point or non-directory detected on handle),
/// or Err on I/O failure.
pub fn safe_delete_dir_via_handle(path: &Path) -> Result<bool> {
    let wide = path_to_wide_checked(path)?;

    let handle_raw = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x00010000 | 0x0080, // DELETE | FILE_READ_ATTRIBUTES
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, // Directory semantics + do not follow reparse points!
            None,
        )
    };

    let handle = match handle_raw {
        Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
        Err(e) => {
            return Err(TweakError::Safety(format!(
                "Failed to open handle for directory deletion {:?}: {}",
                path, e
            )));
        }
        _ => {
            return Err(TweakError::Safety(format!(
                "Invalid handle returned for directory deletion {:?}",
                path
            )));
        }
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query directory information by handle for {:?}: {}",
            path, e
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
            path, e
        )));
    }

    Ok(true)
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
    validate_spool_cleanup_path_with_root(target_path, system_root)?;
    clear_directory_contents_internal(target_path)
}

pub fn clear_safe_directory_with_stats(target_path: &Path) -> Result<CleanupStats> {
    validate_safe_cleanup_path(target_path)?;
    clear_directory_contents_internal(target_path)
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
        let wide = path_to_wide_checked(anc)?;
        let handle_raw = unsafe {
            CreateFileW(
                PCWSTR::from_raw(wide.as_ptr()),
                0x0080, // FILE_READ_ATTRIBUTES
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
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
                    "Failed to open ancestor directory handle for {:?}: {}",
                    anc, e
                )));
            }
            _ => {
                return Err(TweakError::Safety(format!(
                    "Invalid handle for ancestor directory {:?}",
                    anc
                )));
            }
        };

        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
        if let Err(e) = ok {
            return Err(TweakError::Safety(format!(
                "Failed to query ancestor directory information for {:?}: {}",
                anc, e
            )));
        }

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
    let wide = path_to_wide_checked(path)?;
    let handle_raw = unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            0x0001 | 0x0080, // FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES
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
                "Failed to open directory handle for {:?}: {}",
                path, e
            )));
        }
        _ => {
            return Err(TweakError::Safety(format!(
                "Invalid handle returned for directory {:?}",
                path
            )));
        }
    };

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = unsafe { GetFileInformationByHandle(handle.0, &mut info) };
    if let Err(e) = ok {
        return Err(TweakError::Safety(format!(
            "Failed to query directory information for {:?}: {}",
            path, e
        )));
    }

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

pub(crate) fn clear_explorer_caches(local: &Path) -> Result<()> {
    let icon_file = local.join("IconCache.db");
    validate_safe_cleanup_path(&icon_file)?;
    let _local_guard = lock_local_directory(local)?;
    let remove_file = |path: &Path| -> Result<()> {
        if !safe_delete_file_via_handle(path)? {
            return Err(TweakError::Safety(format!(
                "Skipped non-cache file: {path:?}"
            )));
        }
        Ok(())
    };
    if icon_file.try_exists()? {
        remove_file(&icon_file)?;
    }
    let explorer = local.join(r"Microsoft\Windows\Explorer");
    validate_safe_cleanup_path(&explorer)?;
    if explorer.try_exists()? {
        let _guard = lock_directory_chain(&explorer, local)?;
        for entry in fs::read_dir(&explorer)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if (name.starts_with("iconcache_") || name.starts_with("thumbcache_"))
                && name.ends_with(".db")
                && entry.file_type()?.is_file()
            {
                remove_file(&entry.path())?;
            }
        }
    }
    Ok(())
}

fn clear_directory_contents_internal(canonical_root: &Path) -> Result<CleanupStats> {
    match fs::symlink_metadata(canonical_root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(CleanupStats::default()),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let _root_guard = lock_local_directory(canonical_root)?;

    let mut queue = VecDeque::new();
    queue.push_back(canonical_root.to_path_buf());

    let mut dirs_to_remove = Vec::new();
    let mut stats = CleanupStats::default();

    while let Some(current_dir) = queue.pop_front() {
        // Boundary safety check: Ensure current_dir is inside canonical_root
        if !current_dir.starts_with(canonical_root) {
            return Err(TweakError::Safety(format!(
                "Directory escaped sandbox root: {:?}",
                current_dir
            )));
        }

        // Verify ancestor chain for current_dir before reading its entries
        let _ancestors = match lock_directory_chain(
            current_dir
                .parent()
                .filter(|p| p.starts_with(canonical_root))
                .unwrap_or(canonical_root),
            canonical_root,
        ) {
            Ok(guards) => guards,
            Err(e) => {
                stats.dirs_failed += 1;
                stats.errors.push(format!(
                    "Ancestor verification failed for directory {:?}: {}",
                    current_dir, e
                ));
                continue;
            }
        };

        // Verify current directory handle directly
        let _dir_guard = match if current_dir == canonical_root {
            Ok(None)
        } else {
            open_verified_dir_handle(&current_dir).map(Some)
        } {
            Ok(h) => h,
            Err(e) => {
                stats.dirs_failed += 1;
                stats.errors.push(format!(
                    "Directory handle verification failed for {:?}: {}",
                    current_dir, e
                ));
                continue;
            }
        };

        let entries = match fs::read_dir(&current_dir) {
            Ok(e) => e,
            Err(e) => {
                stats.dirs_failed += 1;
                stats
                    .errors
                    .push(format!("Failed to read directory {:?}: {}", current_dir, e));
                continue;
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    stats.files_failed += 1;
                    stats
                        .errors
                        .push(format!("Failed to read directory entry: {}", e));
                    continue;
                }
            };

            let entry_path = entry.path();

            if !entry_path.starts_with(canonical_root) {
                stats.files_failed += 1;
                stats
                    .errors
                    .push(format!("Entry escaped sandbox root: {:?}", entry_path));
                continue;
            }

            // NOTE: `_root_guard`, `_ancestors`, and `_dir_guard` hold open non-FILE_SHARE_DELETE
            // handles to the entire ancestor chain of `current_dir`, preventing ancestor swaps
            // without redundant per-file kernel handle re-verification.
            let ft = match entry.file_type() {
                Ok(ft) => ft,
                Err(e) => {
                    stats.files_failed += 1;
                    stats
                        .errors
                        .push(format!("Failed to read file type {:?}: {}", entry_path, e));
                    continue;
                }
            };

            if ft.is_symlink() {
                stats.files_failed += 1;
                stats.errors.push(format!(
                    "Skipping reparse point or symlink entry: {:?}",
                    entry_path
                ));
                continue;
            }

            if ft.is_file() {
                match safe_delete_file_via_handle_with_size(&entry_path) {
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
            } else if ft.is_dir() {
                // Guard against non-symlink/non-mountpoint reparse points on directories before queueing
                if is_reparse_point(&entry_path) {
                    stats.files_failed += 1;
                    stats.errors.push(format!(
                        "Skipping reparse point or symlink entry: {:?}",
                        entry_path
                    ));
                    continue;
                }
                dirs_to_remove.push(entry_path.clone());
                queue.push_back(entry_path);
            }
        }
    }

    // Remove empty subdirectories from deepest to shallowest
    dirs_to_remove.reverse();
    for d in dirs_to_remove {
        if d == canonical_root {
            continue;
        }

        if !d.starts_with(canonical_root) {
            continue;
        }

        // Verify ancestor chain before deleting directory
        let _ancestors =
            match lock_directory_chain(d.parent().unwrap_or(canonical_root), canonical_root) {
                Ok(guards) => guards,
                Err(e) => {
                    stats.dirs_failed += 1;
                    stats.errors.push(format!(
                        "Ancestor validation failed before removing directory {:?}: {}",
                        d, e
                    ));
                    continue;
                }
            };

        match safe_delete_dir_via_handle(&d) {
            Ok(true) => {
                stats.dirs_removed += 1;
            }
            Ok(false) => {
                stats.dirs_failed += 1;
                stats
                    .errors
                    .push(format!("Directory {:?} was skipped by handle deletion", d));
            }
            Err(e) => {
                stats.dirs_failed += 1;
                stats
                    .errors
                    .push(format!("Failed to remove directory {:?}: {}", d, e));
            }
        }
    }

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
}
