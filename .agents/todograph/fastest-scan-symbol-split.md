---
id: fastest-scan-symbol-split
description: "Fastest scan per-symbol split: the entry-domain resolve landed, the remaining scan volume is the loop's allocation"
status: done
priority: 3
type: task
tags: [perf, encode, matcher, fastest]
assignee: r131-scanbody
created_at: 2026-12-07T09:30:36.199674329Z
updated_at: 2026-12-07T09:30:37.304743491Z
done_at: 2026-12-07T09:30:37.304743491Z
---
Item: Fastest scan per-symbol split.

State: done. Opened by the R131 structural-lever round; the fastest scan's per-event excess had only ever been read at source-region granularity (the R130 census: spine 45 percent, core arithmetic 20 percent, hash and emit the rest on textreal).

## The split

Whole-program callgrind with `--dump-instr=yes` on 8 MiB textreal/jsonreal prefixes at level 1, both sides (libzstd 1.6.0 from the `zstd-sys` 2.2.0 sources), reading the inlined-frame `file:function` self costs. Per emitted sequence the scan reads 434.7 against C's 271.0 on textreal and 381.8 against 268.5 on jsonreal, but the spine (`parse_fast.rs` 119.30M), hash and extend asm (`hash.rs` 44.86M), head-table slots and emit (`tables.rs` 32.25M) and the sequence pack (`seq_codes.rs` 11.22M) are at or below C's per-event volume. The port's extra volume is the Rust-core arithmetic C pays inline, and the candidate resolve is its largest owner: `core::num::uint_macros` 28.35M plus `core::cmp` 8.55M on textreal (9.31 and 2.49 on jsonreal), 14 percent of the scan on both shapes.

## The landing

The resolve now runs in the entry domain. Distance form computed `dist = pos - entry + 1`, clamped `reach = min(pos - win_base, max_window)`, tested `dist <= reach` and rebuilt the index as `(pos - win_base) - dist`; the entry form tests `entry - (win_base + 1) <= pos - win_base` in wrapping u64 (one compare rejecting the empty sentinel, stale epochs and entries past the scanning position) and `entry + max_window > pos`, and the index is `entry - (win_base + 1)`, so neither the distance nor the clamped reach stays live. This is the reopen condition the falsified resolve family recorded: a change that removes live values instead of moving them. The first form dropped the future bound and panicked at the 32 MiB matrix's second pass, which is why the wrapping index compare is load-bearing and why the gate is the multi-pass matrix, not the one-pass dump.

The per-symbol Ir at unchanged event counts moves `core::cmp` -75 percent, `uint_macros` -11 and `ptr::mod` -19, against displaced `tables.rs` +3.8, `seq_codes.rs` +2.1 and `hash.rs` +1.3: scan 264.55 -> 249.68M on textreal (-5.62) and 86.02 -> 81.74M on jsonreal (-4.97), whole encode -3.66 and -3.01 percent. The locked position-balanced eight-round A/B reads jsonreal.fastest 850.5 -> 860 MiB/s (+1.1 percent) and textreal.fastest 246 -> 248 (+0.8), the fast and balanced rows and the libzstd column flat. Output byte-identical on the Fastest corpus dump; release, paranoid and no-default-features suites green.

## What remains

The split leaves no other removable symbol at this granularity: the spine's spill traffic is the register-allocation class item 51 recorded, and the hash, extends, head slots and emit are already at or below C's per-event cost. Reopening the scan-volume direction needs a placement-level change or a shape whose event mix moves the spine's share, not another arithmetic diet.

The record is in `docs/src/dev/perf/matchers.md`, "Level-1 real-shape per-symbol split", and `docs/src/dev/research.md`, R131 lane J.
