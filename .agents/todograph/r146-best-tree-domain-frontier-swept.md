---
id: r146-best-tree-domain-frontier-swept
description: "The Best tier's tree-domain frontier swept at level 13: the Dense class's 2 MiB point is 0.72x wall for +2.04 percent size, vetoed by text at +1005.9 percent"
status: done
priority: 2
type: decision
tags: [encode, matchers, tree-rows, ratio, decision]
created_at: 2026-12-14T11:04:33.464902825Z
updated_at: 2026-12-18T08:03:07.966389237Z
done_at: 2026-12-14T19:08:02.109496798Z
---
## Current state

R146 swept the Best rows' domain frontier over five arms of the one knob that moves it, `BtDomain`'s (`bt_log`, `chain_reach`) pair, on `textreal`, `json`, `text` and `jsonreal` at 32 MiB level 13 plus the `textreal` streaming twin, with the sizes and the level-13 geo-means from `ratio`. Record: `docs/src/dev/perf/matchers.md` `### The Best tier's tree-domain frontier, swept (R146)`; latch patch `zstdx-targets/r146-v/r146-bt-reach-log-latch.patch` with binary `zstdx-bench-latch`; proposed arm patch `r146-domainfront-2mib-dense.patch` with binary `zstdx-bench-2mib-dense`. The arms' sizes reproduce the record exactly (textreal 10,031,681 / 9,869,358 / 9,746,812 B and jsonreal 3,011,620 / 2,865,174 / 2,749,265 B at 4 / 8 / 16 MiB), and the shipped arm is the per-shape class mix byte for byte.

Measured exchange rates against the shipped arm, wall multiple and size points: `textreal` 0.19x/+44.17, 0.72x/+2.04, 1.00x/0, 1.31x/-1.62, 1.56x/-2.84 for reach 4 KiB, 2, 4, 8 and 16 MiB; `json` 1.00x/0, 2.22x/+2.83, 2.91x/+3.41, 3.95x/+3.94, 5.38x/+4.43; `text` byte-identical from 4 MiB up, +1,005.9 percent at 2 MiB and +1,586.9 at 4 KiB (its 2,932,084 B tile period); `jsonreal` 0.46x/+150.21, 0.77x/+11.50, 0.88x/+5.11, 1.00x/0, 1.15x/-4.05. Level-13 `ratio` geo-mean over eight cells: shipped +6.57, 16 MiB +7.28, 8 MiB +5.98, 4 MiB +4.37, 2 MiB -43.81, 4 KiB -61.84 percent.

The recommendation is the 2 MiB `Dense` point (0.72x wall for +2.04 points on the census's named `textreal.l13` cell, 0.70x on its streaming twin), gated by its class mate `text` (8.89x wall, +1,005.9 percent) and by the aggregate geo-mean (-43.81 percent), because no head statistic separates prose from the tiled shape (see `best-tree-domain-head-blind-spot`). The knob is exhausted as a per-class constant: the frontier is monotone with a decelerating rate (1.39x, 1.31x and 1.19x of wall per ring doubling for 2.04, 1.64 and 1.24 points), so the residue is a content key and not another domain point.

## Next slice

The operator prices the four live points against the shipped mix and either accepts the 2 MiB point behind a prose/record discriminator or keeps the mix. The `jsonreal` far class's 16 MiB point (1.15x for -4.05) and its `Dense` point (0.88x for +5.11) are the sibling `r135-jsonreal-tree-domain-trade`'s and stay that item's.

## Reopen condition

An operator bar on this table lands one of the five arms; a bounded statistic that separates `text` from `textreal` reopens the lane work, since the 2 MiB point is refused only by that key.

## R146-arm21 lane: repeat-proven, prose key built (2026-12-14)

Two independent position-alternating sessions reproduced the trade and the veto. Session 1 (4 rounds, 8 x values per cell per arm): `textreal` wall multiple at the forced 2 MiB `Dense` point 0.673/0.683 (l13 bulk/stream), 0.621/0.613 (l14), 0.604/0.599 (l15), shipped x medians 1.385/1.343, 1.516/1.470, 1.020/1.018 against arm 0.932/0.917, 0.942/0.901, 0.616/0.609. Session 2: 0.700/0.756, 0.684/0.678, 0.658/0.649. `text` reads 7.16x to 8.52x (session 1) and 8.27x to 9.43x (session 2) the shipped wall at +1,001 to +1,006 percent size, so the mission premise 'the prose cells alone' is wrong and a uniform arm 21 is vetoed.

The prose key is the existing 4 MiB `far_screen::far_twin_density`: `textreal` false at every span 128 KiB..4 MiB, `text` false up to 1 MiB then true at 2 MiB and 4 MiB, `jsonreal` true at >=1 MiB (already Far), `dll100`/`dll32` true at 4 MiB (already the compare-volume Dense), `json`/`random` false. The 128 KiB `head_twins` bar cannot do it (0.29 against 0.49 percent, 1.67x). Patch `zstdx-targets/r146-m/r146-prose-dense-21.patch` with binary `zstdx-bench-prose` adds `BtDomain::Prose` and `bt_domain_class_wide` and resolves it at the bulk slice entry, the bulk-mt dispatch plus its three analysis twins, and the stream-mt job grid; the single-threaded stream resolve sees only the first 128 KiB block and keeps Dense, so the 0.683x/0.756x stream-st number does not land without a 25-40 line head staging gate in `stream/encoder_core.rs` (operator decision: do not carry it in this lane).

The lane's window closed with the machine lock held by another lane, so the 120-cell `ratio` geo-mean and the four control walls are owed by the landing round; the control classes cannot move by construction. Record: `docs/src/dev/perf/matchers.md` 'The Best tier's prose key, repeat-proven (R146)'.
## Corpus-wide price and the patch's own sizes (2026-12-14, same lane)

Full 120-cell `ratio` (six tiers x five core shapes x four modes, one pass per arm, `--parallel 6 --mt-workers 2`): geo-mean Delta% **+4.04 percent shipped against -4.08 percent at uniform arm 21** (worst cell text.best.stream-st -90.97), so the uniform point gives up 8.1 points of corpus lead. The shipped +4.04 is the source-tree corpus class and matches the R133-reconciled +4.02.

Prose patch own sizes, shipped and patch in one session: textreal.best.bulk-st 10,031,681 -> 10,235,903 (+2.04 percent), textreal.best.stream-st byte-identical (unresolved class), text 620,501/620,504, json 4,635,395, jsonreal 2,865,174/2,865,177 all byte-identical, dll100 19,565,854 both arms and dll32 4,229,955 both arms. Eight-cell Best geo-mean +6.57 -> +6.30 percent. Owed by the landing round: the prose patch's bulk-mt and stream-mt walls, the controls' wall multiples and the full-ladder dumps.
## Ladder-wide curve: the arm does not move the curve right (2026-12-14, curve lane)

Base `2c8c6d69` (the 2 MiB far-sort cap is in it). Shipped and prose-`Dense`-21 binaries built once each (`zstdx-targets/r146-cv/zstdx-bench-shipped`, `zstdx-bench-prose`; patch `zstdx-targets/r146-m/r146-prose-dense-21.patch`), two position-balanced rounds, each arm's `matrix` + `ratio` batch in one exclusive hold. Record: `docs/src/dev/perf/matchers.md` 'The ladder-wide ratio-speed curve under the prose key (R146)'.

Seven levels (1, 3, 6, 9, 13, 17, 19) x five payloads (textreal, text, jsonreal, json, dll100): every cell except `textreal.l13` is byte-identical between the arms and its wall delta is the binary-placement lottery (up to 20 percent on the level-9/19 cells). `textreal.l13` moves 10,066,586 to 10,235,903 B (+1.68 percent, D% +0.10 to -1.56) for 13 to 16 MiB/s, x1.137 to 0.999 (wall multiple 0.88, rounds 0.951/0.805). The recorded 0.72x does not reproduce because the cap already recovered most of the row's wall: shipped `textreal.best` reads x1.137 here against the pre-cap record's x1.276 to x1.385.

At fixed ratio the shipped ladder is 1.8x faster than the arm's point (3.28:1 interpolates to 28 MiB/s between l9 3.23:1 at 61 MiB/s and l13 3.33:1 at 13 MiB/s); at fixed speed 16 MiB/s the ladder reads 3.32:1, 1.2 percent denser than the arm. The knee after the cap sits on the l9 to l13 step on every payload (0.0 to 3.5 points for 1.9x to 4.8x, negative on jsonreal) and the arm moves the endpoint only; the 48-cell `ratio` geo-mean reads +2.62 percent shipped against +2.58 percent at the arm.

Status: the operator prices the row-level exchange (+1.68 points of frame for 13 to 16 MiB/s on `textreal` alone) against the ladder-level reading above. Nothing landed.
## R156 lane E: the 2 MiB point lands behind the compare-volume discriminator (2026-12-18)

The frontier's 2 MiB `Dense` point was vetoed only by the prose/tiled pair `text`/`textreal`, and the existing head twin scan already separates the compare-volume (dll) class from both. R156 lane E split that class into `BtDomain::DenseCompare` at `bt_log` 21 / reach 2 MiB (rows 13-15 profiles with `BT_LOG` 21) and left sparse-wide `Dense` at 4 MiB. `dll100` l13 stream-mt8 moves 2.419 to 1.636 s (cand/base median 0.6763, 8 pairs), `dll32` stream-mt8 0.682, `dll100` bulk-st 0.850, at +0.95 to +1.73 percent bytes on the dll cells (still 15 to 18 percent denser than libzstd); textreal/text/random are byte-identical. The operator approved the class trade; records in docs/src/dev/perf/matchers.md ("The compare-volume Dense class's 2 MiB tree domain (R156 lane E)") and docs/src/dev/perf/mt-stream.md.
