//! Structured JSON baseline recording for native `cargo test` performance benchmarks.
//!
//! When the `WIN_TWEAK_BENCH_JSON` environment variable is set to a file path, benchmark
//! tests call [`record_metrics`] to upsert their measured [`BenchmarkMetric`] entries into
//! a single machine-readable [`BenchmarkBaseline`] JSON document. Writes are coordinated
//! across threads and across test binaries via an in-process mutex, a companion lockfile,
//! and atomic temp-file replacement.

use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Environment variable that enables structured JSON baseline output when set to a file path.
pub const BENCH_JSON_ENV: &str = "WIN_TWEAK_BENCH_JSON";

/// Current schema version for [`BenchmarkBaseline`].
pub const BENCH_SCHEMA_VERSION: u32 = 1;

/// Process memory footprint captured via Win32 `GetProcessMemoryInfo`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryReading {
    pub working_set_mb: f64,
    pub peak_working_set_mb: f64,
    pub private_bytes_mb: f64,
    pub peak_private_bytes_mb: f64,
}

/// Single benchmark metric summary recorded in a JSON baseline document.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BenchmarkMetric {
    pub name: String,
    pub suite: String,
    pub unit: String,
    pub sample_count: usize,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
    pub memory: MemoryReading,
}

/// Top-level JSON baseline artifact written when `WIN_TWEAK_BENCH_JSON` is set.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BenchmarkBaseline {
    pub schema_version: u32,
    pub commit_sha: String,
    pub generated_at: String,
    pub metrics: Vec<BenchmarkMetric>,
}

impl BenchmarkMetric {
    /// Builds a [`BenchmarkMetric`] from raw numeric samples (e.g. durations in `ms` or `us`),
    /// computing `p50`, `p95`, and `max` and attaching a fresh process memory reading.
    pub fn from_samples(
        name: impl Into<String>,
        suite: impl Into<String>,
        unit: impl Into<String>,
        samples: &[f64],
    ) -> Self {
        Self::from_samples_with_memory(name, suite, unit, samples, current_process_memory_reading())
    }

    /// Builds a [`BenchmarkMetric`] from raw samples and an explicit [`MemoryReading`].
    pub fn from_samples_with_memory(
        name: impl Into<String>,
        suite: impl Into<String>,
        unit: impl Into<String>,
        samples: &[f64],
        memory: MemoryReading,
    ) -> Self {
        let mut sorted: Vec<f64> = samples.iter().copied().filter(|v| v.is_finite()).collect();
        sorted.sort_by(|a, b| a.total_cmp(b));

        let sample_count = sorted.len();
        let p50 = round_metric(percentile_sorted(&sorted, 50.0));
        let p95 = round_metric(percentile_sorted(&sorted, 95.0));
        let max = round_metric(sorted.last().copied().unwrap_or(0.0));

        Self {
            name: name.into(),
            suite: suite.into(),
            unit: unit.into(),
            sample_count,
            p50,
            p95,
            max,
            memory,
        }
    }
}

fn round_metric(val: f64) -> f64 {
    if !val.is_finite() {
        return 0.0;
    }
    (val * 1000.0).round() / 1000.0
}

/// Computes the nearest-rank percentile (`p` in `0.0..=100.0`) on a pre-sorted slice.
pub fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let clamped = p.clamp(0.0, 100.0);
    let idx = ((clamped / 100.0) * sorted.len() as f64).ceil() as usize;
    let idx = idx.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

/// Captures the current process's working set and private bytes in megabytes.
pub fn current_process_memory_reading() -> MemoryReading {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
        .is_ok()
    };
    if ok {
        const MIB: f64 = 1024.0 * 1024.0;
        MemoryReading {
            working_set_mb: round_metric(counters.WorkingSetSize as f64 / MIB),
            peak_working_set_mb: round_metric(counters.PeakWorkingSetSize as f64 / MIB),
            private_bytes_mb: round_metric(counters.PagefileUsage as f64 / MIB),
            peak_private_bytes_mb: round_metric(counters.PeakPagefileUsage as f64 / MIB),
        }
    } else {
        MemoryReading {
            working_set_mb: 0.0,
            peak_working_set_mb: 0.0,
            private_bytes_mb: 0.0,
            peak_private_bytes_mb: 0.0,
        }
    }
}

/// Resolves the current Git commit SHA (from `GITHUB_SHA` or `git rev-parse HEAD`).
pub fn resolve_commit_sha() -> String {
    static COMMIT_SHA: OnceLock<String> = OnceLock::new();
    COMMIT_SHA
        .get_or_init(|| {
            if let Ok(sha) = std::env::var("GITHUB_SHA") {
                let trimmed = sha.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
            if let Ok(output) = std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
            {
                if output.status.success() {
                    let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
            "unknown".to_string()
        })
        .clone()
}

/// Returns the configured JSON baseline output path if `WIN_TWEAK_BENCH_JSON` is set and non-empty.
pub fn configured_output_path() -> Option<PathBuf> {
    std::env::var_os(BENCH_JSON_ENV).and_then(|v| {
        let s = v.to_string_lossy();
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed))
        }
    })
}

/// Records `metrics` into the JSON baseline file configured by `WIN_TWEAK_BENCH_JSON`.
/// Does nothing when the environment variable is unset or empty.
pub fn record_metrics(metrics: &[BenchmarkMetric]) {
    if metrics.is_empty() {
        return;
    }
    let Some(path) = configured_output_path() else {
        return;
    };
    if let Err(err) = record_metrics_to_path(&path, metrics) {
        panic!(
            "Failed to record benchmark baseline metrics to {}: {}",
            path.display(),
            err
        );
    }
}

struct LockFileGuard {
    path: PathBuf,
}

impl Drop for LockFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_lock_file(target: &Path) -> std::io::Result<LockFileGuard> {
    let lock_path = PathBuf::from(format!("{}.lock", target.display()));
    for _ in 0..200 {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "pid={}", std::process::id());
                return Ok(LockFileGuard { path: lock_path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // Reclaim stale lockfile left behind by an aborted process
                if let Ok(meta) = fs::metadata(&lock_path) {
                    if let Ok(modified) = meta.modified() {
                        if SystemTime::now()
                            .duration_since(modified)
                            .unwrap_or(Duration::ZERO)
                            > Duration::from_secs(30)
                        {
                            let _ = fs::remove_file(&lock_path);
                            continue;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        format!(
            "Timed out waiting for benchmark baseline lockfile {}",
            lock_path.display()
        ),
    ))
}

/// Upserts `metrics` into the JSON baseline file at `path` safely across threads and processes.
pub fn record_metrics_to_path(path: &Path, metrics: &[BenchmarkMetric]) -> std::io::Result<()> {
    static IN_PROCESS_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _in_proc_guard = IN_PROCESS_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let _file_lock = acquire_lock_file(path)?;

    let mut baseline = match fs::read_to_string(path) {
        Ok(raw) if !raw.trim().is_empty() => {
            serde_json::from_str::<BenchmarkBaseline>(&raw).unwrap_or_else(|_| new_empty_baseline())
        }
        _ => new_empty_baseline(),
    };

    baseline.schema_version = BENCH_SCHEMA_VERSION;
    baseline.commit_sha = resolve_commit_sha();
    baseline.generated_at = chrono::Utc::now().to_rfc3339();

    for metric in metrics {
        if let Some(existing) = baseline.metrics.iter_mut().find(|m| m.name == metric.name) {
            *existing = metric.clone();
        } else {
            baseline.metrics.push(metric.clone());
        }
    }
    baseline.metrics.sort_by(|a, b| a.name.cmp(&b.name));

    let payload = serde_json::to_string_pretty(&baseline)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let tmp_path = PathBuf::from(format!(
        "{}.{}.{}.tmp",
        path.display(),
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::write(&tmp_path, format!("{payload}\n"))?;

    let mut last_err = None;
    for _ in 0..5 {
        match fs::rename(&tmp_path, path) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    if let Some(err) = last_err {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

fn new_empty_baseline() -> BenchmarkBaseline {
    BenchmarkBaseline {
        schema_version: BENCH_SCHEMA_VERSION,
        commit_sha: resolve_commit_sha(),
        generated_at: chrono::Utc::now().to_rfc3339(),
        metrics: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_sorted_handles_empty_single_and_multi_sample() {
        assert_eq!(percentile_sorted(&[], 50.0), 0.0);
        assert_eq!(percentile_sorted(&[42.0], 50.0), 42.0);
        assert_eq!(percentile_sorted(&[42.0], 95.0), 42.0);

        let samples: Vec<f64> = (1..=100).map(|i| i as f64).collect();
        assert_eq!(percentile_sorted(&samples, 50.0), 50.0);
        assert_eq!(percentile_sorted(&samples, 95.0), 95.0);
        assert_eq!(percentile_sorted(&samples, 100.0), 100.0);
    }

    #[test]
    fn record_metrics_to_path_merges_and_upserts_valid_json() {
        let tmp = tempfile::tempdir().unwrap();
        let out_path = tmp.path().join("nested").join("baseline.json");

        let mem = MemoryReading {
            working_set_mb: 12.5,
            peak_working_set_mb: 15.0,
            private_bytes_mb: 8.25,
            peak_private_bytes_mb: 10.0,
        };
        let m1 = BenchmarkMetric::from_samples_with_memory(
            "metric_b",
            "core",
            "ms",
            &[10.0, 20.0, 30.0, 40.0],
            mem.clone(),
        );
        record_metrics_to_path(&out_path, &[m1]).unwrap();

        let m2 = BenchmarkMetric::from_samples_with_memory(
            "metric_a",
            "gui",
            "ms",
            &[1.0, 2.0, 3.0],
            mem.clone(),
        );
        let m1_updated = BenchmarkMetric::from_samples_with_memory(
            "metric_b",
            "core",
            "ms",
            &[5.0, 6.0, 7.0],
            mem,
        );
        record_metrics_to_path(&out_path, &[m2, m1_updated]).unwrap();

        let raw = fs::read_to_string(&out_path).unwrap();
        let parsed: BenchmarkBaseline = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.schema_version, BENCH_SCHEMA_VERSION);
        assert!(!parsed.commit_sha.is_empty());
        assert_eq!(parsed.metrics.len(), 2);
        assert_eq!(parsed.metrics[0].name, "metric_a");
        assert_eq!(parsed.metrics[0].suite, "gui");
        assert_eq!(parsed.metrics[1].name, "metric_b");
        assert_eq!(parsed.metrics[1].sample_count, 3);
        assert_eq!(parsed.metrics[1].max, 7.0);
    }
}
