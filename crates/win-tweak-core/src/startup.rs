use crate::error::{Result, TweakError};
use crate::journal::Journal;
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

pub fn get_user_startup_dir() -> Option<PathBuf> {
    if let Ok(app_data) = std::env::var("APPDATA") {
        let p = Path::new(&app_data).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
        Some(p)
    } else {
        None
    }
}

pub fn set_startup_program_state(
    item: &StartupProgram,
    enable: bool,
    journal: &Journal,
) -> Result<()> {
    if item.enabled == enable {
        return Ok(());
    }

    let started_tx = if !journal.is_active() && !journal.is_dry_run() {
        let tx_key = format!("startup_item:{}", item.name);
        journal.start_snapshot(std::slice::from_ref(&tx_key))?;
        journal.set_current_key(Some(tx_key));
        true
    } else {
        false
    };

    let op_res = apply_startup_program_state(item, enable, journal);

    if started_tx {
        journal.set_current_key(None);
        match &op_res {
            Ok(()) => {
                journal.complete_snapshot("Completed", &[])?;
            }
            Err(e) => {
                let _ = journal.complete_snapshot("CompletedWithErrors", &[e.to_string()]);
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
fn move_file_no_overwrite(src: &Path, dst: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::MoveFileW;

    let mut src_wide: Vec<u16> = src.as_os_str().encode_wide().collect();
    let mut dst_wide: Vec<u16> = dst.as_os_str().encode_wide().collect();
    if src_wide.contains(&0) || dst_wide.contains(&0) {
        return Err(TweakError::Safety(
            "Startup file path must not contain NUL bytes".to_string(),
        ));
    }
    src_wide.push(0);
    dst_wide.push(0);

    unsafe {
        MoveFileW(
            PCWSTR::from_raw(src_wide.as_ptr()),
            PCWSTR::from_raw(dst_wide.as_ptr()),
        )
    }
    .map_err(|e| {
        TweakError::System(format!(
            "Failed to rename startup file without overwrite: {}",
            e
        ))
    })
}

#[cfg(not(windows))]
fn move_file_no_overwrite(src: &Path, dst: &Path) -> Result<()> {
    std::fs::rename(src, dst)
        .map_err(|e| TweakError::System(format!("Failed to rename startup file: {}", e)))
}

fn apply_startup_program_state(
    item: &StartupProgram,
    enable: bool,
    journal: &Journal,
) -> Result<()> {
    if item.location.contains("Run") {
        let active_path = resolve_allowed_run_key(&item.reg_path)?;
        let disabled_path = format!("{}_Disabled", active_path);

        let kind = if item.command_kind.is_empty() {
            "String"
        } else {
            &item.command_kind
        };
        let val = Value::String(item.command.clone());

        if enable {
            journal.set_reg(active_path, &item.name, &val, kind)?;
            journal.remove_reg_value(&disabled_path, &item.name)?;
        } else {
            journal.set_reg(&disabled_path, &item.name, &val, kind)?;
            journal.remove_reg_value(active_path, &item.name)?;
        }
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

        let startup_dir = get_user_startup_dir().ok_or_else(|| {
            TweakError::Safety("Could not resolve user startup folder path".to_string())
        })?;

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
