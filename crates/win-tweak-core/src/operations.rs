use crate::catalog::{catalog_slice, find_tweak};
use crate::error::{Result, TweakError};
use crate::journal::Journal;
use crate::plan::get_tweak_plan;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
            .filter(|r| r.status == BatchItemStatus::Applied && r.reversible)
            .map(|r| r.key.clone())
            .collect()
    }
}

pub fn invoke_tweak_batch(keys: &[String], gui: bool, journal: &Journal) -> Result<BatchResult> {
    invoke_tweak_batch_with_applier(keys, gui, journal, |def, j| (def.apply)(j))
}

pub fn invoke_tweak_batch_with_applier<F>(
    keys: &[String],
    gui: bool,
    journal: &Journal,
    mut applier: F,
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

    let snapshot_path = journal.start_snapshot(keys)?;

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

    let mut results = Vec::with_capacity(keys.len());
    let mut has_failure = false;

    for (idx, key) in keys.iter().enumerate() {
        let def = find_tweak(key)
            .ok_or_else(|| TweakError::Catalog(format!("Unknown tweak: {}", key)))?;

        journal.set_current_key(Some(key.clone()));

        match applier(def, journal) {
            Ok(()) => {
                results.push(BatchResultItem {
                    key: key.clone(),
                    status: BatchItemStatus::Applied,
                    success: true,
                    message: "Applied".to_string(),
                    reversible: def.reversible,
                });
            }
            Err(e) => {
                has_failure = true;
                results.push(BatchResultItem {
                    key: key.clone(),
                    status: BatchItemStatus::Failed,
                    success: false,
                    message: e.to_string(),
                    reversible: def.reversible,
                });
                for remaining_key in &keys[idx + 1..] {
                    let remaining_reversible = find_tweak(remaining_key)
                        .map(|d| d.reversible)
                        .unwrap_or(false);
                    results.push(BatchResultItem {
                        key: remaining_key.clone(),
                        status: BatchItemStatus::Skipped,
                        success: false,
                        message: "Skipped after earlier failure".to_string(),
                        reversible: remaining_reversible,
                    });
                }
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

    let notes: Vec<String> = restore_point_note
        .into_iter()
        .chain(
            results
                .iter()
                .filter(|r| r.status == BatchItemStatus::Failed)
                .map(|r| r.message.clone()),
        )
        .collect();

    journal.complete_snapshot(status, &notes)?;

    let is_success = !has_failure && results.len() == keys.len();
    let message = if is_success {
        format!(
            "Applied {} option(s). Some changes require a restart.",
            results.len()
        )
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
        format!(
            "Applied {}, Failed {}, Skipped {}.\n{}",
            applied, failed, skipped, failure_details
        )
    };

    Ok(BatchResult {
        success: is_success,
        results,
        snapshot_path: Some(snapshot_path),
        message,
        title: "Apply".to_string(),
        icon: if is_success {
            "Information".to_string()
        } else {
            "Error".to_string()
        },
    })
}
