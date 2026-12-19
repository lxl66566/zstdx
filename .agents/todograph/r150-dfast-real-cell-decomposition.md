---
id: r150-dfast-real-cell-decomposition
description: "The dfast row's real cells are priced: the excess is body/core arithmetic and the table/emission path at event parity"
status: done
priority: 3
type: task
tags: [perf, encode, matchers, fast-row]
created_at: 2026-12-15T03:45:15.001833259Z
updated_at: 2026-12-15T18:58:02.024470688Z
done_at: 2026-12-15T18:58:02.024470688Z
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
## R151 landing and close (2026-12-15)

The R150 next slice landed as `b2b9e8a6`: the level-3 dfast resolve uses the entry domain, reads 2.1 percent faster on `textreal.l3` and 3.6 on `jsonreal.l3`. R151-N (`1a42b5f7`) tightened the level-3 anchor, chain and resolve bounds (+3.7 percent `textreal.l3`, +2.8 `jsonreal.l3`), and R151-S (`380baccd`) reused probe words and strictly bounded candidates (+2.4 `textreal.l3`, +3.6 `jsonreal.l3`).

The remaining dfast pair-loop rewrites were refused with byte-identical candidates: the shared-word/backward-extend port (`11db1136`, instructions +5.81 percent on `textreal` and +6.15 on `jsonreal`), the four pair-loop variants A to D (`2534da08`, best `jsonreal.l3` +4.99 percent slower), and variant E (`51174935`, `jsonreal.l3` median 0.9939 and `textreal.l3` 0.9920, under the 2 percent bar). The row's decomposition and the first two entry-domain cuts are closed; reopen only with a per-symbol form that removes the remaining 1.59x body/core arithmetic without adding the candidate's window words.

## R152 lane 3 landing (2026-12-16)

A fresh 32 MiB level-3 cell-scale split against the base and a libzstd 1.6.0 harness located the remaining gap in branch misses: `jsonreal` reads 205.3M branches / 9.81M misses / 1,689.2M instructions against the reference's 173.0M / 6.12M / 1,747.7M, while `textreal` reads 655.2M / 20.91M / 5,453.5M against 462.4M / 18.82M / 5,244.7M. `perf record -e branch-misses:u` puts 93.5 to 96.3 percent of misses in `start_matching_dfast::<false,false,17,16,false>`; callgrind on 1 MiB puts 33 to 41 percent of simulated mispredicts on the probe admission bounds. The landed form applies libzstd's `selectAddr` admission (`leaq`/`cmpl`/`cmovae` to an 8-byte dummy word) to the dfast long probe, with the byte compare first and the window bar plus dummy rejection in the hit path; the short probe keeps strict bounds. `far_screen::twin_chunk` also trims its LDM gate loop. Eight-pair position-balanced wall: `jsonreal.l3` 0.1655 -> 0.1520 s (+8.55 percent), `textreal.l3` 0.4970 -> 0.4895 (+1.22), `json.l3` +5.82, `text.l3` +1.09, `dll100.l3` +1.86; l1/l6/l9 controls stay inside 1 percent. Both 98-frame bulk and 392-frame stream dumps diff empty; full gates are recorded in `docs/src/dev/perf/matchers.md` ('The dfast long probe's selectAddr admission (R152 lane 3)') and the refused all-probe select form in `docs/src/dev/negative/matchers.md` ('R152 lane 3: dfast probe admission select forms').

## R156 lane S landing (2026-12-18)

At base `2b5256b0` the dfast row's level-3 real cells were re-decomposed. The R152 long-probe `selectAddr` form had been folded back into an admission branch ahead of the byte compare by the `368c653c` hit-path `idx < ip_idx` check. Callgrind put 32,730 of 133,644 simulated mispredicts on the 1 MiB `jsonreal` scan at that branch and 29,173 at the short probe's strict admission. The landed form replaces both with the exact single-branch `candidate_in_window` distance predicate, applies the same branchless pointer select to the short probe while the upgrade probe keeps strict bounds, and starts the long and upgrade extends after the 8 verified bytes through `extend_match_after8`. Six-pair locked position-balanced matrix A/B: `jsonreal.fast` +15.98 percent bulk-st and +13.66 percent stream-st (x 1.1305 to 0.9780 and 0.9705 to 0.8620), `textreal.fast` +0.95 and +1.30, `json.fast` +7.84 and +2.65, `dll100.fast` +3.15 and +0.40 against +2.24 in a second `dll100.fast.stream` session; the 98-frame bulk and 392-frame stream dumps and the 120-cell ratio sweep are byte-identical. Record: docs/src/dev/perf/matchers.md "The dfast probe schedule and known-prefix extend (R156 lane S)" and docs/src/dev/negative/matchers.md "R156 lane S: dfast probe and extend forms refused". Artifacts: `/root/programs/fork/zstdx-targets/r156-s/`.
