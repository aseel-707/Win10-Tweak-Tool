use crate::catalog::{catalog_slice, find_tweak};
use crate::error::{Result, TweakError};
use crate::journal::{Journal, SnapshotAbortGuard};
use crate::models::{TweakLiveStatus, WriteBlockCause};
use crate::plan::get_tweak_plan;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::PathBuf;

thread_local! {
    static CURRENT_TWEAK_WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn record_current_tweak_warning(note: impl Into<String>) {
    let note = note.into();
    if !note.trim().is_empty() {
        CURRENT_TWEAK_WARNINGS.with(|cell| cell.borrow_mut().push(note));
    }
}

fn clear_current_tweak_warnings() {
    CURRENT_TWEAK_WARNINGS.with(|cell| cell.borrow_mut().clear());
}

fn take_current_tweak_warnings() -> Vec<String> {
    CURRENT_TWEAK_WARNINGS.with(|cell| std::mem::take(&mut *cell.borrow_mut()))
}

struct TweakWarningScopeGuard;

impl Drop for TweakWarningScopeGuard {
    fn drop(&mut self) {
        clear_current_tweak_warnings();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BatchItemStatus {
    Applied,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BatchResultItem {
    pub key: String,
    pub status: BatchItemStatus,
    pub success: bool,
    pub message: String,
    pub reversible: bool,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub block_cause: Option<WriteBlockCause>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BatchResult {
    pub success: bool,
    pub results: Vec<BatchResultItem>,
    pub snapshot_path: Option<PathBuf>,
    pub message: String,
    pub title: String,
    pub icon: String,
    #[serde(default)]
    pub verified_count: usize,
    #[serde(default)]
    pub blocked_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_rollback_key: Option<String>,
}

impl BatchResult {
    pub fn applied_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| r.status == BatchItemStatus::Applied)
            .count()
    }

    pub fn failed_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| r.status == BatchItemStatus::Failed)
            .count()
    }

    pub fn skipped_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| r.status == BatchItemStatus::Skipped)
            .count()
    }

    pub fn remaining_keys(&self) -> Vec<String> {
        self.results
            .iter()
            .filter(|r| matches!(r.status, BatchItemStatus::Failed | BatchItemStatus::Skipped))
            .map(|r| r.key.clone())
            .collect()
    }

    pub fn rollback_applied_keys(&self) -> Vec<String> {
        self.results
            .iter()
            .filter(|r| {
                (r.reversible && r.status == BatchItemStatus::Applied)
                    || (r.status == BatchItemStatus::Failed
                        && self.partial_rollback_key.as_ref() == Some(&r.key))
            })
            .map(|r| r.key.clone())
            .collect()
    }
}

fn push_skipped_remaining(results: &mut Vec<BatchResultItem>, remaining: &[String]) {
    for remaining_key in remaining {
        let remaining_reversible = find_tweak(remaining_key)
            .map(|d| d.reversible)
            .unwrap_or(false);
        results.push(BatchResultItem {
            key: remaining_key.clone(),
            status: BatchItemStatus::Skipped,
            success: false,
            message: "Skipped after earlier failure".to_string(),
            reversible: remaining_reversible,
            verified: false,
            block_cause: None,
        });
    }
}

pub fn invoke_tweak_batch(keys: &[String], gui: bool, journal: &Journal) -> Result<BatchResult> {
    invoke_tweak_batch_impl(keys, gui, journal, |def, j| (def.apply)(j), true)
}

/// Runs a batch with a caller-supplied applier. A custom applier does not touch the real
/// system state, so post-write read-back verification is skipped for it.
pub fn invoke_tweak_batch_with_applier<F>(
    keys: &[String],
    gui: bool,
    journal: &Journal,
    applier: F,
) -> Result<BatchResult>
where
    F: FnMut(&crate::catalog::TweakDefinition, &Journal) -> Result<()>,
{
    invoke_tweak_batch_impl(keys, gui, journal, applier, false)
}

fn invoke_tweak_batch_impl<F>(
    keys: &[String],
    gui: bool,
    journal: &Journal,
    mut applier: F,
    verify_read_back: bool,
) -> Result<BatchResult>
where
    F: FnMut(&crate::catalog::TweakDefinition, &Journal) -> Result<()>,
{
    if keys.is_empty() {
        return Err(TweakError::Catalog(
            "Select at least one option.".to_string(),
        ));
    }

    let catalog = catalog_slice();
    let catalog_keys: Vec<&str> = catalog.iter().map(|t| t.key).collect();

    // Verify against plan
    let plan = get_tweak_plan(keys, &catalog_keys, gui);
    if !plan.success {
        let msg = plan
            .message
            .strip_prefix("Catalog error: ")
            .unwrap_or(&plan.message)
            .to_string();
        return Err(TweakError::Catalog(msg));
    }

    let restore_point_note = if !journal.is_dry_run()
        && crate::is_elevated()
        && plan.items.iter().any(|i| i.sensitive)
    {
        Some(
            match crate::restore_point::create_system_restore_point(
                "Win10-Tweak-Tool Pre-Optimization Point",
            ) {
                Ok(outcome) => outcome.message_en().to_string(),
                Err(error) => error.to_string(),
            },
        )
    } else {
        None
    };

    let snapshot_path = journal.start_snapshot(keys)?;
    let mut tx_guard = SnapshotAbortGuard::new(journal);

    let mut results = Vec::with_capacity(keys.len());
    let mut batch_warnings: Vec<String> = journal.moved_untrusted_dir_note().into_iter().collect();
    let mut has_failure = false;
    let mut probe_cache = crate::probe::ProbeCache::new();

    for (idx, key) in keys.iter().enumerate() {
        let def = find_tweak(key)
            .ok_or_else(|| TweakError::Catalog(format!("Unknown tweak: {}", key)))?;

        journal.set_current_key(Some(key.clone()));
        journal.reset_tweak_write_tracking();
        clear_current_tweak_warnings();
        let _warning_guard = TweakWarningScopeGuard;

        match applier(def, journal) {
            Ok(()) => {
                let tweak_warnings = take_current_tweak_warnings();
                let warning_message = if tweak_warnings.is_empty() {
                    None
                } else {
                    batch_warnings.extend(tweak_warnings.iter().cloned());
                    Some(format!(
                        "Applied with warning: {}",
                        tweak_warnings.join("; ")
                    ))
                };

                if !verify_read_back
                    || journal.is_dry_run()
                    || crate::probe::is_action_only_tweak(key)
                {
                    results.push(BatchResultItem {
                        key: key.clone(),
                        status: BatchItemStatus::Applied,
                        success: true,
                        message: warning_message.unwrap_or_else(|| {
                            if journal.is_dry_run() {
                                "Simulated"
                            } else {
                                "Applied without read-back"
                            }
                            .into()
                        }),
                        reversible: def.reversible,
                        verified: false,
                        block_cause: None,
                    });
                } else if crate::probe::is_pure_registry_tweak(key)
                    && journal.completed_only_verified_reg_writes()
                {
                    // Every registry write for this pure-registry tweak already completed
                    // post-write read-back verification inside `reg_set_raw`.
                    results.push(BatchResultItem {
                        key: key.clone(),
                        status: BatchItemStatus::Applied,
                        success: true,
                        message: warning_message.unwrap_or_else(|| "Applied and verified".into()),
                        reversible: def.reversible,
                        verified: true,
                        block_cause: None,
                    });
                } else {
                    probe_cache.invalidate_for_tweak(key);
                    let probe = crate::probe::probe_tweak_with_cache(key, &mut probe_cache);
                    match probe.status {
                        TweakLiveStatus::Active | TweakLiveStatus::ActionOnly => {
                            results.push(BatchResultItem {
                                key: key.clone(),
                                status: BatchItemStatus::Applied,
                                success: true,
                                message: warning_message.unwrap_or_else(|| {
                                    if probe.status == TweakLiveStatus::Active {
                                        "Applied and verified"
                                    } else {
                                        "Applied without read-back"
                                    }
                                    .into()
                                }),
                                reversible: def.reversible,
                                verified: probe.status == TweakLiveStatus::Active,
                                block_cause: None,
                            });
                        }
                        TweakLiveStatus::Blocked => {
                            let cause = probe
                                .block_cause
                                .unwrap_or(WriteBlockCause::InsufficientPrivileges);
                            let detail = probe.detail.unwrap_or_else(|| {
                                format!("Blocked by {}", cause.description_en())
                            });
                            has_failure = true;
                            results.push(BatchResultItem {
                                key: key.clone(),
                                status: BatchItemStatus::Failed,
                                success: false,
                                message: format!("Post-write read-back failed: {detail}"),
                                reversible: def.reversible,
                                verified: false,
                                block_cause: Some(cause),
                            });
                            push_skipped_remaining(&mut results, &keys[idx + 1..]);
                            break;
                        }
                        _ => {
                            let (cause, detail) = crate::probe::classify_probe_mismatch(&probe);
                            has_failure = true;
                            results.push(BatchResultItem {
                                key: key.clone(),
                                status: BatchItemStatus::Failed,
                                success: false,
                                message: format!("Post-write read-back failed: {detail}"),
                                reversible: def.reversible,
                                verified: false,
                                block_cause: Some(cause),
                            });
                            push_skipped_remaining(&mut results, &keys[idx + 1..]);
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                let tweak_warnings = take_current_tweak_warnings();
                batch_warnings.extend(tweak_warnings);
                has_failure = true;
                let block_cause = match &e {
                    TweakError::WriteBlocked { cause, .. } => Some(*cause),
                    TweakError::AccessDenied => Some(WriteBlockCause::InsufficientPrivileges),
                    _ => None,
                };
                results.push(BatchResultItem {
                    key: key.clone(),
                    status: BatchItemStatus::Failed,
                    success: false,
                    message: e.to_string(),
                    reversible: def.reversible,
                    verified: false,
                    block_cause,
                });
                push_skipped_remaining(&mut results, &keys[idx + 1..]);
                break; // Stop batch after failure; durable journal remains available
            }
        }
    }

    journal.set_current_key(None);

    let status = if !has_failure && results.len() == keys.len() {
        "Completed"
    } else {
        "CompletedWithErrors"
    };

    let failed_entry = results
        .iter()
        .enumerate()
        .find(|(_, r)| r.status == BatchItemStatus::Failed);
    let applied_prefix = failed_entry
        .map(|(index, _)| index)
        .unwrap_or(results.len());
    let failed_key = failed_entry.map(|(_, r)| r.key.as_str());
    let (failed_captured, zero_baseline_applied) =
        journal.finish_batch_selection(applied_prefix, failed_key);

    let partial_rollback_key = failed_key.filter(|_| failed_captured).map(str::to_string);

    let notes: Vec<String> = restore_point_note
        .into_iter()
        .chain(batch_warnings.iter().cloned())
        .chain(
            results
                .iter()
                .filter(|r| {
                    r.status == BatchItemStatus::Applied
                        && zero_baseline_applied.iter().any(|k| k == &r.key)
                })
                .map(|r| {
                    if r.reversible {
                        format!("No rollback baseline was captured for: {}", r.key)
                    } else {
                        format!(
                            "Irreversible action applied (no rollback baseline): {}",
                            r.key
                        )
                    }
                }),
        )
        .chain(
            results
                .iter()
                .filter(|r| r.status == BatchItemStatus::Failed)
                .map(|r| r.message.clone()),
        )
        .collect();

    for item in &mut results {
        if item.status == BatchItemStatus::Applied
            && zero_baseline_applied.iter().any(|key| key == &item.key)
        {
            // This execution cannot roll back changes without a matching baseline,
            // even if the catalog ordinarily supports undoing this option.
            item.reversible = false;
        }
    }
    journal.complete_snapshot(status, &notes)?;
    tx_guard.disarm();

    let verified_count = results.iter().filter(|r| r.success && r.verified).count();
    let blocked_count = results
        .iter()
        .filter(|r| !r.success && r.block_cause.is_some())
        .count();

    let is_success = !has_failure && results.len() == keys.len();
    let message = if is_success && journal.is_dry_run() {
        format!("Simulated {} option(s). No changes applied.", results.len())
    } else if is_success {
        let base = format!(
            "Applied {} option(s). Verified {verified_count}. Some changes require a restart.",
            results.len()
        );
        if batch_warnings.is_empty() {
            base
        } else {
            format!("{base}\nWarnings:\n{}", batch_warnings.join("\n"))
        }
    } else {
        let applied = results
            .iter()
            .filter(|r| r.status == BatchItemStatus::Applied)
            .count();
        let failed = results
            .iter()
            .filter(|r| r.status == BatchItemStatus::Failed)
            .count();
        let skipped = results
            .iter()
            .filter(|r| r.status == BatchItemStatus::Skipped)
            .count();
        let failure_details = results
            .iter()
            .filter(|r| r.status == BatchItemStatus::Failed)
            .map(|r| format!("{}: {}", r.key, r.message))
            .collect::<Vec<_>>()
            .join("\n");
        if batch_warnings.is_empty() {
            format!(
                "Applied {}, Failed {}, Skipped {}.\n{}",
                applied, failed, skipped, failure_details
            )
        } else {
            format!(
                "Applied {}, Failed {}, Skipped {}.\n{}\nWarnings:\n{}",
                applied,
                failed,
                skipped,
                failure_details,
                batch_warnings.join("\n")
            )
        }
    };

    Ok(BatchResult {
        success: is_success,
        results,
        snapshot_path: (!journal.is_dry_run()).then_some(snapshot_path),
        partial_rollback_key,
        message,
        title: "Apply".to_string(),
        icon: if is_success {
            "Information".to_string()
        } else {
            "Error".to_string()
        },
        verified_count,
        blocked_count,
    })
}
