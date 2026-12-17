#!/usr/bin/env python3
"""Fixture tests for scripts/compare-perf-baseline.py."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

SCRIPT_PATH = Path(__file__).resolve().parent / "compare-perf-baseline.py"


def _load_module():
    spec = importlib.util.spec_from_file_location("compare_perf_baseline", SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


cmp_mod = _load_module()


def _base_env(**overrides: Any) -> dict[str, Any]:
    env: dict[str, Any] = {
        "os": "Microsoft Windows Server 2022 Datacenter (10.0.20348, Build 20348)",
        "os_build": "20348",
        "cpu_model": "AMD EPYC 7763 64-Core Processor",
        "physical_cores": 2,
        "logical_cores": 4,
        "total_ram_mb": 16384,
        "rust_version": "rustc 1.89.0 (29483883e 2025-08-04)",
        "target_triple": "x86_64-pc-windows-msvc",
        "build_profile": "release",
        "runner_os": "Windows",
        "runner_arch": "X64",
    }
    env.update(overrides)
    return env


def _metric(
    metric_id: str,
    median: float,
    *,
    p95: float | None = None,
    unit: str = "ms",
    measurement_kind: str = "synthetic_harness",
    cold_warm: str = "warm",
    status: str = "measured",
) -> dict[str, Any]:
    record: dict[str, Any] = {
        "id": metric_id,
        "category": "engine",
        "name": metric_id,
        "unit": unit,
        "measurement_kind": measurement_kind,
        "cold_warm": cold_warm,
        "status": status,
    }
    if status == "measured":
        p95_val = median if p95 is None else p95
        record["stats"] = {
            "sample_count": 10,
            "median": median,
            "p95": p95_val,
            "min": median,
            "max": p95_val,
            "mean": median,
        }
    return record


def _payload(
    metrics: list[dict[str, Any]],
    *,
    environment: dict[str, Any] | None = None,
    baseline_status: str | None = None,
) -> dict[str, Any]:
    data: dict[str, Any] = {
        "schema_version": 1,
        "generated_at_utc": "2026-12-17T00:00:00Z",
        "environment": environment,
        "metrics": metrics,
    }
    if baseline_status is not None:
        data["baseline_status"] = baseline_status
    return data


class ComparePerfBaselineTests(unittest.TestCase):
    def test_comparable_regression_emits_warning_and_stays_non_blocking(self) -> None:
        baseline = _payload(
            [
                _metric("app_warm_startup_cli_check_ms", 20.0, p95=24.0, unit="ms"),
                _metric("core_idle_ram_working_set_mb", 30.0, p95=31.0, unit="mb"),
            ],
            environment=_base_env(),
            baseline_status="active",
        )
        current = _payload(
            [
                # +50% and +10.0 ms -> exceeds (+25%, +2.0 ms) threshold
                _metric("app_warm_startup_cli_check_ms", 30.0, p95=36.0, unit="ms"),
                # +3.3% and +1.0 MB -> within jitter floor
                _metric("core_idle_ram_working_set_mb", 31.0, p95=32.0, unit="mb"),
            ],
            environment=_base_env(),
        )

        with tempfile.TemporaryDirectory() as tmpdir:
            tmp = Path(tmpdir)
            base_path = tmp / "baseline.json"
            curr_path = tmp / "current.json"
            summary_path = tmp / "comparison.md"
            base_path.write_text(json.dumps(baseline), encoding="utf-8")
            curr_path.write_text(json.dumps(current), encoding="utf-8")

            proc = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT_PATH),
                    "--current",
                    str(curr_path),
                    "--baseline",
                    str(base_path),
                    "--summary-out",
                    str(summary_path),
                ],
                capture_output=True,
                text=True,
                check=False,
            )

            self.assertEqual(proc.returncode, 0, "default mode must remain non-blocking")
            self.assertIn(
                "::warning title=Performance Regression (app_warm_startup_cli_check_ms)::",
                proc.stdout,
            )
            self.assertNotIn("core_idle_ram_working_set_mb)::", proc.stdout)

            summary = summary_path.read_text(encoding="utf-8")
            self.assertIn("WARNING (regression)", summary)
            self.assertIn("| `core_idle_ram_working_set_mb` | mb | 30.0000 | 31.0000 |", summary)
            self.assertIn("Compared 2 overlapping metric(s); skipped 0 incompatible metric(s); 1 regression warning(s)", summary)

            # Verify --strict exits non-zero on the same comparable regression
            strict_proc = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT_PATH),
                    "--current",
                    str(curr_path),
                    "--baseline",
                    str(base_path),
                    "--strict",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(strict_proc.returncode, 1)

    def test_mismatched_units_are_skipped_with_visible_reason(self) -> None:
        baseline = _payload(
            [
                _metric("snapshot_creation_ms", 10.0, unit="ms"),
                _metric("daemon_cycle_ms", 10.0, unit="ms"),
            ],
            environment=_base_env(),
            baseline_status="active",
        )
        current = _payload(
            [
                # Would look like a huge regression numerically, but unit changed ms -> us
                _metric("snapshot_creation_ms", 10000.0, unit="us"),
                # Compatible metric still compared normally
                _metric("daemon_cycle_ms", 10.5, unit="ms"),
            ],
            environment=_base_env(),
        )

        markdown, warnings = cmp_mod.compare(current, baseline, Path("baseline.json"))
        self.assertEqual(warnings, [])
        self.assertIn("Skipped (unit mismatch (baseline 'ms' != current 'us'))", markdown)
        self.assertIn("| `daemon_cycle_ms` | ms | 10.0000 | 10.5000 |", markdown)
        self.assertIn(
            "Compared 1 overlapping metric(s); skipped 1 incompatible metric(s); 0 regression warning(s)",
            markdown,
        )

    def test_mismatched_measurement_kind_and_cold_warm_are_skipped(self) -> None:
        baseline = _payload(
            [
                _metric("startup_ms", 10.0, unit="ms", measurement_kind="actual_app", cold_warm="cold"),
                _metric("frame_ms", 5.0, unit="ms", measurement_kind="synthetic_harness", cold_warm="warm"),
            ],
            environment=_base_env(),
            baseline_status="active",
        )
        current = _payload(
            [
                _metric("startup_ms", 99.0, unit="ms", measurement_kind="synthetic_harness", cold_warm="cold"),
                _metric("frame_ms", 99.0, unit="ms", measurement_kind="synthetic_harness", cold_warm="cold"),
            ],
            environment=_base_env(),
        )

        markdown, warnings = cmp_mod.compare(current, baseline, Path("baseline.json"))
        self.assertEqual(warnings, [])
        self.assertIn("measurement_kind mismatch", markdown)
        self.assertIn("cold_warm mismatch", markdown)
        self.assertIn("skipped 2 incompatible metric(s)", markdown)

    def test_mismatched_build_profile_skips_comparison_with_visible_reason(self) -> None:
        baseline = _payload(
            [_metric("daemon_cycle_ms", 10.0, unit="ms")],
            environment=_base_env(build_profile="release"),
            baseline_status="active",
        )
        current = _payload(
            [_metric("daemon_cycle_ms", 80.0, unit="ms")],
            environment=_base_env(build_profile="debug"),
        )

        markdown, warnings = cmp_mod.compare(current, baseline, Path("baseline.json"))
        self.assertEqual(warnings, [])
        self.assertIn("Comparison skipped (incompatible environment)", markdown)
        self.assertIn("`build_profile` mismatch", markdown)

    def test_mismatched_target_triple_skips_comparison_with_visible_reason(self) -> None:
        baseline = _payload(
            [_metric("daemon_cycle_ms", 10.0, unit="ms")],
            environment=_base_env(target_triple="x86_64-pc-windows-msvc"),
            baseline_status="active",
        )
        current = _payload(
            [_metric("daemon_cycle_ms", 80.0, unit="ms")],
            environment=_base_env(target_triple="aarch64-pc-windows-msvc"),
        )

        markdown, warnings = cmp_mod.compare(current, baseline, Path("baseline.json"))
        self.assertEqual(warnings, [])
        self.assertIn("Comparison skipped (incompatible environment)", markdown)
        self.assertIn("`target_triple` mismatch", markdown)

    def test_mismatched_runner_hardware_skips_comparison_with_visible_reason(self) -> None:
        baseline = _payload(
            [_metric("daemon_cycle_ms", 10.0, unit="ms")],
            environment=_base_env(
                cpu_model="AMD EPYC 7763 64-Core Processor",
                physical_cores=2,
                logical_cores=4,
                total_ram_mb=16384,
            ),
            baseline_status="active",
        )
        current = _payload(
            [_metric("daemon_cycle_ms", 80.0, unit="ms")],
            environment=_base_env(
                cpu_model="Intel(R) Xeon(R) Platinum 8370C CPU @ 2.80GHz",
                physical_cores=4,
                logical_cores=8,
                total_ram_mb=32768,
            ),
        )

        markdown, warnings = cmp_mod.compare(current, baseline, Path("baseline.json"))
        self.assertEqual(warnings, [])
        self.assertIn("Comparison skipped (incompatible environment)", markdown)
        self.assertIn("`cpu_model` mismatch", markdown)
        self.assertIn("`logical_cores` mismatch", markdown)
        self.assertIn("`physical_cores` mismatch", markdown)
        self.assertIn("`total_ram_mb` mismatch", markdown)

    def test_missing_environment_metadata_skips_comparison(self) -> None:
        baseline = _payload(
            [_metric("daemon_cycle_ms", 10.0, unit="ms")],
            environment=None,
            baseline_status="active",
        )
        current = _payload(
            [_metric("daemon_cycle_ms", 80.0, unit="ms")],
            environment=_base_env(),
        )

        markdown, warnings = cmp_mod.compare(current, baseline, Path("baseline.json"))
        self.assertEqual(warnings, [])
        self.assertIn("Comparison skipped (incompatible environment)", markdown)
        self.assertIn("missing `environment` metadata", markdown)

    def test_template_and_missing_baseline_skip_gracefully(self) -> None:
        current = _payload(
            [_metric("daemon_cycle_ms", 10.0, unit="ms")],
            environment=_base_env(),
        )
        template_baseline = _payload([], environment=None, baseline_status="template")

        md_template, warn_template = cmp_mod.compare(
            current, template_baseline, Path("benchmarks/perf-baseline.json")
        )
        self.assertEqual(warn_template, [])
        self.assertIn("currently a template", md_template)

        md_missing, warn_missing = cmp_mod.compare(
            current, None, Path("benchmarks/missing.json")
        )
        self.assertEqual(warn_missing, [])
        self.assertIn("No baseline file found", md_missing)


if __name__ == "__main__":
    unittest.main()
