use crate::error::{Result, TweakError};
use std::sync::OnceLock;

/// Parsed raw output of `bcdedit.exe /enum {current}` that can be shared across probes and audits.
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

/// Outcome of querying `bcdedit.exe /enum {current}` once, shareable across threads.
#[derive(Debug, Clone)]
pub enum BcdSnapshotOutcome {
    Ok(BcdCurrentSnapshot),
    WriteBlocked {
        cause: crate::models::WriteBlockCause,
        detail: String,
    },
    Error(String),
}

/// Thread-safe, lazily populated `bcdedit.exe /enum {current}` snapshot shared across startup workers.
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

/// Executes `bcdedit.exe /enum {current}` once with `CREATE_NO_WINDOW` and classifies errors.
pub fn query_current_bcd_outcome() -> BcdSnapshotOutcome {
    let mut cmd = match crate::system32_command("bcdedit.exe") {
        Ok(c) => c,
        Err(e) => return BcdSnapshotOutcome::Error(e.to_string()),
    };
    let output = match cmd.args(["/enum", "{current}"]).output() {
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
    if !crate::is_valid_bcd_element(name) {
        return Err(TweakError::Safety(format!(
            "Invalid or prohibited BCD element name: '{}'",
            name
        )));
    }
    match outcome {
        BcdSnapshotOutcome::Ok(snap) => Ok(snap.get_value(name)),
        BcdSnapshotOutcome::WriteBlocked { cause, detail } => Err(TweakError::WriteBlocked {
            cause: *cause,
            target: format!("BCD\\{name}"),
            detail: detail.clone(),
        }),
        BcdSnapshotOutcome::Error(msg) => Err(TweakError::Bcd(msg.clone())),
    }
}

/// Strictly read-only query of a BCD element under `{current}` via `bcdedit /enum {current}`.
pub fn query_bcd_value(name: &str) -> Result<Option<String>> {
    if !crate::is_valid_bcd_element(name) {
        return Err(TweakError::Safety(format!(
            "Invalid or prohibited BCD element name: '{}'",
            name
        )));
    }
    let outcome = query_current_bcd_outcome();
    query_bcd_value_from_outcome(&outcome, name)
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
    let output = crate::system32_command("bcdedit.exe")?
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
    let output = crate::system32_command("bcdedit.exe")?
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
    use super::{normalize_bcd_boolean, parse_bcd_enum_value};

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
    fn test_shared_bcd_snapshot_queries_once_across_concurrent_threads() {
        use super::{BcdCurrentSnapshot, BcdSnapshotOutcome, SharedBcdSnapshot};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Barrier};

        let shared = Arc::new(SharedBcdSnapshot::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(2));

        let sample = "identifier {current}\ndisabledynamictick Yes\ntestsigning No\n";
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
        assert_eq!(
            super::query_bcd_value_from_outcome(&res_a, "disabledynamictick").unwrap(),
            Some("Yes".to_string())
        );
        assert_eq!(
            super::query_bcd_value_from_outcome(&res_b, "disabledynamictick").unwrap(),
            Some("Yes".to_string())
        );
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
