# Performance Snapshot (2026-12-07)

This page summarizes the 2026-12-07 measurement pass at f81b654d, two rounds of landings after the 2026-11-30 release pass, run on one machine, one corpus and the same flags on both sides under the shared lock, as individual sections rather than one `pass.sh all` invocation. The comparison target is the zstd crate's zstd-sys 2.2.0 binding over libzstd 1.6.0 with zstdmt, and the ladder pairs fastest, fast, balanced, best, opt and ultra against libzstd levels 1, 3, 9, 13, 17 and 19. Raw tables, provenance and per-chunk commands are in [matrix.md](matrix.md), including the full numeric 1-22 ladder, the small-payload table and the real-corpus tables. Throughout this page x is our time divided by the reference time, so values below 1 mean we are faster, and speeds are MiB/s of raw input.

The pass covers the window since the 2026-11-30 release pass: the R131 round's compare-run first-word prime, the fastest scan's entry-domain candidate resolve, the tree descent's distance-domain resolve and its entry-domain bound checks, the balanced row's candidate buffer starting uninitialized, the pledged publisher's single-scan segment, the retired generation's uncovered-page release, the DUBT null-link reject, the dictionary-frame checksum fix, and the R132 round's balanced-row cold-start head cut with the shared row strip's pre-build phases. Every size in the pass reproduces R132's recorded byte identity: the moved frames are the level-9 balanced row's alone, at the head cut's priced +2.53 percent on `text` and +0.058 and +0.080 percent on jsonreal and textreal.

Caveats for reading every table. The encode single-thread cells ran at `--parallel 1` instead of the 2026-11-30 pass's width 2, so their absolutes read higher and x is the comparable column; both encode single-thread sections ran twice, and the cells whose two runs disagree by 10 percent or more are named where they appear. The host carried the round's other lanes' compiles, so the load average ran 1.0 to 9.8 inside 32 cores. The toolchain moved within the 1.102.0 nightly line to 2026-12-01, and the reference side is byte-flat against R130. Noise runs ±10% between sessions, and a cell that stops at n of 2 to 6 carries a wide x range. Two cells do not reproduce their 2026-11-30 x from a landing: textreal.best and dll100.fastest read moved against the release tree while a same-session A/B puts our side 3.9 and 3.1 percent ahead of it, so their move is cross-session reference drift, recorded in [matrix](matrix.md).

## Headline results

The head cut is the pass's one size move and its largest speed move, because the head was a third of the balanced encode. Text.balanced reads x0.44 bulk single-threaded against 0.90 at 3377 MiB/s against 1807, x0.52 streaming against 1.06, x0.37 on the numeric ladder at level 9 against 0.89 and x0.50 on the stream ladder against 1.03, for +2.53 percent size on the generated `text` shape. On the real axes the same cut is nearly free: jsonreal.balanced reads 2,829,985 B for +0.058 percent at x1.04 against 1.11, and textreal.balanced 10,388,175 B for +0.080 at x1.24 against 1.40. The shared row strip's pre-build phases recovered the MT cell the cut left larger: text.balanced.mt8 reads 1078 MiB/s at x1.09 against 980 at 1.23.

The ratio sweep holds **+9.45%** over 120 cells, from +9.51%, with three moved cells and every other byte identical to the 2026-11-30 pass. The real-axis sweep holds +1.90% against +1.91%, with six moved cells at the same three-by-two balanced row.

Decode is unmoved, as its landings are: single-thread reads x0.83 to 1.02 bulk and 0.88 to 1.02 stream on json, text and skewed, dll100 0.95 to 1.01 bulk and 0.96 to 1.01 stream, jsonreal 0.98 to 1.02 and textreal 0.88 to 0.96. MT decode scales json.zst3 to 1.83 times the zstd stream reference at mt16, dll100 to 1.89, skewed.zst9 to 2.44 at mt8, and the real payloads to 1.47 on jsonreal and 1.97 on textreal at mt16. The multi-frame payloads scale 2.90 to 3.20 times single-thread.

The best tier's cells read json.best x0.37 and x0.44 across the two runs against 0.41, jsonreal.best 1.15 and 1.19 against 1.22, textreal.best 2.04 and 2.06 against 1.81 at the reference drift recorded above, and skewed.best 0.015 to 0.025. Dll100.best reads 1.08 and 1.10 against 1.17 at 19,565,854 B. The fastest rows read jsonreal.fastest 1.30 and textreal.fastest 1.82 against 1.33 and 1.86, the entry-domain scan resolve's own +1.1 and +0.8 percent inside the session's spread. The full 1-22 ladder holds its shape outside text's level 9 row: json 13-15 at x0.20 to 0.41, skewed 13-15 at 0.01 to 0.05, random levels 17-19 at 2144 to 3398 MiB/s at byte-exact ratio, zeros at 0.00 to 0.22.

## Decode single-thread

Throughput is MiB/s of raw data for bulk decode and streaming decode with 64 KiB pulls. x is our time divided by zstd's time, so below 1 means we are faster. The harness spread is at most ±0.01 on every cell.

| file | bulk ours | bulk zstd | bulk x | stream ours | stream zstd | stream x |
|---|---:|---:|---:|---:|---:|---:|
| json.zst1 | 2263 | 2127 | 0.94 | 2152 | 2036 | 0.95 |
| json.zst3 | 2067 | 1864 | 0.90 | 1852 | 1728 | 0.93 |
| json.zst9 | 2441 | 2220 | 0.91 | 2129 | 2010 | 0.94 |
| json.zst19 | 2650 | 2523 | 0.95 | 2571 | 2512 | 0.98 |
| text.zst1 | 7492 | 6639 | 0.89 | 7403 | 7374 | 1.00 |
| text.zst3 | 9732 | 9132 | 0.94 | 10995 | 11011 | 1.00 |
| text.zst9 | 10210 | 9820 | 0.96 | 11945 | 12025 | 1.01 |
| text.zst19 | 10215 | 9797 | 0.96 | 11941 | 12138 | 1.02 |
| skewed.zst1 | 3169 | 3065 | 0.97 | 3067 | 2701 | 0.88 |
| skewed.zst3 | 1651 | 1583 | 0.96 | 1575 | 1506 | 0.96 |
| skewed.zst9 | 961 | 797 | 0.83 | 818 | 717 | 0.88 |
| skewed.zst19 | 2921 | 2973 | 1.02 | 2751 | 2683 | 0.98 |
| random.zst3 | 8991 | 8929 | 0.99 | 11031 | 8931 | 0.81 |
| zeros.zst3 | 12279 | 11335 | 0.93 | 12862 | 12877 | 1.00 |
| dll100.zst1 | 1497 | 1519 | 1.01 | 1451 | 1465 | 1.01 |
| dll100.zst3 | 1735 | 1670 | 0.96 | 1673 | 1627 | 0.97 |
| dll100.zst9 | 2145 | 2039 | 0.95 | 2035 | 1973 | 0.97 |
| dll100.zst19 | 1845 | 1746 | 0.95 | 1780 | 1717 | 0.96 |
| multi.zst3 | 3236 | 3027 | 0.94 | 3265 | 3077 | 0.94 |

Every cell sits within 0.05 of its 2026-11-30 x, and the widest is skewed.zst1.stream at 0.93 to 0.88. Skewed.zst9 stays the widest win at 0.83 bulk and 0.88 stream, random.zst3.stream the widest stream win at 0.81, and skewed.zst19 the one cell at or above parity at 1.02 bulk. The dll100 bulk band reads 0.95 to 1.01 and the stream band 0.96 to 1.01. The jsonreal stream band reads 0.99 to 1.02 across every pull, textreal 0.89 to 0.96, the dll100 rows 0.96 to 1.02 and the multi payload 0.94 to 0.95. The remaining FSE-build residue and the copy-loop lumps are in [dec-gap](dec-gap.md).

## Encode single-thread bulk

Throughput and ratio are per shape, with checksums off on both sides. The tier column names the ladder tier and the pairing is 1, 3, 9, 13, 17 and 19 against libzstd. x is our time divided by zstd's, so below 1 means we are faster. These cells ran serially, so their MiB/s are serial readings.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 666 | 6.41 | 806 | 6.11 | 1.21 |
| fastest | text | 10647 | 309.23 | 7721 | 308.94 | 0.71 |
| fastest | skewed | 2414 | 2.00 | 1144 | 2.00 | 0.46 |
| fastest | random | 2054 | 1.00 | 1854 | 1.00 | 0.90 |
| fastest | zeros | 46987 | 32577.12 | 9980 | 32171.08 | 0.21 |
| fastest | dll100 | 543 | 4.36 | 514 | 2.19 | 0.95 |
| fast | json | 403 | 5.30 | 419 | 5.29 | 1.09 |
| fast | text | 9178 | 333.03 | 6245 | 332.90 | 0.67 |
| fast | skewed | 199 | 1.92 | 218 | 1.92 | 1.10 |
| fast | random | 2106 | 1.00 | 1790 | 1.00 | 0.86 |
| fast | zeros | 46942 | 32577.12 | 8502 | 32171.08 | 0.18 |
| fast | dll100 | 430 | 4.98 | 420 | 3.40 | 0.98 |
| balanced | json | 87 | 7.20 | 75 | 5.95 | 0.77 |
| balanced | text | 3377 | 375.18 | 1508 | 378.41 | 0.44 |
| balanced | skewed | 1354 | 2.00 | 52 | 1.84 | 0.04 |
| balanced | random | 2148 | 1.00 | 1315 | 1.00 | 0.62 |
| balanced | zeros | 30229 | 32577.12 | 1738 | 32201.95 | 0.06 |
| balanced | dll100 | 150 | 5.36 | 146 | 4.62 | 0.97 |
| best | json | 55 | 7.24 | 21 | 6.10 | 0.37 |
| best | text | 951 | 386.06 | 571 | 385.90 | 0.59 |
| best | skewed | 420 | 2.00 | 6 | 1.84 | 0.01 |
| best | random | 2102 | 1.00 | 214 | 1.00 | 0.10 |
| best | zeros | 31307 | 32577.12 | 633 | 32171.08 | 0.02 |
| best | dll100 | 33 | 5.36 | 36 | 4.67 | 1.08 |
| opt | json | 8 | 7.48 | 6 | 7.49 | 0.79 |
| opt | text | 937 | 408.84 | 424 | 410.11 | 0.45 |
| opt | skewed | 3 | 2.00 | 3 | 2.00 | 0.89 |
| opt | random | 2194 | 1.00 | 10 | 1.00 | 0.01 |
| opt | zeros | 42740 | 32577.12 | 829 | 32201.95 | 0.02 |
| opt | dll100 | 15 | 6.03 | 12 | 5.06 | 0.80 |
| ultra | json | 2 | 7.42 | 2 | 7.42 | 0.84 |
| ultra | text | 461 | 414.12 | 225 | 413.98 | 0.49 |
| ultra | skewed | 2 | 2.00 | 2 | 2.00 | 0.92 |
| ultra | random | 2159 | 1.00 | 7 | 1.00 | 0.00 |
| ultra | zeros | 42648 | 32577.12 | 596 | 32201.95 | 0.01 |
| ultra | dll100 | 9 | 6.32 | 8 | 5.28 | 0.90 |

The balanced row carries the pass's move: text.balanced at x0.44 against 0.90 and 3377 against 1807 MiB/s on the 2.53 percent larger frame, while json.balanced holds at 0.77 against 0.75 because json's 39-symbol head stays on the stock chain row whose row-9 head gate is inert. Text.fastest and text.fast read 0.71 and 0.67 against 0.67 and 0.58 on spreads of 0.61 to 0.95 and 0.46 to 0.98, and their second runs read 0.62 and 0.56, so neither carries a verdict. The opt and ultra rows hold the v0.7.1 family's gains at byte-identical output: json.opt 0.79, json.ultra 0.84, text.opt 0.45, text.ultra 0.49, dll100.opt 0.80 and dll100.ultra 0.90. We stay denser or at parity on json and text at every level, skewed wins everywhere, random and zeros tie or win, and dll is denser at every tier, dll100 balanced at 19,570,844 B against zstd's 22,701,602, 13.8 percent smaller, best 12.9, opt 16.1 and ultra 16.6.

The real axis reads jsonreal fastest x1.30, balanced 1.04 at +10.94 percent size, best 1.15 at +12.20, and textreal fastest 1.82, balanced 1.24, best 2.04. Jsonreal.ultra reads 0.81 and textreal.opt 0.80. The balanced cells' x moves from 1.11 and 1.40 against R130 are the head cut's own lane A/Bs (x1.103 and x1.069) plus the session's at the two-run spread recorded in [matrix](matrix.md).

## Encode multi-thread bulk

Throughput is MiB/s at 8 workers with a cold pool per call on both sides. x is our time divided by zstd's at the same worker count.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 3794 | 6.38 | 4020 | 6.11 | 1.10 |
| fastest | text | 20235 | 309.15 | 10810 | 39.78 | 0.54 |
| fastest | skewed | 3959 | 2.00 | 3150 | 2.00 | 0.79 |
| fast | json | 2268 | 5.30 | 967 | 5.31 | 0.42 |
| fast | text | 11783 | 332.94 | 2009 | 189.16 | 0.17 |
| fast | skewed | 1126 | 1.92 | 608 | 1.92 | 0.54 |
| balanced | json | 410 | 7.19 | 198 | 5.95 | 0.48 |
| balanced | text | 1078 | 375.11 | 1172 | 378.30 | 1.09 |
| balanced | skewed | 700 | 2.00 | 117 | 1.84 | 0.17 |

Text.balanced reads 1078 MiB/s at x1.09 against 980 at 1.23, the shared strip pre-build's +5.0 percent on the lane's locked A/B landing as +10 percent pass to pass, and mt16 reads 1055 at 1.12 against 992 at 1.24. Json.fastest.mt8 at x1.10 sits inside its 0.95 to 1.65 band across passes. Text.fastest.mt8 reads 20235 MiB/s at 0.54, text.fast 0.17 and skewed.balanced 0.17, so every other cell stays ahead, and zstd's warm-pool json.fast mt16 reference reads 1556 to 1577 MiB/s against the 2026-11-30 pass's 1539.

## Streaming encode

Throughput uses 64 KiB pulls and interleaved medians, with single-thread and MT8 columns from one run over the corpus, the real payloads and dll100. x is our time divided by zstd's at the same mode. This run is the README stream-mt8 figure's data source.

| cell | ST ours | ST zstd | ST x | MT8 ours | MT8 zstd | MT8 x |
|---|---:|---:|---:|---:|---:|---:|
| json.fastest | 646 | 744 | 1.15 | 3583 | 1746 | 0.48 |
| json.fast | 453 | 429 | 0.95 | 2336 | 389 | 0.17 |
| json.balanced | 151 | 98 | 0.65 | 384 | 111 | 0.29 |
| json.best | 75 | 29 | 0.39 | 358 | 51 | 0.14 |
| json.opt | 7 | 5 | 0.74 | 32 | 7 | 0.21 |
| json.ultra | 3 | 2 | 0.89 | 12 | 3 | 0.27 |
| text.fastest | 6818 | 1700 | 0.25 | 7900 | 3812 | 0.48 |
| text.fast | 6556 | 5048 | 0.77 | 5940 | 1614 | 0.27 |
| text.balanced | 3093 | 1594 | 0.52 | 1247 | 938 | 0.76 |
| text.best | 1001 | 874 | 0.87 | 248 | 306 | 1.24 |
| text.opt | 876 | 405 | 0.46 | 760 | 361 | 0.48 |
| text.ultra | 470 | 246 | 0.52 | 361 | 233 | 0.65 |
| jsonreal.fastest | 815 | 1003 | 1.23 | 1198 | 1865 | 1.56 |
| jsonreal.fast | 751 | 737 | 0.98 | 1096 | 602 | 0.55 |
| jsonreal.balanced | 205 | 195 | 0.95 | 441 | 196 | 0.44 |
| jsonreal.best | 33 | 42 | 1.26 | 96 | 74 | 0.78 |
| jsonreal.opt | 14 | 12 | 0.81 | 59 | 14 | 0.24 |
| jsonreal.ultra | 7 | 6 | 0.81 | 25 | 7 | 0.27 |
| textreal.fastest | 252 | 425 | 1.69 | 625 | 1410 | 2.25 |
| textreal.fast | 257 | 251 | 0.98 | 617 | 246 | 0.40 |
| textreal.balanced | 56 | 63 | 1.14 | 109 | 128 | 1.20 |
| textreal.best | 6 | 11 | 1.88 | 25 | 21 | 0.85 |
| textreal.opt | 5 | 4 | 0.76 | 18 | 5 | 0.30 |
| textreal.ultra | 3 | 3 | 0.97 | 10 | 4 | 0.36 |
| dll100.fastest | 504 | 497 | 0.98 | 1011 | 1919 | 1.88 |
| dll100.fast | 435 | 393 | 0.91 | 841 | 412 | 0.49 |
| dll100.balanced | 148 | 131 | 0.89 | 160 | 201 | 1.25 |
| dll100.best | 29 | 30 | 1.05 | 51 | 84 | 1.66 |
| dll100.opt | 14 | 11 | 0.78 | 51 | 24 | 0.47 |
| dll100.ultra | 9 | 9 | 0.95 | 27 | 17 | 0.63 |

The head cut owns the corpus streaming move: text.balanced reads 3093 MiB/s at x0.52 against 1501 at 1.06. Json.best reads x0.39 single-threaded and 0.14 at mt8, the near verdict holding through the streaming path. Text.best.stream-mt8 reads 1.24 on an n=4 draw of 0.861 to 1.944 against the 2026-11-30 pass's 1.51 on a 0.75 to 1.73 draw, text.ultra.stream-mt8 0.65 on a 0.53 to 0.91 draw, and text.opt.stream-mt8 0.48; both of the deep cells stay bimodal. On the real payloads the fast tiers read at parity single-threaded, the deep tiers ahead on jsonreal opt and ultra at 0.81, and textreal's fastest and balanced trail at 1.68 and 1.14. Dll100 stream-mt8 leads at fast 0.49, opt 0.47 and ultra 0.63 and trails at fastest 1.88, balanced 1.25 and best 1.66.

## Decode multi-thread scaling

Fixtures are the same files as in the single-thread table, and throughput is MiB/s at 1, 2, 4, 8 and 16 workers. The reference column is zstd's single-thread streaming decode, because libzstd has no MT decode, so the scaling columns have no zstd counterpart. The dll row comes from `files --threads`.

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| json.zst3 | 2038 | 1739 | 2645 | 2979 | 3176 | 3182 |
| text.zst3 | 11871 | 11054 | 11739 | 11689 | 11709 | 11671 |
| skewed.zst9 | 887 | 711 | 1097 | 1632 | 1737 | 1696 |
| random.zst3 | 9719 | 8942 | 9636 | 9692 | 9707 | 9156 |
| dll100.zst3 | 1732 | 1627 | 2441 | 2863 | 3077 | 3074 |

Json mt16 reads 1.83 times the reference and 1.56 times its own single-thread, dll100 1.89 and 1.77, skewed 1.96 times single-thread and 2.44 times the reference at mt8, text flat at 0.98 and random at 0.94 to 1.00. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 (`todograph show 1`).

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 | 3041 | 2869 | 3829 | 4216 | 4320 | 4210 |
| textreal.zst3 | 1634 | 1305 | 1925 | 2237 | 2511 | 2567 |

Jsonreal mt16 reads 1.47 times the reference and textreal 1.97, against the corpus cells' 0.98 to 2.44 band. The multi-frame payloads scale at 2.90 to 3.20 times single-thread at mt16 in the [matrix](matrix.md) files-multi table, and the two-domain payload at 1.62.

## Compression-ratio sweep

The sweep runs `zstdx-bench ratio` on 5 shapes, 6 tiers, bulk and stream modes and single-thread and 4-worker MT, one deterministic pass per cell with checksums off. The delta is ours over zstd's ratio minus 1, aggregated as a geo-mean, and every cell is roundtrip-gated. The geo-mean over 120 cells is **+9.45%**, from the 2026-11-30 pass's +9.51%, on three moved cells. By mode it reads bulk single-thread +2.15%, bulk MT +11.82%, stream single-thread +12.20% and stream MT +11.95%. By shape it reads json +7.05%, text +39.84%, skewed +2.78%, random plus or minus zero and zeros +2.06%. The losing set at identical bytes is text.opt at -0.29 to -0.31 percent, json.opt bulk-st at -0.13% and stream-st at -0.11%, json.fast MT at -0.12% to -0.14%, skewed.opt at -0.06% and skewed.ultra at -0.03 to -0.05%, and the head cut makes text.balanced.bulk-st the worst cell of the sweep at -0.85 percent. The sweep ran its stock parallel-16 schedule in 87.3 s. Details are in the [matrix](matrix.md) ratio sections.

## Real-corpus record

The 48-cell ratio sweep reads a geo-mean of **+1.90%**, jsonreal **+3.49%** and textreal **+0.35%**, from the 2026-11-30 pass's +1.91%. The best row is the strongest tier at +8.06 to +8.51 percent by mode, +13.74 on jsonreal's bulk-mt cell, and jsonreal.best.stream-mt stays at 2,754,919 B. Six cells moved, all of them the head cut's on the balanced row: jsonreal reads +10.94 bulk-st, +10.84 bulk-mt and +11.01 stream-st against +11.01, +10.91 and +11.08, and textreal +0.53, +0.10 and +0.55 against +0.61, +0.18 and +0.63. The stream-MT cells hold their bytes, so textreal.balanced.stream-mt stays the worst recorded cell at -2.30 percent, the un-ported stream-side storage substitution tracked as todograph item 42, and jsonreal.balanced.stream-mt stays at +0.89.

Decode reads jsonreal at x0.98 to 1.02 on every cell and pull and textreal at 0.88 to 0.96, and dll100 at 0.95 to 1.01. The MT rows scale jsonreal.zst3 to 1.47 and textreal.zst3 to 1.97 times the zstd stream reference at mt16. The stream ladder covers all five payloads and feeds the README encode figure, with 107 of its 110 frames byte-identical and only the level-9 balanced row moved. The bulk-MT real axes stay unrecorded: the matrix tool routes raw payloads through the enc-st, enc-stream and enc-feed modes only.

## Open and closed deficits

Each row names a measured deficit and its status in this pass. The x figures are wall-time ratios, so values below 1 mean we are faster.

| Deficit | Status in this pass |
|---|---|
| text.balanced bulk-MT speed | Closed on 2026-12-07 by the shared row strip's pre-build phases (2a824c43). The cell reads 1078 MiB/s at x1.09 against the 2026-11-30 pass's 980 at 1.23 and mt16 1055 at 1.12 against 992 at 1.24. The build's serialization is what no adoption form moves, and the frame is now 2.53 percent larger through the head cut, priced and kept in [matchers](perf/matchers.md) |
| Balanced-row speed and ratio | The cold-start head cut (fdfa959d) moves the row to x0.44 bulk, 0.52 stream and 0.37 on the numeric ladder at level 9 against 0.90, 1.06 and 0.89, at +2.53 percent size on `text` and +0.058 and +0.080 percent on jsonreal and textreal, which is the ladder's only head and the round's one accepted trade. The Best tier's probe band was priced and kept at +0.36/+0.0096/+0.0079 percent size for wall flat in every real cell and control, so no row outside 9 trades a head |
| Best-tier core | Held. Json.best reads x0.37 and 0.44 across the two runs against 0.41, jsonreal.best 1.15 and 1.19 against 1.22, and dll100.best 1.08 and 1.10 against 1.17 at 19,565,854 B. The R131 compare prime and both R132 descent resolves land inside these cells' spreads, priced at -5.17, -3.83, -3.32 and -2.29 percent on the lanes' own locked A/Bs |
| textreal.best | The cell reads x2.04 and 2.06 against the 2026-11-30 pass's 1.81 on a reference that reads 14 MiB/s at level 13 against 10, while a same-session A/B puts this tree 3.9 percent ahead of the release tree. The round's three landings read -3.83, -2.29 and -1.1 percent on the cell, so the pass-to-pass x move is reference-side drift and the cell's real position sits at the R131 round-opening reading of x2.14 minus those landings |
| Decode single-thread on compressible shapes | Holds. x0.83 to 1.02 bulk and 0.88 to 1.02 stream on json, text and skewed, the dll100 band 0.95 to 1.01 bulk and 0.96 to 1.01 stream, with the attribution in [dec-gap](dec-gap.md) |
| json opt and ultra | Hold at unchanged bytes: opt x0.79 bulk and 0.74 stream, ultra 0.84 and 0.89, dll100.opt 0.80 at 16.1 percent fewer bytes |
| json.fastest | x1.21 single-thread in this run and 1.10 at mt8, inside the cells' spreads. The steady scan loop's branch-mispredict budget sets a realistic ceiling of about x1.3 to 1.4, and the entry-domain candidate resolve bought +1.1 percent on jsonreal.fastest, [matchers](perf/matchers.md) |
| dll100.fastest | The cell reads x0.95 and 0.98 against 1.02, and a same-session A/B against the 2026-11-30 tree reads dll100 l1 0.3765 s against 0.3885, so our side is 3.1 percent faster than the tree that recorded 1.02. The pass-to-pass movement is not a regression |
| MT decode scaling | Json mt16 1.83 times the reference, dll100 1.89, skewed 1.96 times single-thread and 2.44 times the reference at mt8, text flat at 0.98, the real payloads 1.47 on jsonreal and 1.97 on textreal, and the multi-frame payloads 2.90 to 3.20 times single-thread. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 |
| dll100 balanced | x0.97 in this run at -13.8% size, with best 1.08, opt 0.80 and ultra 0.90. The chain chase remains, with its differential attribution in [enc-dll-gap](enc-dll-gap.md) |
| text single-thread stream fastest and fast | The cells read 6818 and 6556 MiB/s at x0.25 and 0.77, matching the pooled capacity shrink's closed form; the mechanism stays in the [workflow pitfalls](../pitfalls/workflow/measurement.md) |
| Balanced-row layout lottery | Dormant in every section: text.balanced reads 0.44 and 0.36 on the two bulk runs, 0.52 streaming and 1.09 at mt8, with no solo-median carry. The family's record and trigger stay in the [workflow pitfalls](../pitfalls/workflow/measurement.md) |
| Small-payload level 9 | Held, and the row is todograph item 4's closed floor rather than a fresh finding. The cells read json at x1.10, 0.95, 0.67 and 1.01 and text at 1.72, 1.46, 2.73 and 1.01 over 1K, 4K, 64K and 1M: text's 64K cell sits at the bottom of its recorded 2.76 to 2.86 spread, its 1K cell reads 0.09 faster than the recorded 1.80, and the json cells match to 0.01, at deterministic sizes under the dump gates |
| Fast-row screen tax on compressible-flat data | Random fastest and fast read x0.90 and 0.86, zeros 0.21 and 0.18, and skewed chain rows at or below 0.06. Every cell still wins |
| Ratio residues | Json.opt at -0.11 to -0.13% and text.opt stream-mt at -0.31% from the fill-descent cut inside its +0.5 percent bar, json.fast MT at -0.12% to -0.14%, skewed.opt at -0.06% and skewed.ultra at -0.03 to -0.05%, plus the head cut's text.balanced.bulk-st at -0.85%, all at the recorded exact bytes |
| dll100 streaming-MT encode | Stream-mt8 trails libzstd-mt8 at three of six tiers: fastest x1.88, balanced 1.25 and best 1.66; leads at fast 0.49, opt 0.47 and ultra 0.63. Zstd's 1919 MiB/s fastest headline buys 48 MB of output against our 24 MB here, so the two run at different output sizes |
| Real-corpus stream-side storage substitution | The balanced row's stream-mt cells stay at +0.89% on jsonreal and -2.30% on textreal, the un-ported stream side of the plain-lattice substitution, with the reach-band history forms in [mt-stream](../perf/mt-stream.md) and the record tracked as todograph item 42 |
| Placement-phase regressions | Closed class since 2026-10-25: the R32 two-copy entry stub in `count_run` pins the loop head's phase. The R131 compare prime and the R132 descent resolves took the rounding-saturated register roll without a loss, the class's first favorable roll, and the full walk is in [matchers](../perf/matchers.md) |
