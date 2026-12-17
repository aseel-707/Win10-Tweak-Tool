#!/usr/bin/env python3
"""Compare current Windows CI performance benchmark results against a baseline JSON.

Emits GitHub Actions `::warning::` annotations when a metric regresses beyond a
runner-variability-aware threshold (both relative % and absolute minimum floor)
without failing CI by default.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path
from typing import Any

# Runner-variability-aware thresholds per unit:
# A warning is emitted only when BOTH relative increase AND absolute delta exceed these floors.
THRESHOLDS: dict[str, tuple[float, float]] = {
    "ms": (0.25, 2.0),        # >= +25% AND >= +2.0 ms
    "mb": (0.20, 5.0),        # >= +20% AND >= +5.0 MB
    "percent": (0.25, 2.0),   # >= +25% AND >= +2.0 percentage points
    "count": (0.20, 5.0),     # >= +20% AND >= +5 handles/threads
}


def load_json(path: Path) -> dict[str, Any]:
    with path.open("r", encoding="utf-8") as fh:
        data = json.load(fh)
    if not isinstance(data, dict):
        raise ValueError(f"Expected JSON object in {path}")
    return data


def index_metrics(payload: dict[str, Any]) -> dict[str, dict[str, Any]]:
    metrics = payload.get("metrics", [])
    if not isinstance(metrics, list):
        return {}
    indexed: dict[str, dict[str, Any]] = {}
    for item in metrics:
        if isinstance(item, dict) and isinstance(item.get("id"), str):
            indexed[item["id"]] = item
    return indexed


def format_delta(base_val: float, curr_val: float) -> tuple[float, float | None, str]:
    abs_delta = curr_val - base_val
    if base_val > 0.0:
        rel_delta = abs_delta / base_val
        sign = "+" if abs_delta >= 0 else ""
        return abs_delta, rel_delta, f"{sign}{abs_delta:.4f} ({sign}{rel_delta * 100.0:.1f}%)"
    sign = "+" if abs_delta >= 0 else ""
    return abs_delta, None, f"{sign}{abs_delta:.4f} (n/a%)"


def is_regression(unit: str, base_val: float, curr_val: float) -> bool:
    rel_floor, abs_floor = THRESHOLDS.get(unit, (0.25, 2.0))
    abs_delta = curr_val - base_val
    if abs_delta < abs_floor:
        return False
    if base_val <= 0.0:
        return abs_delta >= abs_floor
    return (abs_delta / base_val) >= rel_floor


def compare(
    current: dict[str, Any],
    baseline: dict[str, Any] | None,
    baseline_path: Path,
) -> tuple[str, list[str]]:
    lines: list[str] = ["### Baseline Comparison", ""]
    warnings: list[str] = []

    if baseline is None:
        lines.append(
            f"_No baseline file found at `{baseline_path}`. "
            "Skipping regression comparison; upload `perf-results.json` as the initial baseline when ready._"
        )
        lines.append("")
        return "\n".join(lines), warnings

    baseline_status = baseline.get("baseline_status", "active")
    base_metrics = index_metrics(baseline)
    curr_metrics = index_metrics(current)

    if baseline_status == "template" or not base_metrics:
        lines.append(
            f"_Baseline file `{baseline_path}` is currently a template with no active reference values. "
            "No regression warnings were evaluated. Copy a representative `perf-results.json` artifact "
            "into `benchmarks/perf-baseline.json` (with `baseline_status: \"active\"`) to enable comparisons._"
        )
        lines.append("")
        return "\n".join(lines), warnings

    lines.append(
        "| Metric | Unit | Baseline Median | Current Median | Delta | P95 (Base -> Curr) | Status |"
    )
    lines.append("| --- | --- | ---: | ---: | ---: | ---: | --- |")

    compared = 0
    for metric_id, curr in curr_metrics.items():
        if curr.get("status") != "measured":
            continue
        base = base_metrics.get(metric_id)
        if not base or base.get("status") != "measured":
            continue
        curr_stats = curr.get("stats")
        base_stats = base.get("stats")
        if not isinstance(curr_stats, dict) or not isinstance(base_stats, dict):
            continue

        unit = str(curr.get("unit", ""))
        base_med = float(base_stats["median"])
        curr_med = float(curr_stats["median"])
        base_p95 = float(base_stats.get("p95", base_med))
        curr_p95 = float(curr_stats.get("p95", curr_med))

        _, _, delta_str = format_delta(base_med, curr_med)
        regressed = is_regression(unit, base_med, curr_med)
        status_label = "WARNING (regression)" if regressed else "OK"
        compared += 1

        lines.append(
            f"| `{metric_id}` | {unit} | {base_med:.4f} | {curr_med:.4f} | {delta_str} | "
            f"{base_p95:.4f} -> {curr_p95:.4f} | {status_label} |"
        )

        if regressed:
            rel_floor, abs_floor = THRESHOLDS.get(unit, (0.25, 2.0))
            msg = (
                f"::warning title=Performance Regression ({metric_id})::"
                f"{metric_id} median regressed from {base_med:.4f} {unit} to {curr_med:.4f} {unit} "
                f"({delta_str}; threshold >= +{rel_floor * 100:.0f}% and >= +{abs_floor} {unit}). "
                "Investigate if reproducible across runs."
            )
            warnings.append(msg)

    if compared == 0:
        lines.append(
            "| _(no overlapping measured metrics)_ | - | - | - | - | - | Skipped |"
        )

    lines.append("")
    lines.append(
        f"_Compared {compared} overlapping metric(s); {len(warnings)} regression warning(s) emitted._"
    )
    lines.append("")
    return "\n".join(lines), warnings


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--current", required=True, help="Path to current perf-results.json")
    parser.add_argument("--baseline", required=True, help="Path to baseline JSON file")
    parser.add_argument("--summary-out", help="Optional path to write Markdown comparison table")
    parser.add_argument(
        "--strict",
        action="store_true",
        help="Exit non-zero if any regression warnings are emitted (disabled by default for CI).",
    )
    args = parser.parse_args()

    current_path = Path(args.current)
    baseline_path = Path(args.baseline)

    current_data = load_json(current_path)
    baseline_data = load_json(baseline_path) if baseline_path.exists() else None

    markdown, warnings = compare(current_data, baseline_data, baseline_path)

    for warning in warnings:
        print(warning)

    print(markdown)

    if args.summary_out:
        out_path = Path(args.summary_out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(markdown, encoding="utf-8")

    step_summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if step_summary:
        with open(step_summary, "a", encoding="utf-8") as fh:
            fh.write("\n" + markdown + "\n")

    if args.strict and warnings:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
