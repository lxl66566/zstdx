#!/usr/bin/env python3
"""Print the plot_readme.py literals (ENCODE_MT, DECODE) from one pass.

Usage (repo root): python3 bench/plot_literals.py <pass_dir>

Prints the ENCODE_MT and DECODE literals of bench/plot_readme.py from
one pass directory under bench/data/. The harness prints
x = ours_time / zstd_time, and the figures plot the speedup, so every
value is 1 / x taken here at the source. ENCODE_MT reads the
stream-mt8 cells at 8 workers. DECODE carries the pull sweep's min,
64 KiB and max per cell, then the mt16 over zstd-stream-ST speedup for
the payloads with a solo row.
"""
import re
import sys
from pathlib import Path

CELL = re.compile(r"^(\S+)\s+(\d+)\s+(\d+)\s+x\s*([\d.]+)")
SOLO = re.compile(r"^(\S+)\s+(\d+)\s+\((?:ours ST bulk|zstd ST stream reference|\d+\.\d+x ours ST)")
FILES = re.compile(r"^(\S+): ([\d.]+) MiB raw, (\d+) MiB/s|^\s+(mt\d+): (\d+) MiB/s")
TIERS = ["fastest", "fast", "balanced", "best", "opt", "ultra"]
PULLS = ["4k", "16k", "", "256k", "1m"]


def cells(path: Path) -> dict[str, tuple[int, int, float]]:
    return {m[1]: (int(m[2]), int(m[3]), float(m[4])) for line in path.read_text().splitlines() if (m := CELL.match(line))}


def main() -> None:
    d = Path(sys.argv[1])
    stream = d / "enc-stream-mt8-real.log"
    if not stream.exists():
        stream = d / "enc-stream-mt8.log"
    c = cells(stream)
    print("ENCODE_MT = {")
    for tier in TIERS:
        vals = ", ".join(f'"{p}": {1 / c[f"{p}.{tier}.stream-mt8"][2]:.2f}' for p in ("jsonreal", "textreal", "dll100"))
        print(f'    "{tier}": {{{vals}}},')
    print("}")

    dec = cells(d / "dec-st-real.log")
    print("DECODE = [")
    rows = [(p, n) for p in ("jsonreal", "textreal") for n in (1, 3, 9)] + [("dll100", n) for n in (1, 3, 9, 19)]
    for payload, n in rows:
        xs = [1 / dec[f"{payload}.zst{n}.stream{('.' + p) if p else ''}"][2] for p in PULLS]
        print(f'    ("{payload} zst{n}", ({min(xs):.3f}, {xs[2]:.3f}, {max(xs):.3f}), None),')
    solo = {m[1]: int(m[2]) for line in (d / "dec-mt-real.log").read_text().splitlines() if (m := SOLO.match(line))}
    for payload in ("jsonreal", "textreal"):
        k = f"{payload}.zst3"
        print(f'    ("{payload} zst3 · 16 threads", (None, {solo[k + ".mt16"] / solo[k + ".zstdref"]:.2f}, None), True),')
    dll, mt16 = "", 0
    for line in (d / "files-dll.log").read_text().splitlines():
        if m := FILES.match(line):
            if m[1]:
                dll = Path(m[1]).name
            elif m[4] == "mt16":
                mt16 = int(m[5])
    stem = dll.split(".zst")[0]
    print(f'    ("{stem} zst3 · 16 threads", (None, {mt16 / dec[dll + ".stream"][1]:.2f}, None), True),')
    print("]")
    for p_ in PULLS:
        k = dll + ".stream" + ("." + p_ if p_ else "")
        print(f"# dll100 pull {p_ or '64k'}: zstd stream {dec[k][1]} MiB/s -> mt16 speedup {mt16 / dec[k][1]:.3f}")


if __name__ == "__main__":
    main()
