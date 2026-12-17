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


def _normalize_text(value: Any) -> str:
    if not isinstance(value, str):
        return ""
    return " ".join(value.split())


def _parse_positive_int(value: Any) -> int | None:
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        return value if value > 0 else None
    if isinstance(value, float) and value.is_integer() and value > 0:
        return int(value)
    return None


def check_environment_compatibility(
    current: dict[str, Any],
    baseline: dict[str, Any],
) -> list[str]:
    """Return a list of incompatibility reasons between baseline and current environments."""
    base_env = baseline.get("environment")
    curr_env = current.get("environment")
    if not isinstance(base_env, dict) or not isinstance(curr_env, dict):
        return [
            "missing `environment` metadata in baseline or current results "
            "(cannot verify build profile, target, or runner hardware)"
        ]

    reasons: list[str] = []

    # Required string identifiers: build profile, target triple, and CPU model
    for field in ("build_profile", "target_triple", "cpu_model"):
        base_val = _normalize_text(base_env.get(field))
        curr_val = _normalize_text(curr_env.get(field))
        if not base_val or not curr_val:
            reasons.append(
                f"`{field}` missing (baseline={base_val or '<missing>'!r}, "
                f"current={curr_val or '<missing>'!r})"
            )
        elif base_val.lower() != curr_val.lower():
            reasons.append(
                f"`{field}` mismatch (baseline={base_val!r}, current={curr_val!r})"
            )

    # Runner OS / architecture when provided on either side
    for field in ("runner_os", "runner_arch"):
        base_val = _normalize_text(base_env.get(field))
        curr_val = _normalize_text(curr_env.get(field))
        if (base_val or curr_val) and base_val.lower() != curr_val.lower():
            reasons.append(
                f"`{field}` mismatch (baseline={base_val or '<missing>'!r}, "
                f"current={curr_val or '<missing>'!r})"
            )

    # Logical cores (required positive integer)
    base_logical = _parse_positive_int(base_env.get("logical_cores"))
    curr_logical = _parse_positive_int(curr_env.get("logical_cores"))
    if base_logical is None or curr_logical is None:
        reasons.append(
            f"`logical_cores` missing or invalid (baseline={base_env.get('logical_cores')!r}, "
            f"current={curr_env.get('logical_cores')!r})"
        )
    elif base_logical != curr_logical:
        reasons.append(
            f"`logical_cores` mismatch (baseline={base_logical}, current={curr_logical})"
        )

    # Physical cores (when populated on either side)
    base_phys = _parse_positive_int(base_env.get("physical_cores"))
    curr_phys = _parse_positive_int(curr_env.get("physical_cores"))
    if (base_phys is not None or curr_phys is not None) and base_phys != curr_phys:
        reasons.append(
            f"`physical_cores` mismatch (baseline={base_phys}, current={curr_phys})"
        )

    # Total RAM MB (allow small <=5% / <=64 MB firmware rounding variance on identical VM SKUs)
    base_ram = _parse_positive_int(base_env.get("total_ram_mb"))
    curr_ram = _parse_positive_int(curr_env.get("total_ram_mb"))
    if base_ram is None or curr_ram is None:
        if base_ram is not None or curr_ram is not None:
            reasons.append(
                f"`total_ram_mb` mismatch (baseline={base_ram}, current={curr_ram})"
            )
    else:
        ram_tolerance = max(64.0, base_ram * 0.05)
        if abs(curr_ram - base_ram) > ram_tolerance:
            reasons.append(
                f"`total_ram_mb` mismatch (baseline={base_ram} MB, current={curr_ram} MB)"
            )

    return reasons


def check_metric_compatibility(
    base: dict[str, Any],
    curr: dict[str, Any],
) -> str | None:
    """Return a skip reason if baseline and current metrics are incompatible, else None."""
    base_unit = _normalize_text(base.get("unit"))
    curr_unit = _normalize_text(curr.get("unit"))
    if not base_unit or not curr_unit:
        return (
            f"missing unit metadata (baseline={base_unit or '<missing>'!r}, "
            f"current={curr_unit or '<missing>'!r})"
        )
    if base_unit.lower() != curr_unit.lower():
        return f"unit mismatch (baseline '{base_unit}' != current '{curr_unit}')"

    for field in ("measurement_kind", "cold_warm"):
        base_val = _normalize_text(base.get(field))
        curr_val = _normalize_text(curr.get(field))
        if base_val and curr_val and base_val.lower() != curr_val.lower():
            return f"{field} mismatch (baseline '{base_val}' != current '{curr_val}')"

    return None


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

    env_mismatches = check_environment_compatibility(current, baseline)
    if env_mismatches:
        lines.append(
            "**Comparison skipped (incompatible environment):** Baseline and current benchmark runs "
            "differ in build configuration or runner hardware, so no regression warnings were evaluated."
        )
        lines.append("")
        for reason in env_mismatches:
            lines.append(f"- {reason}")
        lines.append("")
        lines.append(
            "_Compared 0 metric(s); skipped entire comparison due to incompatible environment; "
            "0 regression warning(s) emitted._"
        )
        lines.append("")
        return "\n".join(lines), warnings

    lines.append(
        "| Metric | Unit | Baseline Median | Current Median | Delta | P95 (Base -> Curr) | Status |"
    )
    lines.append("| --- | --- | ---: | ---: | ---: | ---: | --- |")

    compared = 0
    skipped_incompatible = 0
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

        incompat_reason = check_metric_compatibility(base, curr)
        if incompat_reason is not None:
            skipped_incompatible += 1
            base_u = _normalize_text(base.get("unit")) or "?"
            curr_u = _normalize_text(curr.get("unit")) or "?"
            unit_cell = curr_u if base_u.lower() == curr_u.lower() else f"{base_u} vs {curr_u}"
            lines.append(
                f"| `{metric_id}` | {unit_cell} | - | - | - | - | Skipped ({incompat_reason}) |"
            )
            continue

        unit = _normalize_text(curr.get("unit"))
        base_med = float(base_stats["median"])
        curr_med = float(curr_stats["median"])
        base_p95 = float(base_stats.get("p95", base_med))
        curr_p95 = float(curr_stats.get("p95", curr_med))

        _, _, delta_str = format_delta(base_med, curr_med)
        regressed = is_regression(unit.lower(), base_med, curr_med)
        status_label = "WARNING (regression)" if regressed else "OK"
        compared += 1

        lines.append(
            f"| `{metric_id}` | {unit} | {base_med:.4f} | {curr_med:.4f} | {delta_str} | "
            f"{base_p95:.4f} -> {curr_p95:.4f} | {status_label} |"
        )

        if regressed:
            rel_floor, abs_floor = THRESHOLDS.get(unit.lower(), (0.25, 2.0))
            msg = (
                f"::warning title=Performance Regression ({metric_id})::"
                f"{metric_id} median regressed from {base_med:.4f} {unit} to {curr_med:.4f} {unit} "
                f"({delta_str}; threshold >= +{rel_floor * 100:.0f}% and >= +{abs_floor} {unit}). "
                "Investigate if reproducible across runs."
            )
            warnings.append(msg)

    if compared == 0 and skipped_incompatible == 0:
        lines.append(
            "| _(no overlapping measured metrics)_ | - | - | - | - | - | Skipped |"
        )

    lines.append("")
    lines.append(
        f"_Compared {compared} overlapping metric(s); skipped {skipped_incompatible} incompatible "
        f"metric(s); {len(warnings)} regression warning(s) emitted._"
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
