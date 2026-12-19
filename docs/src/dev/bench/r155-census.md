# R155 post-round census (2026-12-18)

This page records the merged-tree integration verification and the fresh post-R155 encode census on branch `r155-l` at `f58e66fd` (R155 lanes D, B, A, E, F, H and G merged over the R154 base `e1cb1c68`). Measurements ran on the AMD Eng Sample 100-000000870-32_Y (32 visible threads, AVX-512, BMI2) under `/tmp/myflock.lock` exclusive mode with `--budget-ms` 200-300 ms, release `zstdx-bench` vs the zstd crate's libzstd 1.6.0 binding 10600. Raw logs, binaries and dumps live under `/root/programs/fork/zstdx-targets/r155-l/`.

## Merged-tree integration

### Ladders and moved frames

The merged binary and a fresh build of the base binary at `e1cb1c68` ran the full 98-frame bulk `dump --all-levels` and the full 392-frame `dump --stream --all-levels --workers 4`; the base dumps match the recorded R154 base dumps (r155-a `dump-gate`, 98/98 and 392/392) byte for byte, and the merged tree moves 3 of 98 bulk frames and 16 of 392 stream frames. Every moved frame belongs to the union of the lanes' recorded moved sets; no frame moved outside it.

| frame | base B | merged B | delta | lane class |
|---|---:|---:|---:|---|
| jsonreal.raw.l13.zst | 2,876,060 | 2,886,769 | +10,709 | F long-match fill skip, +0.372% |
| text.raw.l13.zst | 620,705 | 620,702 | -3 | F |
| textreal.raw.l13.zst | 10,066,590 | 10,066,575 | -15 | F |
| jsonreal.raw.stream.l13.zst | 2,876,063 | 2,886,772 | +10,709 | F |
| jsonreal.raw.stream-pledged.l13.zst | 2,876,063 | 2,886,772 | +10,709 | F |
| jsonreal.raw.stream-mt4.l13.zst | 2,879,257 | 2,884,271 | +5,014 | F |
| jsonreal.raw.stream-mt4-pledged.l13.zst | 2,879,258 | 2,884,272 | +5,014 | F |
| text.raw.stream.l13.zst | 620,708 | 620,705 | -3 | F |
| text.raw.stream-pledged.l13.zst | 620,708 | 620,705 | -3 | F |
| text.raw.stream-mt4.l13.zst | 620,925 | 620,809 | -116 | D open-grid pin (-113) + F (-3) |
| text.raw.stream-mt4-pledged.l13.zst | 620,813 | 620,810 | -3 | F |
| text.raw.stream-mt4.l16.zst | 576,667 | 576,641 | -26 | G sparse-wide tiled grid pin |
| text.raw.stream-mt4.l18.zst | 567,461 | 567,441 | -20 | G |
| text.raw.stream-mt4.l19.zst | 566,509 | 566,489 | -20 | G |
| textreal.raw.stream.l13.zst | 10,066,593 | 10,066,578 | -15 | F |
| textreal.raw.stream-pledged.l13.zst | 10,066,593 | 10,066,578 | -15 | F |
| textreal.raw.stream-mt4.l13.zst | 10,118,272 | 10,118,322 | +50 | F |
| textreal.raw.stream-mt4-pledged.l13.zst | 10,089,112 | 10,089,094 | -18 | F |
| textreal.raw.stream-mt4.l9.zst | 10,403,981 | 10,404,226 | +245 | B open row-tail shared strip |

`DUMP_ROWS` covers level 13 but not levels 14-15; the D and F level-14/15 moves and the dll payload moves outside the corpus dump are corroborated at the same merged binary by the matrix cells: `dll100.fastest.stream-mt8` reads 24,083,853 B (lane A final), `dll32.fastest.stream-mt8` 5,434,162 B (A final), `text.best.stream-mt8` 620,809 B (D open text l13 620,812 minus F 3), `text.opt.stream-mt8` 575,968 B, `text.ultra.stream-mt8` 566,489 B, and the open dll opt/ultra cells 17,489,818 / 16,646,292 / 3,893,358 / 3,742,693 B (G's landed bytes). Lane E's dictionary grid is byte-identical on its streaming probe (216 cells per dictionary, both dictionaries, 0 mismatches).

The dictionary fixture sweep found one moved class the lane records did not list: lane F's btlazy long-match skip also fires in the small-src BtLazy dictionary rows at levels 9 and 10. Against the base binary the 1,976-cell bulk grid moves 42 cells on the 110 KiB dictionary (21 fixture files at L9 and L10, 0 to +7 B, 12 of them same-size different-hash) and 18 cells on the 52 KiB dictionary (9 files at L9 and L10, 0 to +4 B); no cell moved at any other tested level, no `payload_*` slice moved, and the 216-cell streaming grid is byte-identical for both dictionaries. Reverting only `crates/zstdx/src/encoding/btlazy.rs` to its pre-F `41e1531b` copy restores the base bytes (`f006.raw` L9 409 B, hash `992aedb5a6b51ea0`), so the moves are F's intended finder change on dictionary matches over 1 KiB, not a merge defect.

### Gates

| gate | result |
|---|---|
| `dump --all-levels` 98 frames vs base | 3 moved frames, all F class; no unexpected |
| `dump --stream --all-levels --workers 4` 392 frames vs base | 16 moved frames (F, D, B, G); no unexpected |
| `mtcheck --workers 2,8 bench/corpus` and `bench/big` | ALL OK |
| dictionary fixture sweep 1,976 cells x2 dictionaries | 42 + 18 moved L9/L10 F cells; streaming 216 x2 identical |
| `cargo test -p zstdx` (debug) | 677 lib + 2 `decoder_alloc` + 14 `mt_piece_decode` + 25 doctests pass; `giant_stream` 1 ignored |
| `cargo test -p zstdx --release` | 672 lib + 2 + 14 + 25 doctests pass; 1 ignored |
| `cargo test --profile paranoid -p zstdx` | 677 lib + 2 + 14 + 25 doctests pass; 1 ignored |
| `cargo test -p zstdx --no-default-features` | 352 lib + 2 `decoder_alloc` + 23 doctests pass |
| `cargo clippy --workspace --all-targets` | exit 0; 22 lib warnings vs 21 at base: one new `too_many_lines` on `start_matching_codes_inner` (297/260) from the E attach |
| `cargo clippy -p zstdx --no-default-features --all-targets` | exit 0; 27 lib warnings vs 19 at base: 8 new warnings from the E attach (`ATTACH_*` constants, `DictMatchTables`/`ReadTableHandle::of_slice` dead under no-std, `dict_attach_tables` unused `self`, and the `start_matching_codes_inner` length) |
| `cargo fmt --all -- --check` | clean |

## Post-R155 encode census

### Bulk single-thread

`matrix --mode enc-st --parallel 1 --shape json,text,skewed,jsonreal,textreal --file bench/big/dll32.raw --file bench/big/dll100.raw --level fastest,fast,balanced,best,opt,ultra --budget-ms 200`, sorted by `x` (our time over libzstd time, so above 1 is a deficit). `Δ%` is our bytes over zstd's.

| cell | zstdx B | zstd B | Δ% | zstdx MiB/s | zstd MiB/s | x | n |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal.fastest | 13,561,072 | 13,687,841 | -0.926 | 315 | 449 | 1.422 | 3 |
| text.fastest | 9,329,932 | 9,549,366 | -2.298 | 357 | 492 | 1.376 | 3 |
| jsonreal.fastest | 4,224,162 | 4,253,671 | -0.694 | 937 | 1110 | 1.185 | 5 |
| textreal.balanced | 10,388,175 | 10,442,826 | -0.523 | 67 | 73 | 1.098 | 3 |
| json.fastest | 5,232,221 | 5,495,185 | -4.785 | 728 | 796 | 1.094 | 5 |
| jsonreal.fast | 3,684,504 | 3,691,265 | -0.183 | 770 | 840 | 1.090 | 5 |
| textreal.best | 10,066,571 | 10,076,215 | -0.096 | 12 | 12 | 1.019 | 2 |
| skewed.fast | 17,467,510 | 17,471,754 | -0.024 | 217 | 218 | 1.000 | 3 |
| textreal.fast | 11,896,929 | 11,895,743 | +0.010 | 261 | 259 | 0.994 | 3 |
| json.fast | 6,336,103 | 6,339,220 | -0.049 | 460 | 453 | 0.990 | 3 |
| text.fast | 8,379,687 | 8,389,670 | -0.119 | 346 | 338 | 0.980 | 3 |
| textreal.ultra | 9,111,221 | 9,111,253 | -0.000 | 3 | 3 | 0.926 | 2 |
| dll100.best | 19,596,739 | 22,456,971 | -12.736 | 40 | 36 | 0.907 | 2 |
| dll100.ultra | 16,584,145 | 19,875,939 | -16.562 | 9 | 8 | 0.903 | 2 |
| jsonreal.balanced | 2,829,985 | 3,139,622 | -9.862 | 244 | 217 | 0.892 | 3 |
| json.ultra | 4,519,442 | 4,522,548 | -0.069 | 3 | 3 | 0.885 | 2 |
| text.best | 620,698 | 619,408 | +0.208 | 244 | 209 | 0.858 | 3 |
| jsonreal.opt | 2,758,683 | 2,751,723 | +0.253 | 14 | 12 | 0.849 | 2 |
| dll32.fast | 4,628,137 | 7,007,316 | -33.953 | 691 | 578 | 0.836 | 4 |
| dll100.fast | 21,047,602 | 30,874,173 | -31.828 | 503 | 417 | 0.830 | 3 |
| dll100.balanced | 19,570,844 | 22,701,602 | -13.791 | 183 | 148 | 0.810 | 3 |
| dll100.opt | 17,398,450 | 20,729,963 | -16.071 | 16 | 13 | 0.807 | 2 |
| dll32.ultra | 3,740,023 | 4,436,214 | -15.693 | 18 | 14 | 0.794 | 2 |
| dll100.fastest | 24,066,444 | 47,922,691 | -49.781 | 657 | 520 | 0.792 | 3 |
| textreal.opt | 9,410,389 | 9,341,776 | +0.734 | 5 | 4 | 0.789 | 2 |
| json.opt | 4,487,001 | 4,481,382 | +0.125 | 8 | 6 | 0.788 | 2 |
| jsonreal.ultra | 2,631,253 | 2,630,370 | +0.034 | 8 | 6 | 0.787 | 2 |
| jsonreal.best | 2,886,765 | 3,105,113 | -7.032 | 52 | 41 | 0.782 | 3 |
| text.ultra | 566,477 | 566,688 | -0.037 | 74 | 58 | 0.767 | 3 |
| dll32.balanced | 4,215,557 | 5,272,749 | -20.050 | 267 | 204 | 0.762 | 3 |
| text.balanced | 642,448 | 640,329 | +0.331 | 998 | 759 | 0.759 | 5 |
| dll32.opt | 3,888,298 | 4,606,810 | -15.597 | 30 | 21 | 0.704 | 2 |
| text.opt | 575,765 | 571,863 | +0.682 | 127 | 87 | 0.680 | 3 |
| dll32.best | 4,231,819 | 5,225,897 | -19.022 | 76 | 51 | 0.670 | 3 |
| json.balanced | 4,661,008 | 5,639,335 | -17.348 | 189 | 118 | 0.625 | 3 |
| dll32.fastest | 5,433,937 | 16,658,801 | -67.381 | 943 | 497 | 0.526 | 4 |
| skewed.fastest | 16,782,185 | 16,782,141 | +0.000 | 2612 | 1209 | 0.463 | 8 |
| json.best | 4,635,395 | 5,500,580 | -15.729 | 86 | 33 | 0.378 | 3 |
| skewed.balanced | 16,782,193 | 18,263,376 | -8.110 | 1871 | 72 | 0.038 | 3 |
| skewed.best | 16,786,735 | 18,210,558 | -7.819 | 573 | 11 | 0.019 | 2 |
| skewed.opt | 16,782,193 | 16,802,359 | -0.120 | 1801 | 2 | 0.001 | 2 |
| skewed.ultra | 16,782,193 | 16,807,639 | -0.151 | 1903 | 2 | 0.001 | 2 |

### Streaming cells touched by R155

`matrix --mode enc-stream --mt-workers 8 --parallel 1 --shape textreal --file bench/big/dll32.raw --file bench/big/dll100.raw --level fastest,best,opt,ultra --budget-ms 200` (json and text join the section automatically). ST stream cells that touched the deficit list: `json.fastest.stream` x1.103, `text.fastest.stream` x1.272, `textreal.fastest.stream` x1.295; every other ST cell is ahead (x0.354 to 0.957).

| stream-mt8 cell | zstdx B | zstd B | Δ% | zstdx MiB/s | zstd MiB/s | x | n |
|---|---:|---:|---:|---:|---:|---:|---:|
| json.fastest | 5,270,507 | 5,488,119 | -3.965 | 3658 | 1810 | 0.495 | 11 |
| json.best | 4,635,764 | 5,498,839 | -15.696 | 396 | 49 | 0.125 | 3 |
| json.opt | 4,479,180 | 4,481,375 | -0.049 | 21 | 6 | 0.301 | 2 |
| json.ultra | 4,509,269 | 4,522,542 | -0.293 | 6 | 3 | 0.483 | 2 |
| text.fastest | 9,367,909 | 9,559,631 | -2.006 | 2174 | 1447 | 0.678 | 10 |
| text.best | 620,809 | 991,671 | -37.398 | 210 | 167 | 0.784 | 3 |
| text.opt | 575,968 | 571,904 | +0.711 | 80 | 89 | 1.111 | 3 |
| text.ultra | 566,489 | 566,729 | -0.042 | 57 | 59 | 1.030 | 3 |
| textreal.fastest | 13,583,170 | 13,691,620 | -0.792 | 1770 | 1419 | 0.799 | 9 |
| textreal.best | 10,118,325 | 10,089,033 | +0.290 | 34 | 21 | 0.609 | 2 |
| textreal.opt | 9,453,783 | 9,342,973 | +1.186 | 13 | 5 | 0.392 | 2 |
| textreal.ultra | 9,115,421 | 9,112,395 | +0.033 | 6 | 3 | 0.536 | 2 |
| dll32.fastest | 5,434,162 | 16,659,870 | -67.382 | 1190 | 1577 | 1.478 | 6 |
| dll32.best | 4,231,905 | 5,267,683 | -19.663 | 78 | 65 | 0.844 | 3 |
| dll32.opt | 3,893,358 | 4,607,475 | -15.499 | 47 | 22 | 0.469 | 2 |
| dll32.ultra | 3,742,693 | 4,437,927 | -15.666 | 20 | 14 | 0.714 | 2 |
| dll100.fastest | 24,083,853 | 47,941,003 | -49.764 | 1378 | 1640 | 1.347 | 3 |
| dll100.best | 19,579,126 | 23,526,330 | -16.778 | 75 | 82 | 1.093 | 2 |
| dll100.opt | 17,489,818 | 20,734,497 | -15.649 | 38 | 24 | 0.631 | 2 |
| dll100.ultra | 16,646,292 | 19,875,808 | -16.248 | 19 | 17 | 0.891 | 2 |

A repeat of the two open opt/ultra prose cells at `--budget-ms 300` read `text.opt.stream-mt8` x1.179 [1.050..1.252] n=3 and `text.ultra.stream-mt8` x0.996 [0.973..1.018] n=3; a later quiet-session run read `text.opt` x1.034 [0.973..1.073] n=3 (86 vs 90 MiB/s), `text.ultra` x0.991 [0.918..1.023] and `text.best` x0.643 [0.631..0.798]. The same-session alternating `prof enc-stream-read` A/B against the base binary reads base/merged 1.117 for `text.opt.w8` (range 1.091..1.138, n=4 pairs), 1.228 for `text.ultra.w8` and 1.005 for the `json.opt.w8` control, so G's pin improved both prose cells and the cell sits at parity within the session spread.

A focused `--shape jsonreal --level best,opt,ultra` run adds the real JSON w8 cells: `jsonreal.best.stream-mt8` x0.497 [0.473..0.789] n=3 (2,885,061 vs 3,127,129 B, -7.74%), `jsonreal.opt.stream-mt8` x0.309 [0.289..0.329] n=2 (2,802,742 vs 2,752,562 B, +1.823%) and `jsonreal.ultra.stream-mt8` x0.380 [0.358..0.402] n=2 (2,633,211 vs 2,630,970 B, +0.085%). A focused `random.balanced` run reads `random.balanced.stream-mt8` 3678 vs 1028 MiB/s, x0.272 [0.249..0.318] n=7 (33,555,206 vs 33,555,209 B), no longer the R139 snapshot's x2.036 deficit after the R151 raw-block delivery.

### Dictionary small cells

`dictprobe ab` on the merged tree against the zstd crate's CDict-attached compressor, 110 KiB formatted dictionary, 5 interleaved rounds of 20,000-30,000 calls (L1) and 8,000-12,000 calls (L3).

| cell | zstdx µs | zstd µs | x | zstdx bytes | zstd bytes |
|---|---:|---:|---:|---:|---:|
| json 1K L1 | 4.72 | 1.38 | 3.432 | 223 | 232 |
| json 1K L3 | 4.08 | 1.65 | 2.479 | 238 | 237 |
| json 4K L1 | 8.70 | 4.45 | 1.957 | 750 | 860 |
| json 4K L3 | 8.49 | 5.38 | 1.578 | 870 | 867 |
| text 1K L1 | 5.29 | 2.11 | 2.511 | 581 | 754 |
| text 1K L3 | 5.94 | 2.86 | 2.078 | 548 | 731 |
| text 4K L1 | 9.07 | 4.45 | 2.037 | 1,132 | 1,302 |
| text 4K L3 | 8.74 | 5.44 | 1.607 | 976 | 1,209 |

The fast/dfast attach cut the per-call time to the R154-R155 landing's figures; the remaining 1.6-3.4x gap to CDict is per-call setup and entropy/emit overhead rather than the copied search tables. The chain, row, BtLazy and opt dictionary rows still copy their seed-image tables (the R155-E residue).

### Decode controls

`matrix --mode dec-st --parallel 1 --budget-ms 200` reads 28 cells over json/text/skewed zst1/3/9/19, random.zst3 and zeros.zst3: every cell is ahead of the zstd crate, from x0.567 (`skewed.zst1.stream`) to x0.996 (`random.zst3.bulk`), with `json.zst3.stream` x0.802, `text.zst3.stream` x0.797 and `skewed.zst9.bulk` x0.783. `matrix --mode dec-mt --budget-ms 200` keeps the MT scaling: `json.zst3` 1.31x/1.52x/1.59x ours ST at mt2/mt4/mt8 (1.55x/1.80x/1.88x the zstd stream reference), `text.zst3` 1.11x/1.37x/1.50x/1.61x at mt2..mt16 (1.41x/1.75x/1.92x/2.05x the reference), `skewed.zst9` 1.29x/1.54x/1.45x/1.50x (1.87x/2.24x/2.11x/2.18x), `random.zst3` 0.97x/1.00x/0.99x/0.92x (1.08x/1.12x/1.11x/1.02x).

## Remaining deficit ranking

Wall cells at or above parity (`x >= 1` medians in at least one session), largest first:

| cell | x | n | bytes vs zstd |
|---|---:|---:|---|
| dll32.fastest.stream-mt8 | 1.478 | 6 | -67.382% |
| textreal.fastest.bulk-st | 1.422 | 3 | -0.926% |
| text.fastest.bulk-st | 1.376 | 3 | -2.298% |
| dll100.fastest.stream-mt8 | 1.347 | 3 | -49.764% |
| textreal.fastest.stream-st | 1.295 | 3 | -0.900% |
| text.fastest.stream-st | 1.272 | 3 | -2.207% |
| jsonreal.fastest.bulk-st | 1.185 | 5 | -0.694% |
| text.opt.stream-mt8 | 1.034-1.179 | 3 | +0.711% |
| json.fastest.stream-st | 1.103 | 5 | -4.786% |
| textreal.balanced.bulk-st | 1.098 | 3 | -0.523% |
| json.fastest.bulk-st | 1.094 | 5 | -4.785% |
| dll100.best.stream-mt8 | 1.093 | 2 | -16.778% |
| jsonreal.fast.bulk-st | 1.090 | 5 | -0.183% |
| text.ultra.stream-mt8 | 0.991-1.030 | 3 | -0.042% |
| textreal.best.bulk-st | 1.019 | 2 | -0.096% |

Byte deficits (our frame larger than libzstd's), largest first from the measured cells: `jsonreal.opt.stream-mt8` +1.823% (2,802,742 vs 2,752,562 B, +50,180 B), `textreal.opt.stream-mt8` +1.186% (9,453,783 vs 9,342,973 B, +110,810 B), `textreal.opt.bulk-st` +0.734% (9,410,389 vs 9,341,776 B), `textreal.opt.stream-st` +0.723%, `text.opt.stream-mt8` +0.711% (575,968 vs 571,904 B), `text.opt.bulk-st` +0.682%, `text.balanced.bulk-st` +0.331%, `textreal.best.stream-mt8` +0.290%, `jsonreal.opt.bulk-st` +0.253%, `text.best.bulk-st` +0.208%, `json.opt.bulk-st` +0.125%, `jsonreal.opt.stream-st` +0.195% and `jsonreal.ultra.stream-mt8` +0.085%. The two real-payload opt stream-mt8 cells carry the recorded MT-minus-ST job-head residues: `jsonreal.opt` adds 44,056 B over its ST frame and `textreal.opt` adds 43,391 B. Every dll cell is 12.7 to 67.4 percent denser than libzstd, the measured skewed rows are at or under the reference size, and random/zeros keep their recorded zero-byte deltas.

## Top structural candidates for R156

1. Fastest-row single-thread prose/real spine. `textreal.fastest.bulk-st` x1.422 and `text.fastest` x1.376, with `jsonreal.fastest` x1.185 and `json.fastest` x1.094, carry the round's largest non-MT wall deficits while emitting 0.7 to 4.8 percent fewer bytes. R155 lane H refused the covered-fill stride and block-hash forms on this row; the R146/R152 census still prices the reopen at a spine that removes at least 7.7 instructions per probed position at the current register allocation or a covered fill at 3 instructions per insert, because the cell converts Ir at 0.4 to 0.5 percent wall per percent Ir.
2. dll streaming Fastest and Best MT. `dll32.fastest.stream-mt8` x1.478 (1190 vs 1577 MiB/s) and `dll100.fastest.stream-mt8` x1.347 (1378 vs 1640) remain after lane A's seed-scan cut; lane A's residue is the per-job gate replay (about 1.15 ms/job) and the R141/R151 open capture lattice, while the far-only fixtures pin the gate replay. `dll100.best.stream-mt8` x1.093 (75 vs 82 MiB/s) is the last Best-tier wall deficit after D and F closed the bulk-st cell (`dll100.best.bulk-st` x0.907); its residual is the job-body compare volume (`r146-dll100-best-body-wall`).
3. Open opt/ultra real-shape bytes. `jsonreal.opt.stream-mt8` is the largest measured byte deficit at +1.823% (2,802,742 vs 2,752,562 B) at x0.309, and `textreal.opt.stream-mt8` is +1.186% (9,453,783 vs 9,342,973 B) at x0.392; their MT-minus-ST gaps reproduce the recorded job-head residues (44,056 and 43,391 B against the recorded 44,059 and 43,394 B), while the ST rows add +0.195% (jsonreal.opt) and +0.723% (textreal.opt). `text.opt.stream-mt8` is +0.711% bytes with wall near parity after G (quiet x1.034, same-session A/B merged 1.117 over base), `text.opt.bulk-st` +0.682% at x0.680 and `textreal.opt.bulk-st` +0.734% at x0.789. R152's reach head fill was refused on wall, so the reopen needs a cheaper reach-candidate source or a job-head schedule that moves the bytes without breaking the 2 percent wall bar.
4. Dictionary small-call floor. The L1/L3 1K/4K calls sit 1.6 to 3.4x above libzstd's CDict attach (4.08-9.07 µs vs 1.38-5.44 µs); the fast/dfast table copy is gone, leaving per-call setup, seed restore and entropy/emit work as the cost, plus the still-copied chain/row/BtLazy/opt images for the levels outside the attach gate. The text 4K L3 cell is the narrowest gap at x1.607 and the json 1K L1 the widest at x3.432.
5. Balanced prose row. `textreal.balanced.bulk-st` x1.098 at -0.52% bytes and `textreal.best.bulk-st` x1.019 remain the only sub-opt prose ST walls above parity besides the Fastest row; the balanced row's 12-15 level siblings stay inside the spread, so a candidate must move the level-9 row-twin head or fill without a byte regression.

## Reproduce

```bash
flock -s /tmp/myflock.lock target/release/zstdx-bench dump --all-levels /tmp/r155-merged-bulk
flock -s /tmp/myflock.lock target/release/zstdx-bench dump --stream --all-levels --workers 4 --parallel 6 /tmp/r155-merged-stream
flock -x /tmp/myflock.lock target/release/zstdx-bench matrix --mode enc-st --parallel 1 --shape json,text,skewed,jsonreal,textreal --file bench/big/dll32.raw --file bench/big/dll100.raw --level fastest,fast,balanced,best,opt,ultra --budget-ms 200
flock -x /tmp/myflock.lock target/release/zstdx-bench matrix --mode enc-stream --mt-workers 8 --parallel 1 --shape textreal --file bench/big/dll32.raw --file bench/big/dll100.raw --level fastest,best,opt,ultra --budget-ms 200
flock -x /tmp/myflock.lock target/release/zstdx-bench matrix --mode dec-st --parallel 1 --budget-ms 200
flock -x /tmp/myflock.lock target/release/zstdx-bench matrix --mode dec-mt --budget-ms 200
```

Base binary: `zstdx-bench-base` at `/root/programs/fork/zstdx-targets/r155-l/zstdx-bench-base` (fresh `e1cb1c68` build, full bulk and stream dumps byte-identical to the recorded r155-a base dumps). Merged binary: `zstdx-bench-merged` (`f58e66fd`).
