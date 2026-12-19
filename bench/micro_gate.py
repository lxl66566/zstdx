#!/usr/bin/env python3
"""Delta gate over tourbillon run documents of the micro bench suite.

`cargo bench -p zstdx-bench --bench micro -- --json <path>` writes one run
document per suite run. The pair ratios of the `small`, `enc` and `dec`
cells in it are the suite's verdicts, and their reproducibility is per
cell: `pct` moves by a fraction of a point on some cells and by several
points on the placement-sensitive ones. A baseline therefore stores, per
cell id, the ratio measured over several runs plus the width those runs
spread over, and the gate compares a fresh run against that width.

A baseline is a statement about one binary: the layout of both arms is
fixed at link time, so the ratios of two distinct binaries are not
comparable, and a baseline captured on another host or another
fingerprint is refused instead of silently compared. Re-capture after
every landing.

This is a JSON-only gate: it reads run documents written by
`cargo bench ... -- --json <path>` and never starts, locks or times a
bench. Tourbillon 0.4.1's `--compare`/`--compare-bin` compares solo
bench rows only, not `ab` pair rows, so pair-ratio movement stays on this
baseline gate while build-to-build timing A/B uses the native compare
flow (see docs/src/dev/bench/tourbillon.md).

Usage:
  micro_gate.py record --out baseline.json run1.json run2.json [run3.json ...]
  micro_gate.py gate --baseline baseline.json run.json
  micro_gate.py summary run.json [run2.json ...]

`record` needs at least two runs of the same binary. `gate` exits 0 when
every cell stayed inside its tolerance, 1 on movement, and 2 when the
baseline does not describe this run.
"""

import argparse
import json
import statistics
import sys
from datetime import datetime, timezone

SCHEMA_VERSION = 1
BASELINE_VERSION = 1
# Floor of a cell's tolerance: the harness's own noise band. A width below
# it is capture noise, and nothing finer than the band is a verdict.
WIDTH_FLOOR_PCT = 1.0


def die(msg, code=2):
    print(f"micro_gate: {msg}", file=sys.stderr)
    raise SystemExit(code)


def load_run(path):
    try:
        with open(path, encoding="utf-8") as f:
            doc = json.load(f)
    except (OSError, json.JSONDecodeError) as e:
        die(f"cannot read run document {path}: {e}")
    if doc.get("schema_version") != SCHEMA_VERSION:
        die(f"{path}: schema_version {doc.get('schema_version')} != {SCHEMA_VERSION}")
    if "ab" not in doc:
        die(f"{path}: not a tourbillon run document (no `ab` records)")
    return doc


def cells_of(doc):
    return {row["id"]: row for row in doc["ab"]}


def run_identity(doc):
    return {
        "host": doc.get("host"),
        "fingerprint": doc.get("fingerprint"),
        "harness_version": doc.get("harness_version"),
    }


def verdict_bucket(row):
    """One bucket per row for the summary counts: the verdict plus, for an
    inconclusive row, its stop reason."""
    verdict = row.get("verdict", "unknown")
    if verdict == "inconclusive":
        reason = row.get("inconclusive_reason") or "unknown"
        return f"inconclusive ({reason})"
    if row.get("confirmation", {}).get("status") == "skipped-for-cost":
        return f"{verdict} (confirm skipped)"
    return verdict


def cmd_record(args):
    runs = [load_run(path) for path in args.runs]
    if len(runs) < 2:
        die("record needs at least two runs of the same binary")
    ident = run_identity(runs[0])
    for path, run in zip(args.runs[1:], runs[1:]):
        if run_identity(run) != ident:
            die(
                f"{path}: identity {run_identity(run)} != {ident} of {args.runs[0]}; "
                "a baseline needs repeated runs of one binary"
            )
    cells = [cells_of(run) for run in runs]
    ids = set(cells[0])
    for path, cell in zip(args.runs[1:], cells[1:]):
        if set(cell) != ids:
            missing = sorted(ids - set(cell))
            added = sorted(set(cell) - ids)
            die(f"{path}: cell set differs; missing {missing}, added {added}")
    baseline = {
        "baseline_version": BASELINE_VERSION,
        "captured_at": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        **ident,
        "runs": len(runs),
        "cells": {},
    }
    for cell_id in sorted(ids):
        pcts = [cell[cell_id]["pct"] for cell in cells]
        baseline["cells"][cell_id] = {
            "pct": statistics.median(pcts),
            "width": max(pcts) - min(pcts),
            "pcts": pcts,
            "pairs": [cell[cell_id]["pairs"] for cell in cells],
            "verdicts": [cell[cell_id]["verdict"] for cell in cells],
        }
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(baseline, f, indent=1, sort_keys=True)
        f.write("\n")
    print(
        f"recorded {len(ids)} cells from {len(runs)} runs "
        f"(fingerprint {ident['fingerprint']}) into {args.out}"
    )
    widest = sorted(baseline["cells"].items(), key=lambda kv: -kv[1]["width"])[:5]
    print(f"{'cell':22} {'pct':>9} {'width':>7}  verdicts")
    for cell_id, cell in widest:
        print(
            f"{cell_id:22} {cell['pct']:9.2f} {cell['width']:7.2f}  "
            + ",".join(cell["verdicts"])
        )
    print("(the five widest cells of the capture)")


def cmd_gate(args):
    with open(args.baseline, encoding="utf-8") as f:
        try:
            baseline = json.load(f)
        except json.JSONDecodeError as e:
            die(f"cannot parse baseline {args.baseline}: {e}")
    if baseline.get("baseline_version") != BASELINE_VERSION:
        die(
            f"baseline_version {baseline.get('baseline_version')} != "
            f"{BASELINE_VERSION}; re-capture"
        )
    run = load_run(args.run)
    ident = run_identity(run)
    for key in ("host", "fingerprint", "harness_version"):
        if baseline.get(key) != ident.get(key):
            die(
                f"baseline was captured on {key} {baseline.get(key)!r}, this run has "
                f"{ident.get(key)!r}; re-capture with `record` on this binary"
            )
    base_cells = baseline["cells"]
    run_cells = cells_of(run)
    missing = sorted(set(base_cells) - set(run_cells))
    added = sorted(set(run_cells) - set(base_cells))
    if missing or added:
        die(
            f"cell set differs from the baseline; missing {missing}, added {added}; "
            "a run's coverage is part of the comparison"
        )
    moved = []
    rows = []
    for cell_id in sorted(base_cells):
        base = base_cells[cell_id]
        now = run_cells[cell_id]["pct"]
        delta = now - base["pct"]
        tolerance = max(base["width"], WIDTH_FLOOR_PCT)
        status = "ok" if abs(delta) <= tolerance else "moved"
        if status == "moved":
            moved.append(cell_id)
        rows.append((cell_id, base["pct"], now, delta, tolerance, status))
    rows.sort(key=lambda row: -abs(row[3]))
    print(
        f"{'cell':22} {'baseline':>9} {'now':>9} {'delta':>8} "
        f"{'tol':>6}  status"
    )
    for cell_id, base_pct, now, delta, tolerance, status in rows:
        print(
            f"{cell_id:22} {base_pct:9.2f} {now:9.2f} {delta:8.2f} "
            f"{tolerance:6.2f}  {status}"
        )
    print(
        f"{len(rows)} cells, {len(moved)} moved beyond their measured A/A width: "
        + (", ".join(moved) if moved else "none")
    )
    raise SystemExit(1 if moved else 0)


def cmd_summary(args):
    for path in args.runs:
        run = load_run(path)
        buckets = {}
        for row in run["ab"]:
            bucket = verdict_bucket(row)
            buckets[bucket] = buckets.get(bucket, 0) + 1
        order = ["improved", "regressed", "unchanged"]
        parts = [f"{buckets.pop(k)} {k}" for k in order if k in buckets]
        parts += [f"{count} {name}" for name, count in sorted(buckets.items())]
        print(f"{path}: {len(run['ab'])} pairs — " + ", ".join(parts))


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    record = sub.add_parser("record", help="write a baseline from repeated runs")
    record.add_argument("--out", required=True, help="baseline path to write")
    record.add_argument("runs", nargs="+", help="run documents of one binary")
    record.set_defaults(func=cmd_record)
    gate = sub.add_parser("gate", help="fail on movement beyond a cell's width")
    gate.add_argument("--baseline", required=True)
    gate.add_argument("run")
    gate.set_defaults(func=cmd_gate)
    summary = sub.add_parser("summary", help="one verdict-count line per run")
    summary.add_argument("runs", nargs="+")
    summary.set_defaults(func=cmd_summary)
    args = parser.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
