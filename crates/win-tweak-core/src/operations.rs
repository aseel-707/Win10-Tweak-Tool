use crate::catalog::{catalog_slice, find_tweak};
use crate::error::{Result, TweakError};
use crate::journal::Journal;
use crate::plan::get_tweak_plan;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BatchResultItem {
    pub key: String,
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

pub fn invoke_tweak_batch(keys: &[String], gui: bool, journal: &Journal) -> Result<BatchResult> {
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

    for key in keys {
        let def = find_tweak(key)
            .ok_or_else(|| TweakError::Catalog(format!("Unknown tweak: {}", key)))?;

        journal.set_current_key(Some(key.clone()));

        match (def.apply)(journal) {
            Ok(()) => {
                results.push(BatchResultItem {
                    key: key.clone(),
                    success: true,
                    message: "Applied".to_string(),
                    reversible: def.reversible,
                });
            }
            Err(e) => {
                has_failure = true;
                results.push(BatchResultItem {
                    key: key.clone(),
                    success: false,
                    message: e.to_string(),
                    reversible: def.reversible,
                });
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
                .filter(|r| !r.success)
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
        results
            .iter()
            .filter(|r| !r.success)
            .map(|r| format!("{}: {}", r.key, r.message))
            .collect::<Vec<_>>()
            .join("\n")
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
