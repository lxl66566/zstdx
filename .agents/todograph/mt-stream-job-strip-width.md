---
id: mt-stream-job-strip-width
description: "R152 refused the body-capped stream-MT job strip: row-storage bytes regress and the w8 wall target no longer reproduces"
status: done
priority: 1
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-12T02:35:00Z
updated_at: 2026-12-16T06:05:00Z
done_at: 2026-12-16T06:05:00Z
---
State: priced, unlanded. The Growing grid cuts one job per worker, so the job count follows the pool width while each job keeps the frame's `strip_span()`: 16 MiB at row 9, 8 MiB at rows 17 and 19, worker-count independent. Summed strip work doubles from w4 to w8 (random.balanced 48 to 112 MiB, textreal.opt 24 to 56 MiB), and the same doubling costs the four extra job boundaries (jsonreal.opt 2,803,166 to 2,841,222 B, textreal.opt 9,500,247 to 9,601,091, textreal.ultra 9,226,091 to 9,319,545).

The fills are band-bounded (`chain_strip_floor` is one chain reach, `opt_tree_strip` is one ring at row 17 and the whole reach at row 19), so the span above the band is dead view for the seed scan, the gate probe and the job's window floor. The form is `span = min(frame strip, max(job body, job_strip_band))` with `MatchGeneratorDriver::job_strip_band` as the floor. Its byte cost is measured on a same-binary env latch: with no band floor the moved set is json.best +27 B and json.opt +40 at mt4, json.ultra -4,311 and text.ultra +15 at mt8, all other cells identical; the band floor removes the ultra arm. `random.balanced` w8 reads 69.4/54.2 to 43.5/35.8 ms and w4 stays flat.

Not landed: the box stayed at a load average near 10 through the window, so the deep-row cells read with a spread wider than the effect (textreal.opt w8 four arms across 4.44 to 8.54 s) and the dump gate did not run.

Reopen condition: an idle-box pass with the latch, `dump --stream --all-levels --parallel 1` at `--workers 4` and `--mt-workers 8`, the 32 MiB deep-row cells at w8 against a 20 percent bar, and the 120-cell ratio geo-mean as the byte gate.

Closed in R152: the idle-box pass ran, the wall target no longer reproduces and the row-storage byte contract refuses both band arms; see the final section.

Evidence: docs/src/dev/negative/mt-stream.md `### The unpledged Growing grid's per-job strip (R139)`.

## Field-shape price (R142)

At the l9 field shape the cap is the job body against a 64 MiB strip: 33.3 MiB at w4, 16.7 at w8 and 8.3 at w16, so the three strip-wide passes scale while the 4 MiB grid reach tail does not. Per-job prefill 28.9 to 18.3 ms at w4, 44.0 to 19.9 at w8 and 101.6 to 35.3 at w16, i.e. 1.6/5.3/16.5 percent of job time and 1.1/3.7/11.6 percent of the wall at the measured 0.7 follow. Refused on the byte contract: the LDM ingest would index the job body instead of the row's 64 MiB far window, which carries this cell's 22 percent frame advantage over libzstd's 4 MiB no-LDM l9 (72.5 against 94.2 MB), and the strip is a per-job span, so the far class would move with the worker count. The R139 corpus lattice priced only cells whose job bodies exceed their strips. Reopen on an operator parity decision that spends the far class. Record in `docs/src/dev/negative/mt-stream.md` `### The l9 field cell's strip prefill memory bill (R142)`, attribution in `docs/src/dev/perf/mt-stream.md`.
## The fill's second passes (R143)

Recorded 2026-12-14. The strip's seed scan and gate replay were priced against the body-capped band's byte contract: they hold 15.7 percent of the w16 prefill and 8.2 at w8, they early-exit (the gate replay stops at about 0.55M of 1.03M samples), and their fusion into the forward ingest is byte-identical but reads 63 and 54 percent worse. The one byte-bound term stays the ingest's 64 MiB window, i.e. the band's far-class price stands. Refusal and spans in docs/src/dev/negative/mt-stream.md and docs/src/dev/perf/mt-stream.md `## The l9 field fill's second passes (R143)`.
Correction, same pass: the second passes hold 15.7 percent of the w16 prefill and 15.9 at w8, 2.8 and 1.1 percent of the cell's wall at the measured 0.7 follow.
## The retirement wait is a strip-width term (R144)

Recorded 2026-12-14. The field cell's caller table leaves a 776 to 805 ms retirement wait at w16 and 1038 to 1107 ms at w8, and it is the second wrap's lap gate, whose geometry follows two schedule constants: the 256 MiB live set and `movable_lo`'s `job_start - strip`. A per-job strip at the band's scale, 8.3 to 33.3 MiB against the frame's 64 at this shape, raises the first wrap's keep and leaves the pump one wrap on 400 MiB, deleting that wait outright. The band form's byte price stands as R142 recorded it: the LDM ingest would index the job body instead of the row's 64 MiB far window, which carries this cell's 22 percent frame advantage over libzstd's 4 MiB no-LDM l9.

The wait is not a wall term, so it does not reopen the cut. The per-job ledger puts the wait's end on the retiree generation's last reader (to 0.006 and 0.000 ms) and the wall on a second-wave job posted before the wait began, with the tail's last completion 70.6 and 64.2 ms ahead of it and a FIFO claim queue between them; the removal form, a third generation instead of the barrier, is byte-identical and reads inside the window's 1.2 to 1.5 percent floor at the hint cells, +14.6 percent on the w16 read pump and +71.3 MiB of `memat` peak. Details in `docs/src/dev/perf/mt-stream.md` `## The retirement wait after the caller build stand-downs (R144)` and `docs/src/dev/negative/mt-stream.md` `### The retirement wait is the retiree generation's makespan (R144)`. The strip cut's wall account is the prefill it deletes, 28.9 to 18.3 ms per job at w4 and 44.0 to 19.9 at w8, not the wait.
## The wait rows on the R146 tree

Recorded 2026-12-14 (R146). The R144 rows above were re-read on the tree the round's landings produced (`08cf3fe2`), two fresh-process rounds per cell, `jobdecomp <file> --level balanced --modes stream-mt --hint --iters 2` on the `job_trace` build with `ZSTDX_TRACE_TIMELINE`: `dll400 l9 w8` wall 1626 to 1725 ms with the write loop 1333 to 1420, live-tail copies 43 to 47 (192.0 MiB, 2 calls) and the wait 1102 to 1156 (1 wait); `dll400 l9 w16` 1416 to 1558 with 1064 to 1245, 54 to 77 and 738 to 846; `dll100 l9 w16` 430 to 464 with a 10.7 to 11.5 write loop and no wrap or wait because one growing epoch fits the 256 MiB cap. Payloads: dll100 fingerprint `5ef484e5138aa800`, dll400 fingerprint `8a69a56fa017a9d5`. The per-job ledger still ends the finish span 270 to 310 ms ahead of the wall's last completion at both widths. The round's three landings move the job body and the head parse, no schedule constant, so the strip-width premise is unaffected. Rows in `docs/src/dev/perf/mt-stream.md` `## The retirement wait after the caller build stand-downs (R144)`.

## The R152 re-derivation and refusal

Recorded 2026-12-16 (R152). The idle-box pass ran and refused. Two band arms were rebuilt on the current tree: `band4.patch` keeps the R139 chain-reach band (`BalancedStore::Chain`, `strip_domain`-mapped domain, 4 MiB at level 9), while `refined.patch` resolves the frame storage reach (16 MiB on the level-9 row twin) and the btlazy domain.

Byte contract: `dump --all-levels` 98/98 identical; `dump --stream --all-levels --workers 4` over 392 frames moves exactly two on the literal arm, `jsonreal.raw.stream-mt4.l9` 2,834,051 to 2,882,333 B (+48,282, +1.704 percent) and `textreal.raw.stream-mt4.l9` 10,403,981 to 10,419,040 (+15,059, +0.145 percent). The literal arm breaks `disabled_strip_cap_follows_the_frame_storage_reach` (both arms 14,171,213 B). The 120-cell ratio sweep at mt-workers 4 is identical at +4.03 percent geo-mean; `--mt-workers 8` moves only `text.opt.stream-mt` 576,172 to 575,815 (-357 B). The 32 MiB real cells at w8 move more: `jsonreal.opt` 2,802,746 to 2,822,440 (+0.703 percent), `textreal.opt` 9,453,787 to 9,454,560, `textreal.l9` 10,411,146 to 10,488,783 (+0.746 percent, literal), while `textreal.ultra` and `json.best` stay identical.

Wall: locked 6-round/side position-balanced `prof enc-stream-read` reads `random.balanced` w8 0.2314 against 0.2448 s (pair alt/base 1.067) and w4 0.2730 against 0.2405 s, i.e. 3.9 to 4.6 ms per 32 MiB frame on both binaries, so the deferred table fill has already removed the 43.5 ms fill-bound cell R139 priced and the recorded gain does not reproduce. The unchanged-span controls read inside 2 percent except `textreal.ultra` at 2.0 to 2.8 percent slower; the resolved arm leaves `random.balanced` unchanged by construction and moves `jsonreal.opt` 0.703 percent for flat wall.

Verdict: refused, no code lands. Patches `band4.patch` and `refined.patch` and binaries `zstdx-bench-band4`, `zstdx-bench-refined` against `zstdx-bench-base` stay in `/root/programs/fork/zstdx-targets/r152-strip/`. Full record: `docs/src/dev/negative/mt-stream.md` `## The unpledged Growing grid's per-job strip on the R152 tree`. Reopening needs a form that keeps the row twin's 16 MiB reach and closes the gate/seed span on a still strip-bound cell.
