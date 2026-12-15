---
id: r150-dfast-real-cell-decomposition
description: "The dfast row's real cells are priced: the excess is body/core arithmetic and the table/emission path at event parity"
status: open
priority: 3
type: task
tags: [perf, encode, matchers, fast-row]
created_at: 2026-12-15T03:45:15.001833259Z
updated_at: 2026-12-15T04:45:12.279261995Z
---
The dfast row's real cells now have a per-symbol decomposition. Level 3 reads `jsonreal` x1.149 at 750 MiB/s, `textreal` x1.083 at 242, `json` x1.048 at 446 and `text` x1.036 at 330 in the R146 census, 0.024 s per 32 MiB over the four cells.

A 1 MiB `textreal`/`jsonreal` split at level 3 against libzstd 1.6.0 (`zstd-sys` 2.2.0 sources, `-O2 -g`, one `ZSTD_compressCCtx` per input) ran the R141 lane C method: whole-program `valgrind --tool=callgrind --dump-instr=yes`, `callgrind_annotate --inclusive=no --threshold=100`, per-symbol self costs on both sides, plus throwaway event counters in our dfast body and in `ZSTD_compressBlock_doubleFast_noDict_generic` (both reverted). Event parity holds: 214,368 against 213,821 pair iterations and 103,079 against 103,368 sequences on `textreal`, 100,064 against 100,071 and 29,883 against 29,868 on `jsonreal`. The scan is 33.38 against 23.68M Ir on `textreal` and 11.76 against 8.94M on `jsonreal`, 1.41x and 1.32x; the whole encode is 1.15x and 1.08x, because our entropy stage is 20 percent lighter than libzstd's.

Grouped self costs, ours against libzstd (M Ir): hash and extends 6.21/6.85, ahead by 9 percent on both shapes; table traffic and emission 9.31/5.61 (1.66x) on `textreal` and 3.02/1.75 (1.73x) on `jsonreal`; body and core arithmetic 17.86/11.22 (1.59x) and 6.38/4.59 (1.39x). The body group is the largest excess, 6.64M of `textreal`'s 9.70M scan excess and 13.9 percent of the whole encode, and the table group is 3.71M, 7.7 percent. On `jsonreal` they are 1.79M (10.1 percent) and 1.27M (7.1 percent).

## Price

The 0.024 s per 32 MiB is not a floor. Both byte-identical forms the split names are above the round's 2 percent bar. The first is the dfast resolve's port to the entry domain: `uint_macros` plus `cmp` is 6.01M on `textreal` and 2.09M on `jsonreal`, 12.5 and 11.8 percent of the whole encode, and the Fastest row's identical port removed 3.6 percent of its scan, which scales to 2.5 percent of the `textreal` encode. The second is a table/emission form at libzstd's own volume, worth at most 7.7 percent of the `textreal` encode and 7.1 of `jsonreal`.

## Next slice

Port `start_matching_dfast`'s `resolve` to the entry domain, the form R131 lane J landed on the Fastest row: test `entry - (win_base + 1) <= pos - win_base`, test `entry + max_window > pos`, and rebuild the index as `entry - (win_base + 1)`, so no distance and no clamped reach stay live. Gate on byte-identical `dump --all-levels`, then read the 1 MiB `uint_macros` and `cmp` symbols and the 32 MiB l3 wall cells. The row's register allocation is saturated, so a re-roll loss is the documented risk.

## Reopen condition

A byte-identical dfast form that removes one of the two priced groups, measured per event on these two 1 MiB cells and on the 32 MiB l3 wall cells. The table/emission form reports against libzstd's 5.61M on `textreal` and 1.75M on `jsonreal`, the resolve port against `uint_macros` plus `cmp`.

## Evidence

- docs/src/dev/perf/matchers.md `### The dfast row's real cells per symbol (R150)` (tables, event parity, reproduction)
- docs/src/dev/perf/matchers.md `### The R146 encode-speed census` (the four cell readings)
- docs/src/dev/perf/matchers.md `### Level-1 real-shape per-symbol split` (the Fastest row's resolve port and its measured cut)