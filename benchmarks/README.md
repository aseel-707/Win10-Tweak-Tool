# Windows CI Performance Benchmarks

This directory stores the baseline reference (`perf-baseline.json`) used by the `perf-benchmarks` job in `.github/workflows/ci.yml`.

## Running Locally on Windows

Build the release binary first, then run the orchestration script:

```powershell
cargo build --release --locked -p win-tweak-tool
powershell -ExecutionPolicy Bypass -File scripts\run-perf-benchmarks.ps1 `
    -OutputJson perf-results.json `
    -OutputSummary perf-summary.md
```

To compare against the repository baseline:

```powershell
python scripts\compare-perf-baseline.py `
    --current perf-results.json `
    --baseline benchmarks\perf-baseline.json `
    --summary-out perf-comparison.md
```

## Updating the Baseline

1. Download the `perf-benchmarks-windows` artifact (`perf-results.json`) from a clean `main` workflow run on `windows-latest`.
2. Copy `perf-results.json` to `benchmarks/perf-baseline.json` and ensure `"baseline_status": "active"` is set at the top level.
3. Commit the updated baseline in a pull request.

## Measurement Taxonomy

Every metric in `perf-results.json` records:
- `measurement_kind`:
  - `actual_app`: launching the compiled release `win-tweak-tool.exe` executable.
  - `synthetic_harness`: isolated release test harness (e.g., headless `egui::Context` backed by an isolated temporary restore journal directory that never reads or creates the normal backup store, isolated temporary journal directory + disposable startup file-move fixture, read-only daemon cycle).
- `cold_warm`: `cold`, `warm`, or `steady`.
- `status`: `measured` (with `sample_count`, `median`, `p95`, `min`, `max`, `mean`) or `unavailable` (with an explicit `reason`, e.g., windowed GPU swapchain metrics on headless `windows-latest` runners).

## Regression Thresholds & Compatibility Checks

Before comparing metrics against an active baseline, `scripts/compare-perf-baseline.py` verifies environment compatibility (`build_profile`, `target_triple`, `runner_os`, `runner_arch`, `cpu_model`, `physical_cores`, `logical_cores`, and `total_ram_mb`) as well as per-metric compatibility (`unit`, `measurement_kind`, and `cold_warm`). Incompatible comparisons are skipped with a visible reason in the Markdown summary and emit zero false regression warnings.

For compatible metrics, `scripts/compare-perf-baseline.py` emits non-blocking GitHub Actions `::warning::` annotations only when **both** the relative increase and an absolute floor are exceeded (to tolerate normal GitHub-hosted runner jitter):
- Latency (`ms`): `>= +25%` **and** `>= +2.0 ms`
- Memory (`mb`): `>= +20%` **and** `>= +5.0 MB`
- CPU (`percent`): `>= +25%` **and** `>= +2.0` percentage points
- Handles / Threads (`count`): `>= +20%` **and** `>= +5`
