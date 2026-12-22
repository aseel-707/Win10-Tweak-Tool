use crate::error::{Result, TweakError};
use crate::journal::{Journal, SnapshotAbortGuard};
use crate::registry::reg_enum_values;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StartupProgram {
    pub name: String,
    pub command: String,
    pub command_kind: String,
    pub location: String,
    pub reg_path: String,
    pub enabled: bool,
}

struct RunKeySpec {
    path: &'static str,
    location: &'static str,
    enabled: bool,
}

pub fn get_startup_programs() -> Result<Vec<StartupProgram>> {
    let mut list = Vec::new();

    let run_keys = [
        RunKeySpec {
            path: "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            location: "HKCU Run",
            enabled: true,
        },
        RunKeySpec {
            path: "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run_Disabled",
            location: "HKCU Run",
            enabled: false,
        },
        RunKeySpec {
            path: "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
            location: "HKLM Run",
            enabled: true,
        },
        RunKeySpec {
            path: "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run_Disabled",
            location: "HKLM Run",
            enabled: false,
        },
        RunKeySpec {
            path: "HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
            location: "HKLM Run (32-bit)",
            enabled: true,
        },
        RunKeySpec {
            path: "HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run_Disabled",
            location: "HKLM Run (32-bit)",
            enabled: false,
        },
    ];

    for spec in &run_keys {
        if let Ok(values) = reg_enum_values(spec.path) {
            for (name, kind, val) in values {
                let cmd_str = match &val {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => val.to_string(),
                };
                list.push(StartupProgram {
                    name,
                    command: cmd_str,
                    command_kind: kind,
                    location: spec.location.to_string(),
                    reg_path: spec.path.to_string(),
                    enabled: spec.enabled,
                });
            }
        }
    }

    if let Some(startup_dir) = get_user_startup_dir() {
        if startup_dir.is_dir() && !crate::cleaner::is_reparse_point(&startup_dir) {
            if let Ok(entries) = std::fs::read_dir(&startup_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !crate::cleaner::is_reparse_point(&path) && path.is_file() {
                        let file_name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let is_disabled = file_name.ends_with(".disabled");
                        let clean_name = if is_disabled {
                            file_name[..file_name.len() - 9].to_string()
                        } else {
                            file_name
                        };
                        list.push(StartupProgram {
                            name: clean_name,
                            command: path.to_string_lossy().to_string(),
                            command_kind: "File".to_string(),
                            location: "Startup Folder".to_string(),
                            reg_path: path.to_string_lossy().to_string(),
                            enabled: !is_disabled,
                        });
                    }
                }
            }
        }
    }

    Ok(list)
}

pub(crate) fn resolve_user_startup_dir() -> Result<PathBuf> {
    crate::cleaner::shell_folder(windows::Win32::UI::Shell::CSIDL_STARTUP)
}

pub fn get_user_startup_dir() -> Option<PathBuf> {
    resolve_user_startup_dir().ok()
}

pub fn set_startup_program_state(
    item: &StartupProgram,
    enable: bool,
    journal: &Journal,
) -> Result<()> {
    set_startup_program_state_inner(item, enable, journal, None)
}

pub fn set_startup_program_state_with_dir(
    item: &StartupProgram,
    enable: bool,
    journal: &Journal,
    startup_dir: &Path,
) -> Result<()> {
    set_startup_program_state_inner(item, enable, journal, Some(startup_dir))
}

fn set_startup_program_state_inner(
    item: &StartupProgram,
    enable: bool,
    journal: &Journal,
    startup_dir_override: Option<&Path>,
) -> Result<()> {
    set_startup_program_state_with_op(item, enable, journal, |item, enable, journal| {
        apply_startup_program_state(item, enable, journal, startup_dir_override)
    })
}

fn set_startup_program_state_with_op<F>(
    item: &StartupProgram,
    enable: bool,
    journal: &Journal,
    op: F,
) -> Result<()>
where
    F: FnOnce(&StartupProgram, bool, &Journal) -> Result<()>,
{
    if item.enabled == enable {
        return Ok(());
    }

    let mut started_tx = if !journal.is_active() && !journal.is_dry_run() {
        let tx_key = format!("startup_item:{}", item.name);
        journal.start_snapshot(std::slice::from_ref(&tx_key))?;
        let guard = SnapshotAbortGuard::new(journal);
        journal.set_current_key(Some(tx_key.clone()));
        Some((tx_key, guard))
    } else {
        None
    };

    let op_res = op(item, enable, journal);

    if let Some((tx_key, mut guard)) = started_tx.take() {
        journal.set_current_key(None);
        match &op_res {
            Ok(()) => {
                journal.complete_snapshot("Completed", &[])?;
                guard.disarm();
            }
            Err(e) => {
                journal.finish_batch_selection(0, Some(&tx_key));
                if journal
                    .complete_snapshot("CompletedWithErrors", &[e.to_string()])
                    .is_ok()
                {
                    guard.disarm();
                }
            }
        }
    }

    op_res
}

const ALLOWED_RUN_KEYS: &[&str] = &[
    "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
    "HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
    "HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
];

fn resolve_allowed_run_key(raw_reg_path: &str) -> Result<&'static str> {
    let normalized = raw_reg_path
        .trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let active_lower = normalized.strip_suffix("_disabled").unwrap_or(&normalized);

    for &allowed in ALLOWED_RUN_KEYS {
        if allowed.eq_ignore_ascii_case(active_lower) {
            return Ok(allowed);
        }
    }

    Err(TweakError::Safety(format!(
        "Startup registry path is not in the authorized Run key allowlist: {}",
        raw_reg_path
    )))
}

#[cfg(windows)]
pub(crate) fn move_file_no_overwrite(src: &Path, dst: &Path) -> Result<()> {
    use crate::cleaner::{SafeHandle, FILE_ATTRIBUTE_REPARSE_POINT_MASK};
    use std::ffi::c_void;
    use std::mem::{offset_of, size_of};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{addr_of_mut, copy_nonoverlapping};
    use windows::core::PCWSTR;
    use windows::Wdk::Storage::FileSystem::{FileRenameInformation, NtSetInformationFile};
    use windows::Win32::Foundation::{BOOLEAN, HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FileRenameInfo, GetFileInformationByHandle, SetFileInformationByHandle,
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::IO_STATUS_BLOCK;

    let mut src_wide: Vec<u16> = src.as_os_str().encode_wide().collect();
    if src_wide.is_empty() || src_wide.contains(&0) {
        return Err(TweakError::Safety(
            "Startup file path must be non-empty and must not contain NUL bytes".to_string(),
        ));
    }
    src_wide.push(0);

    // When renaming within the same directory (all startup file toggles and rollbacks),
    // call NtSetInformationFile(FileRenameInformation) directly with RootDirectory = NULL and
    // the bare destination file name. Unlike Win32 SetFileInformationByHandle(FileRenameInfo)
    // (which resolves bare names against the process CWD and invokes IopOpenLinkOrRenameTarget
    // on full paths), a native NT simple rename operates in-place within the file's parent
    // directory without reopening the parent directory or conflicting with lock_local_directory.
    let same_dir = src.parent().is_some() && src.parent() == dst.parent();
    let dst_wide: Vec<u16> = if same_dir {
        let dst_name = dst.file_name().ok_or_else(|| {
            TweakError::Safety("Destination startup file path must include a file name".to_string())
        })?;
        let wide: Vec<u16> = dst_name.encode_wide().collect();
        if wide.is_empty()
            || wide.contains(&0)
            || wide.contains(&(b'\\' as u16))
            || wide.contains(&(b'/' as u16))
            || wide.contains(&(b':' as u16))
            || wide.as_slice() == [b'.' as u16]
            || wide.as_slice() == [b'.' as u16, b'.' as u16]
        {
            return Err(TweakError::Safety(
                "Destination startup file name is invalid for same-directory rename".to_string(),
            ));
        }
        wide
    } else {
        let wide: Vec<u16> = dst.as_os_str().encode_wide().collect();
        if wide.is_empty() || wide.contains(&0) {
            return Err(TweakError::Safety(
                "Startup file path must be non-empty and must not contain NUL bytes".to_string(),
            ));
        }
        wide
    };

    // Open the source file without following reparse points and without FILE_SHARE_DELETE
    // so another process cannot rename or delete it while we inspect and rename via handle.
    let handle_raw = unsafe {
        CreateFileW(
            PCWSTR::from_raw(src_wide.as_ptr()),
            0x00010000 | 0x0080, // DELETE | FILE_READ_ATTRIBUTES
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };

    let handle = match handle_raw {
        Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => SafeHandle(h),
        Err(e) => {
            return Err(TweakError::System(format!(
                "Failed to open startup file handle for rename {:?}: {}",
                src, e
            )));
        }
        _ => {
            return Err(TweakError::Safety(format!(
                "Invalid handle returned for startup file {:?}",
                src
            )));
        }
    };

    // Verify on the open kernel handle that the source is a regular file and not a reparse point.
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if let Err(e) = unsafe { GetFileInformationByHandle(handle.0, &mut info) } {
        return Err(TweakError::Safety(format!(
            "Failed to query startup file information by handle for {:?}: {}",
            src, e
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_MASK) != 0 {
        return Err(TweakError::Safety(format!(
            "Refusing to rename startup reparse point / symlink: {:?}",
            src
        )));
    }

    if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
        return Err(TweakError::Safety(format!(
            "Refusing to rename directory as startup file: {:?}",
            src
        )));
    }

    let file_name_bytes = dst_wide
        .len()
        .checked_mul(size_of::<u16>())
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| {
            TweakError::Safety("Destination startup file path is too long".to_string())
        })?;

    let header_offset = offset_of!(FILE_RENAME_INFO, FileName);
    let required_bytes = header_offset
        .checked_add((dst_wide.len() + 1) * size_of::<u16>())
        .ok_or_else(|| {
            TweakError::Safety("Destination startup file path is too long".to_string())
        })?;
    let info_size = required_bytes.max(size_of::<FILE_RENAME_INFO>());
    let info_size_u32 = u32::try_from(info_size)
        .map_err(|_| TweakError::Safety("Destination startup file path is too long".to_string()))?;

    // 8-byte aligned zeroed buffer satisfying align_of::<FILE_RENAME_INFO>().
    let mut buf = vec![0u64; info_size.div_ceil(size_of::<u64>())];
    let rename_ptr = buf.as_mut_ptr() as *mut FILE_RENAME_INFO;

    unsafe {
        (*rename_ptr).Anonymous.ReplaceIfExists = BOOLEAN(0);
        (*rename_ptr).RootDirectory = HANDLE::default();
        (*rename_ptr).FileNameLength = file_name_bytes;
        let name_ptr = addr_of_mut!((*rename_ptr).FileName) as *mut u16;
        copy_nonoverlapping(dst_wide.as_ptr(), name_ptr, dst_wide.len());
        *name_ptr.add(dst_wide.len()) = 0;

        if same_dir {
            let mut iosb = IO_STATUS_BLOCK::default();
            let status = NtSetInformationFile(
                handle.0,
                &mut iosb,
                rename_ptr as *const c_void,
                info_size_u32,
                FileRenameInformation,
            );
            if status.is_ok() {
                Ok(())
            } else {
                Err(TweakError::System(format!(
                    "Failed to rename startup file without overwrite: NTSTATUS(0x{:08X})",
                    status.0 as u32
                )))
            }
        } else {
            SetFileInformationByHandle(
                handle.0,
                FileRenameInfo,
                rename_ptr as *const c_void,
                info_size_u32,
            )
            .map_err(|e| {
                TweakError::System(format!(
                    "Failed to rename startup file without overwrite: {}",
                    e
                ))
            })
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn move_file_no_overwrite(src: &Path, dst: &Path) -> Result<()> {
    std::fs::rename(src, dst)
        .map_err(|e| TweakError::System(format!("Failed to rename startup file: {}", e)))
}

// Registry values have no atomic compare-and-move operation. Validate both
// sides before making any changes, and recheck the source before deleting it.
// If another writer changes the source during the copy, leave it untouched.
// The journal retains the baseline for the destination already written.
fn move_startup_registry_value<Read, Set, Remove>(
    item: &StartupProgram,
    source: &str,
    destination: &str,
    dry_run: bool,
    mut read: Read,
    mut set: Set,
    mut remove: Remove,
) -> Result<()>
where
    Read: FnMut(&str, &str) -> Result<Option<(String, Value)>>,
    Set: FnMut(&str, &str, &Value, &str) -> Result<()>,
    Remove: FnMut(&str, &str) -> Result<()>,
{
    let kind = if item.command_kind.is_empty() {
        "String"
    } else {
        &item.command_kind
    };
    let expected = Value::String(item.command.clone());
    let validate_source = |current: Option<(String, Value)>| {
        match current {
        Some((current_kind, current_value))
            if current_kind.eq_ignore_ascii_case(kind) && current_value == expected =>
        {
            Ok(())
        }
        _ => Err(TweakError::Safety(format!(
            "Startup registry source changed or disappeared: {}. Refresh the startup list before retrying.",
            item.name
        ))),
    }
    };

    // A Run command must be a string, with or without expansion.
    if !kind.eq_ignore_ascii_case("String") && !kind.eq_ignore_ascii_case("ExpandString") {
        return Err(TweakError::Safety(format!(
            "Unsupported startup registry value type: {}",
            kind
        )));
    }

    validate_source(read(source, &item.name)?)?;
    if read(destination, &item.name)?.is_some() {
        return Err(TweakError::Safety(format!(
            "Destination startup registry value already exists: {}. Refresh the startup list before retrying.",
            item.name
        )));
    }
    set(destination, &item.name, &expected, kind)?;
    if dry_run {
        return remove(source, &item.name);
    }
    match read(destination, &item.name)? {
        Some((current_kind, current_value))
            if current_kind.eq_ignore_ascii_case(kind) && current_value == expected => {}
        _ => {
            return Err(TweakError::Safety(format!(
                "Destination startup registry value changed during toggle: {}. Refresh the startup list before retrying.",
                item.name
            )));
        }
    }
    validate_source(read(source, &item.name)?)?;
    remove(source, &item.name)
}

fn apply_startup_program_state(
    item: &StartupProgram,
    enable: bool,
    journal: &Journal,
    startup_dir_override: Option<&Path>,
) -> Result<()> {
    if item.location.contains("Run") {
        let active_path = resolve_allowed_run_key(&item.reg_path)?;
        let disabled_path = format!("{}_Disabled", active_path);

        let (source, destination) = if enable {
            (disabled_path.as_str(), active_path)
        } else {
            (active_path, disabled_path.as_str())
        };

        move_startup_registry_value(
            item,
            source,
            destination,
            journal.is_dry_run(),
            crate::registry::reg_get_raw,
            |path, name, value, kind| journal.set_reg(path, name, value, kind),
            |path, name| journal.remove_reg_value(path, name),
        )?;
        Ok(())
    } else if item.location == "Startup Folder" {
        if item.reg_path.contains('\0') {
            return Err(TweakError::Safety(
                "Startup item path must not contain NUL bytes".to_string(),
            ));
        }
        let source_path = PathBuf::from(&item.reg_path);
        if source_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(TweakError::Safety(format!(
                "Path traversal '..' is prohibited in startup item path: {:?}",
                source_path
            )));
        }

        let startup_dir = match startup_dir_override {
            Some(dir) => dir.to_path_buf(),
            None => resolve_user_startup_dir().map_err(|_| {
                TweakError::Safety("Could not resolve user startup folder path".to_string())
            })?,
        };

        if !startup_dir.is_absolute()
            || startup_dir
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(TweakError::Safety(format!(
                "Invalid user startup directory path: {:?}",
                startup_dir
            )));
        }

        // Pin the entire directory chain from the volume root to Startup before canonicalization
        // so no ancestor or Startup itself can be a junction or swapped during the toggle.
        let _startup_guard = crate::cleaner::lock_local_directory(&startup_dir)?;

        // Reject reparse points / symlinks before canonicalization
        if crate::cleaner::is_reparse_point(&startup_dir)
            || crate::cleaner::is_reparse_point(&source_path)
        {
            return Err(TweakError::Safety(format!(
                "Startup directory or item is a reparse point / symlink: {:?}",
                source_path
            )));
        }

        // Canonical/prefix safety check: ensure the file is a direct child file inside the user startup folder
        let source_canon = dunce::canonicalize(&source_path).map_err(|e| {
            TweakError::Safety(format!("Cannot canonicalize startup item path: {}", e))
        })?;
        let startup_canon = dunce::canonicalize(&startup_dir).map_err(|e| {
            TweakError::Safety(format!("Cannot canonicalize startup directory: {}", e))
        })?;

        if crate::cleaner::is_reparse_point(&startup_canon)
            || crate::cleaner::is_reparse_point(&source_canon)
        {
            return Err(TweakError::Safety(format!(
                "Canonical startup directory or item is a reparse point: {:?}",
                source_canon
            )));
        }

        if source_canon == startup_canon || source_canon.parent() != Some(startup_canon.as_path()) {
            return Err(TweakError::Safety(format!(
                "Startup item must be a direct child file of the designated startup directory: {:?}",
                source_canon
            )));
        }

        if !source_canon.is_file() {
            return Err(TweakError::Safety(format!(
                "Startup item must be a regular file: {:?}",
                source_canon
            )));
        }

        let source_name = source_canon
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| TweakError::Safety("Invalid startup file name".to_string()))?;

        let destination = if enable {
            if let Some(stripped) = source_name.strip_suffix(".disabled") {
                if stripped.is_empty() {
                    return Err(TweakError::Safety(
                        "Invalid disabled startup file name".to_string(),
                    ));
                }
                startup_canon.join(stripped)
            } else {
                return Err(TweakError::Safety(
                    "Startup item to enable does not have .disabled suffix".to_string(),
                ));
            }
        } else {
            startup_canon.join(format!("{}.disabled", source_name))
        };

        if crate::cleaner::is_reparse_point(&destination)
            || std::fs::symlink_metadata(&destination).is_ok()
        {
            return Err(TweakError::Safety(format!(
                "Destination startup file already exists: {:?}",
                destination
            )));
        }

        if journal.is_dry_run() {
            return Ok(());
        }

        let src_str = source_canon.to_string_lossy().to_string();
        let dst_str = destination.to_string_lossy().to_string();

        journal.record_file_move(&src_str, &dst_str)?;
        move_file_no_overwrite(&source_canon, &destination)?;

        Ok(())
    } else {
        Err(TweakError::Safety(format!(
            "Unsupported startup item location: {}",
            item.location
        )))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn registry_program() -> StartupProgram {
        StartupProgram {
            name: "example".to_string(),
            command: "%APPDATA%\\example.exe".to_string(),
            command_kind: "ExpandString".to_string(),
            location: "HKCU Run".to_string(),
            reg_path: ALLOWED_RUN_KEYS[0].to_string(),
            enabled: true,
        }
    }

    #[test]
    fn startup_registry_preflight_never_writes_on_conflict() {
        let item = registry_program();
        let expected = (
            item.command_kind.clone(),
            Value::String(item.command.clone()),
        );
        let changed = (
            item.command_kind.clone(),
            Value::String("new-command".to_string()),
        );
        let wrong_kind = ("String".to_string(), expected.1.clone());

        for (source, destination) in [
            (None, None),
            (Some(changed), None),
            (Some(wrong_kind), None),
            (Some(expected.clone()), Some(expected.clone())),
            (
                Some(expected.clone()),
                Some(("String".to_string(), Value::Null)),
            ),
        ] {
            let result = move_startup_registry_value(
                &item,
                "source",
                "destination",
                false,
                |path, _| {
                    Ok(if path == "source" {
                        source.clone()
                    } else {
                        destination.clone()
                    })
                },
                |_, _, _, _| panic!("must not write on conflict"),
                |_, _| panic!("must not remove on conflict"),
            );
            assert!(matches!(result, Err(TweakError::Safety(_))));
        }
    }

    #[test]
    fn startup_registry_success_preserves_type_and_value() {
        use std::cell::RefCell;
        use std::collections::HashMap;

        let item = registry_program();
        let expected = (
            item.command_kind.clone(),
            Value::String(item.command.clone()),
        );
        let values = RefCell::new(HashMap::from([("source".to_string(), expected.clone())]));
        move_startup_registry_value(
            &item,
            "source",
            "destination",
            false,
            |path, _| Ok(values.borrow().get(path).cloned()),
            |path, _, value, kind| {
                values
                    .borrow_mut()
                    .insert(path.to_string(), (kind.to_string(), value.clone()));
                Ok(())
            },
            |path, _| {
                values.borrow_mut().remove(path);
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(
            values.into_inner(),
            HashMap::from([("destination".to_string(), expected)])
        );
    }

    #[test]
    fn startup_registry_does_not_remove_source_changed_during_copy() {
        use std::cell::RefCell;
        use std::collections::HashMap;

        let item = registry_program();
        let expected = (
            item.command_kind.clone(),
            Value::String(item.command.clone()),
        );
        let changed = (
            "String".to_string(),
            Value::String("new-command".to_string()),
        );
        let values = RefCell::new(HashMap::from([("source".to_string(), expected.clone())]));
        let result = move_startup_registry_value(
            &item,
            "source",
            "destination",
            false,
            |path, _| Ok(values.borrow().get(path).cloned()),
            |path, _, value, kind| {
                values
                    .borrow_mut()
                    .insert(path.to_string(), (kind.to_string(), value.clone()));
                values
                    .borrow_mut()
                    .insert("source".to_string(), changed.clone());
                Ok(())
            },
            |_, _| panic!("must not remove changed source"),
        );
        assert!(matches!(result, Err(TweakError::Safety(_))));
        assert_eq!(
            values.into_inner(),
            HashMap::from([
                ("destination".to_string(), expected),
                ("source".to_string(), changed),
            ])
        );
    }

    #[test]
    fn test_lock_local_directory_blocks_renaming_startup_and_ancestors() {
        let tmp = tempdir().unwrap();
        let programs = tmp
            .path()
            .join("AppData\\Microsoft\\Windows\\Start Menu\\Programs");
        let startup = programs.join("Startup");
        fs::create_dir_all(&startup).unwrap();

        let guard = crate::cleaner::lock_local_directory(&startup).unwrap();

        let renamed_startup = programs.join("Startup_Renamed");
        assert!(
            fs::rename(&startup, &renamed_startup).is_err(),
            "Holding lock_local_directory guard must block renaming Startup"
        );

        let renamed_programs = tmp
            .path()
            .join("AppData\\Microsoft\\Windows\\Start Menu\\Programs_Renamed");
        assert!(
            fs::rename(&programs, &renamed_programs).is_err(),
            "Holding lock_local_directory guard must block renaming ancestor directory"
        );

        drop(guard);

        // Once the guard is released, renaming succeeds normally.
        fs::rename(&startup, &renamed_startup).unwrap();
        assert!(renamed_startup.exists());
    }

    #[test]
    fn test_move_file_no_overwrite_refuses_existing_destination() {
        let tmp = tempdir().unwrap();
        let src = tmp.path().join("app.lnk.disabled");
        let dst = tmp.path().join("app.lnk");
        fs::write(&src, b"disabled_payload").unwrap();
        fs::write(&dst, b"existing_payload").unwrap();

        let res = move_file_no_overwrite(&src, &dst);
        assert!(
            res.is_err(),
            "move_file_no_overwrite must fail when destination already exists"
        );
        assert_eq!(fs::read(&src).unwrap(), b"disabled_payload");
        assert_eq!(fs::read(&dst).unwrap(), b"existing_payload");
    }

    #[test]
    fn test_lock_local_directory_allows_child_move_file_no_overwrite() {
        let tmp = tempdir().unwrap();
        let programs = tmp
            .path()
            .join("AppData\\Microsoft\\Windows\\Start Menu\\Programs");
        let startup = programs.join("Startup");
        fs::create_dir_all(&startup).unwrap();

        let src = startup.join("MockApp.lnk");
        let dst = startup.join("MockApp.lnk.disabled");
        fs::write(&src, b"mock shortcut").unwrap();

        let guard = crate::cleaner::lock_local_directory(&startup).unwrap();

        move_file_no_overwrite(&src, &dst).unwrap();
        assert!(!src.exists());
        assert!(dst.exists());

        move_file_no_overwrite(&dst, &src).unwrap();
        assert!(src.exists());
        assert!(!dst.exists());

        drop(guard);
    }

    #[cfg(windows)]
    #[test]
    fn failed_startup_completion_on_success_aborts_and_preserves_wal() {
        use crate::journal::JournalLock;
        use std::os::windows::fs::OpenOptionsExt;

        let tmp = tempdir().unwrap();
        let snap_dir = tmp.path().join("snapshots");
        let startup_dir = tmp.path().join("Startup");
        fs::create_dir_all(&startup_dir).unwrap();

        let src = startup_dir.join("Demo.lnk");
        let dst = startup_dir.join("Demo.lnk.disabled");
        fs::write(&src, b"startup payload").unwrap();

        let journal = Journal::new(Some(snap_dir.clone())).unwrap();
        let item = StartupProgram {
            name: "Demo.lnk".to_string(),
            command: src.to_string_lossy().to_string(),
            command_kind: "File".to_string(),
            location: "Startup Folder".to_string(),
            reg_path: src.to_string_lossy().to_string(),
            enabled: true,
        };

        let mut snap_path: Option<PathBuf> = None;
        let mut reader_lock: Option<fs::File> = None;
        let res = set_startup_program_state_with_op(&item, false, &journal, |it, en, j| {
            apply_startup_program_state(it, en, j, Some(&startup_dir))?;
            let path = j.active_snapshot_path().expect("active snapshot path");
            let reader = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&path)
                .unwrap();
            snap_path = Some(path);
            reader_lock = Some(reader);
            Ok(())
        });

        assert!(
            res.is_err(),
            "complete_snapshot error must be returned on startup success path"
        );
        assert!(
            !journal.is_active(),
            "journal must not stay active after failed startup completion"
        );
        assert!(
            JournalLock::acquire(&snap_dir).is_ok(),
            ".journal.lock must be released after failed startup completion"
        );

        let snap_path = snap_path.expect("snapshot path recorded");
        let wal_path = PathBuf::from(format!("{}.wal", snap_path.display()));
        assert!(wal_path.exists(), "WAL sidecar must remain on disk");
        assert!(!src.exists() && dst.exists());

        drop(reader_lock);

        let replayed = Journal::read_json_snapshot(&snap_path).unwrap();
        assert_eq!(replayed.status, "InProgress");
        assert_eq!(replayed.file_moves.len(), 1);

        journal
            .restore_snapshot_with_startup_dir(&snap_path, &[], &startup_dir)
            .unwrap();
        assert!(src.exists() && !dst.exists());
        assert_eq!(fs::read(&src).unwrap(), b"startup payload");
        assert!(!wal_path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn failed_startup_completion_on_error_aborts_and_returns_op_err() {
        use crate::journal::JournalLock;
        use std::os::windows::fs::OpenOptionsExt;

        let tmp = tempdir().unwrap();
        let snap_dir = tmp.path().join("snapshots");
        let startup_dir = tmp.path().join("Startup");
        fs::create_dir_all(&startup_dir).unwrap();

        let src = startup_dir.join("DemoErr.lnk");
        let dst = startup_dir.join("DemoErr.lnk.disabled");
        fs::write(&src, b"startup err payload").unwrap();

        let journal = Journal::new(Some(snap_dir.clone())).unwrap();
        let item = StartupProgram {
            name: "DemoErr.lnk".to_string(),
            command: src.to_string_lossy().to_string(),
            command_kind: "File".to_string(),
            location: "Startup Folder".to_string(),
            reg_path: src.to_string_lossy().to_string(),
            enabled: true,
        };

        let mut snap_path: Option<PathBuf> = None;
        let mut reader_lock: Option<fs::File> = None;
        let res = set_startup_program_state_with_op(&item, false, &journal, |it, en, j| {
            apply_startup_program_state(it, en, j, Some(&startup_dir))?;
            let path = j.active_snapshot_path().expect("active snapshot path");
            let reader = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&path)
                .unwrap();
            snap_path = Some(path);
            reader_lock = Some(reader);
            Err(TweakError::AccessDenied)
        });

        assert!(
            matches!(res, Err(TweakError::AccessDenied)),
            "startup error path must continue returning original op_res"
        );
        assert!(
            !journal.is_active(),
            "journal must not stay active after failed startup error-branch completion"
        );
        assert!(
            JournalLock::acquire(&snap_dir).is_ok(),
            ".journal.lock must be released after failed startup error-branch completion"
        );

        let snap_path = snap_path.expect("snapshot path recorded");
        let wal_path = PathBuf::from(format!("{}.wal", snap_path.display()));
        assert!(wal_path.exists(), "WAL sidecar must remain on disk");

        drop(reader_lock);

        journal
            .restore_snapshot_with_startup_dir(&snap_path, &[], &startup_dir)
            .unwrap();
        assert!(src.exists() && !dst.exists());
        assert_eq!(fs::read(&src).unwrap(), b"startup err payload");
        assert!(!wal_path.exists());
    }
}
