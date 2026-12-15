---
id: best-tier-far-sort-bucket
description: "The Best tier's 1-8 MiB batch-sort bucket: 8.55x the sort bytes at 1.2 percent more calls; landed as a 2 MiB descent cap"
status: done
priority: 2
type: task
tags: [perf, matcher]
created_at: 2026-12-14T11:58:54.43977494Z
updated_at: 2026-12-14T14:10:00.00000000Z
done_at: 2026-12-14T14:10:00.00000000Z
---
Item: the Best tier's 1-8 MiB batch-sort bucket.

R146-keycache census (`docs/src/dev/perf/matchers.md`, 'The job tree's far compare bucket (R146)').

On `dll100` L13 the single-threaded and stream-mt8 batch-sort compare bytes agree to 1.1 percent in every candidate-age bucket at or under 1 MiB (7.455 against 7.541 GB) and diverge only in the 1 to 8 MiB bucket: 2.789 GB over 152,576 calls (18,279 B/call) against 23.854 GB over 154,358 (154,534 B/call), 8.55x the bytes at 1.2 percent more calls. By absolute position the extra volume sits in [4, 12 MiB) (0.51 against 23.25 GB) and [68, 72 MiB). The tail tuples reproduce byte for byte at the frame head, so no adopted strip enters the compare; the term is the job tree's order admitting the far twin.

The tier holds no per-position window bytes (the ring is links, the row entry is a hash tag plus a position), so no prefix key reaches this bucket. The asymmetry is inherited from `ZSTD_DUBT_findBestMatch`/`ZSTD_insertDUBT1`: the descent admits `min(curr_idx, max_window)` from the node while the chain walk that feeds it admits only `ring_half`, and since `bt_log == log2(chain_reach)` in every class the bucket's ages are inside the tier's own reach, so a reach-bounded filter is a no-op.

Closed 2026-12-14 by the operator's decision to take the size-for-wall trade. `SORT_AGE_CAP = 2 << 20` in `crates/zstdx/src/encoding/dubt.rs` caps `insert_dubt1`'s `span_d`, so the descent stops one ring doubling inside the 4 MiB domain. Re-measured alone (one binary, arms env-flipped, session 1 position-alternating with two readings per cell per arm, session 2 the five landing cells in two holds written in opposite orders): `dll100.best` bulk-st 1.098 to 1.039, bulk-mt8 1.530 to 1.084 and 1.551 to 1.121 on repeat (0.708 and 0.723), bulk-mt16 1.498 to 1.074 (0.717, repeat 0.728), levels 14-15 0.945 and 0.935; `textreal.best` bulk 1.281 to 1.106 (repeat 0.865) and stream 1.192 to 1.048 (repeat 0.867), levels 14-15 0.831 and 0.805; `jsonreal.best` 1.000 to 0.931. Size: `dll100` +0.058 percent bulk and +0.060 percent on both MT cells, +0.075 and +0.084 at levels 14-15, `textreal` +0.348 percent at level 13 and +0.468/+0.494 at 14-15, `jsonreal` +0.380, `text` +0.032, `json` 0. The level-13 eight-cell `ratio` geo-mean moves +6.57 to +6.37 percent denser than libzstd and the 120-cell corpus sweep reads +4.04 percent on both arms (`text.best` is the only core-shape cell that moves). `json.best` pays 2.3 percent and `text.best` 0.9 percent on arms the cap never binds, both inside their spread. Gate: 98 bulk and 392 streaming frames each decoded back to the raw input in process and through the libzstd CLI, `parity --cases 1000 --mt 2,4` 0 hard divergences, `mtcheck bench/corpus` and `mtcheck bench/big` ALL OK.

Artifacts: `zstdx-targets/r146-cp/r146-farage-sort-cap-2mib.patch` beside the measured `zstdx-bench-farage` and the base `zstdx-bench-base`; wall logs `wall-s1.log`, `wall-s2.log`, `wall-s2b.log`.

Reopen: a tree order that skips the far compares without a cap, so the size cost returns to zero.
