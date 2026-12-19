# Performance Snapshot (2026-12-20)

This page summarizes the 2026-12-20 v0.9.0 release pass at be90fb75, whose engine is 181e0ace's, run on one machine, one corpus and the same flags on both sides under the shared lock, as one `bash bench/pass.sh all` invocation plus manual `dec-st` and `small` runs, two serial runs of each encode single-thread section, and a rerun of the dll-bearing sections after `bash bench/gen_big.sh pinned` switched dll100 to the pinned generator. The comparison target is the zstd crate's zstd-sys 2.2.0 binding over libzstd 1.6.0 with zstdmt, and the ladder pairs fastest, fast, balanced, best, opt and ultra against libzstd levels 1, 3, 9, 13, 17 and 19. Raw tables, provenance and per-chunk commands are in [matrix.md](matrix.md), including the full numeric 1-22 ladder, the small-payload table and the real-corpus tables. Throughout this page x is our time divided by the reference time, so values below 1 mean we are faster, and speeds are MiB/s of raw input.

The pass covers the window since the 2026-12-09 pass: R135 through R158, the domain classes and body probes for the Best and Opt rows, the narrow-alphabet deep verdict, the opt and ultra MT strip fills and open dense-binary feeds, the decode table cache and uniform literal AVX2 lane, the shared sequence, literal and entropy writers, the dictionary seed tail cache and small-payload screens, and the LDM split cache. The 120-cell ratio sweep reads **+4.04%** against +4.02, and the real-axis sweep reads **+1.46%** against +1.67. Dll100 reads on the pinned generator (SHA-256 `ee6483c7...2207b`, FNV `bc104fe407703e3a`), replacing the legacy live concatenation the 2026-12-09 pass used, so dll columns are not directly cross-comparable.

Caveats for reading every table. The encode single-thread cells ran at `--parallel 1`, and both encode single-thread sections ran twice; the cells whose two runs disagree by 10 percent or more are named where they appear. The toolchain is rustc 1.102.0-nightly (3839a756d 2026-12-08), release profile with codegen-units 1. Noise runs ±10% between sessions, and a cell that stops at n of 2 to 6 carries a wide x range.

## Headline results

The real and dll deep rows are the pass's largest wall moves. Jsonreal.best reads x0.71 and 0.71 at +5.00 percent size against libzstd, down from 1.16 in the 2026-12-09 pass, and jsonreal.opt reads 0.47 and 0.47 at +1.83 percent size; textreal.best reads 0.99 and 1.00 at +0.35 percent; jsonreal.ultra reads 0.64 at +0.53. Dll100 on the pinned payload reads 31,688,820 B at fastest (33.8 percent under libzstd's 47,884,851 B), 19,610,037 B at best (9.1 percent under 21,583,033 B), and x0.79, 0.91, 0.96, 0.98, 0.72 and 0.96 by tier. The stream ladder carries the same shape: jsonreal levels 13-17 improve x by 41 to 47 percent at +1.2 to +5.4 percent size, text levels 13-15 by 33 to 35 percent, and json levels 13-15 read x0.18 to 0.36.

The ratio sweep reads **+4.04%** over 120 cells on the regenerated corpus, with bulk-st +2.25, bulk-mt +5.86, stream-st +2.22 and stream-mt +5.88 by mode and json +7.07, text +8.45, skewed +2.85, random zero and zeros +2.05 by shape. The real-axis sweep reads +1.46% against +1.67, jsonreal +2.81 and textreal +0.13; the far-domain knee moves jsonreal levels 13-18 +1.21 to +5.37 percent and keeps the best and opt cells ahead on wall.

Decode improves across the board: json reads x0.85 to 0.95 bulk and 0.80 to 0.95 stream, text 0.85 to 0.94 and 0.80 to 0.97, skewed 0.36 to 0.76 bulk and 0.25 to 0.70 stream, the pinned dll100 rows 0.90 to 0.98 bulk and 0.89 to 0.99 stream, jsonreal 0.89 to 0.95 and textreal 0.78 to 0.90. MT decode scales json.zst3 to 1.88 times the zstd stream reference at mt16, text 2.04, dll100 1.83, skewed.zst9 2.38 at mt8, and the real payloads to 1.54 on jsonreal and 2.04 on textreal at mt16. The multi-frame payloads scale 2.42 to 2.67 times single-thread.

The fastest rows still trail libzstd on prose while closing the gap: jsonreal.fastest reads 1.13 and 1.14 bulk and 1.07 stream, textreal.fastest 1.39 and 1.38 bulk and 1.27 stream, and json.fastest 1.11 bulk and 1.05 stream, against 1.24, 1.80 and 1.15 in the 2026-12-09 pass. The full 1-22 ladder holds its shape: json 13-15 at x0.18 to 0.36, skewed 13-15 at 0.02 to 0.04, random levels 17-19 at 2,203 to 3,538 MiB/s at byte-exact ratio, zeros 16,284 to 63,799 MiB/s at x0.01 to 0.18.

## Decode single-thread

Throughput is MiB/s of raw data for bulk decode and streaming decode with 64 KiB pulls. x is our time divided by zstd's time, so below 1 means we are faster. The harness spread is at most ±0.01 on every cell.

| file | bulk ours | bulk zstd | bulk x | stream ours | stream zstd | stream x |
|---|---:|---:|---:|---:|---:|---:|
| json.zst1 | 2449 | 2127 | 0.87 | 2349 | 2066 | 0.88 |
| json.zst3 | 2209 | 1886 | 0.85 | 2183 | 1742 | 0.80 |
| json.zst9 | 2564 | 2232 | 0.87 | 2530 | 2029 | 0.80 |
| json.zst19 | 2750 | 2527 | 0.92 | 2638 | 2515 | 0.95 |
| text.zst1 | 2128 | 1827 | 0.86 | 2011 | 1753 | 0.87 |
| text.zst3 | 1812 | 1533 | 0.85 | 1887 | 1510 | 0.80 |
| text.zst9 | 6240 | 5823 | 0.93 | 7117 | 6656 | 0.94 |
| text.zst19 | 7113 | 6716 | 0.94 | 8449 | 8176 | 0.97 |
| skewed.zst1 | 8534 | 3072 | 0.36 | 11335 | 2831 | 0.25 |
| skewed.zst3 | 2262 | 1579 | 0.70 | 2343 | 1508 | 0.65 |
| skewed.zst9 | 1045 | 796 | 0.76 | 1022 | 718 | 0.70 |
| skewed.zst19 | 6382 | 2963 | 0.47 | 7631 | 2692 | 0.35 |
| random.zst3 | 8922 | 8950 | 1.01 | 10889 | 8510 | 0.78 |
| zeros.zst3 | 12060 | 11388 | 0.94 | 12979 | 12907 | 0.99 |

Every cell improves or holds inside the pass bands. Skewed.zst1 is the widest win at 0.36 bulk and 0.25 stream, skewed.zst19 0.47 and 0.35, and random.zst3.stream the widest stream win among the structured rows at 0.78. The remaining FSE-build residue and copy-loop lumps are in [dec-gap](dec-gap.md).

## Encode single-thread bulk

Throughput and ratio are per shape, with checksums off on both sides. The tier column names the ladder tier and the pairing is 1, 3, 9, 13, 17 and 19 against libzstd. x is our time divided by zstd's, so below 1 means we are faster. These cells ran serially, so their MiB/s are serial readings. The `text` rows read on the regenerated corpus; dll100 rows read on the pinned payload.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 747 | 6.41 | 826 | 6.11 | 1.11 |
| fastest | text | 378 | 3.60 | 497 | 3.51 | 1.31 |
| fastest | skewed | 2875 | 2.00 | 1236 | 2.00 | 0.43 |
| fastest | random | 2215 | 1.00 | 1982 | 1.00 | 0.90 |
| fastest | zeros | 64398 | 32577.12 | 10015 | 32171.08 | 0.15 |
| fastest | dll100 | 714 | 3.31 | 563 | 2.19 | 0.79 |
| fast | json | 502 | 5.30 | 466 | 5.29 | 0.93 |
| fast | text | 366 | 4.00 | 342 | 4.00 | 0.93 |
| fast | skewed | 232 | 1.92 | 222 | 1.92 | 0.95 |
| fast | random | 2233 | 1.00 | 1925 | 1.00 | 0.85 |
| fast | zeros | 64504 | 32577.12 | 8685 | 32171.08 | 0.14 |
| fast | dll100 | 471 | 4.43 | 431 | 3.39 | 0.91 |
| balanced | json | 196 | 7.20 | 118 | 5.95 | 0.60 |
| balanced | text | 1136 | 52.23 | 765 | 52.40 | 0.67 |
| balanced | skewed | 1961 | 2.00 | 73 | 1.84 | 0.04 |
| balanced | random | 2242 | 1.00 | 1507 | 1.00 | 0.67 |
| balanced | zeros | 37226 | 32577.12 | 1748 | 32201.95 | 0.05 |
| balanced | dll100 | 206 | 5.29 | 197 | 4.83 | 0.96 |
| best | json | 92 | 7.24 | 35 | 6.10 | 0.38 |
| best | text | 294 | 54.06 | 216 | 54.17 | 0.73 |
| best | skewed | 614 | 2.00 | 13 | 1.84 | 0.02 |
| best | random | 2260 | 1.00 | 240 | 1.00 | 0.10 |
| best | zeros | 37612 | 32577.12 | 642 | 32171.08 | 0.02 |
| best | dll100 | 44 | 5.35 | 43 | 4.86 | 0.98 |
| opt | json | 9 | 7.49 | 7 | 7.49 | 0.76 |
| opt | text | 146 | 58.32 | 93 | 58.68 | 0.63 |
| opt | skewed | 2022 | 2.00 | 3 | 2.00 | 0.00 |
| opt | random | 2219 | 1.00 | 11 | 1.00 | 0.01 |
| opt | zeros | 28545 | 32577.12 | 843 | 32201.95 | 0.03 |
| opt | dll100 | 24 | 5.78 | 17 | 5.34 | 0.72 |
| ultra | json | 3 | 7.42 | 3 | 7.42 | 0.89 |
| ultra | text | 79 | 59.22 | 60 | 59.21 | 0.77 |
| ultra | skewed | 2002 | 2.00 | 2 | 2.00 | 0.00 |
| ultra | random | 2288 | 1.00 | 7 | 1.00 | 0.00 |
| ultra | zeros | 28550 | 32577.12 | 623 | 32201.95 | 0.02 |
| ultra | dll100 | 10 | 6.17 | 9 | 5.62 | 0.96 |

The two runs agree inside their spreads on every core cell, with the largest run-to-run move inside 10 percent. Json.best now reads 0.38 against 0.46 in the 2026-12-09 pass and json.balanced 0.60 against 0.78; text.best 0.73 against 1.16 and text.balanced 0.67 against 0.87. The real rows read jsonreal.best 0.71 and 0.71, jsonreal.opt 0.47 and 0.47, textreal.best 0.99 and 1.00, and dll100 0.79 to 0.98 across tiers on the pinned payload.

## Encode multi-thread bulk

Throughput is MiB/s at 8 workers with a cold pool per call on both sides. x is our time divided by zstd's at the same worker count. The `text` rows read on the regenerated corpus.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 4220 | 6.38 | 3968 | 6.11 | 0.97 |
| fastest | text | 2355 | 3.59 | 2621 | 3.51 | 1.14 |
| fastest | skewed | 3980 | 2.00 | 3212 | 2.00 | 0.80 |
| fast | json | 2610 | 5.30 | 981 | 5.31 | 0.38 |
| fast | text | 1965 | 4.00 | 813 | 4.00 | 0.41 |
| fast | skewed | 1256 | 1.92 | 605 | 1.92 | 0.48 |
| balanced | json | 493 | 7.19 | 199 | 5.95 | 0.40 |
| balanced | text | 973 | 52.23 | 664 | 32.63 | 0.68 |
| balanced | skewed | 667 | 2.00 | 116 | 1.84 | 0.17 |

Every corpus cell improves or holds against the 2026-12-09 pass: json.balanced reads 0.40 against 0.49, json.fastest 0.97 against 1.04, text.balanced 0.68 against 1.09, skewed.balanced 0.18 against 0.19, and json.fast 0.38 against 0.43. The warm-pool reference reads zstd json.fast at 1539 MiB/s at the 8-worker shape, and the 16-worker table in [matrix.md](matrix.md) reads 1621.

## Streaming encode

Throughput uses 64 KiB pulls and interleaved medians, with single-thread and MT8 columns from one run over the corpus, the real payloads and the pinned dll100. x is our time divided by zstd's at the same mode. This run is the README stream-mt8 figure's data source. The `text` cells read on the regenerated corpus.

| cell | ST ours | ST zstd | ST x | MT8 ours | MT8 zstd | MT8 x |
|---|---:|---:|---:|---:|---:|---:|
| json.fastest | 714 | 749 | 1.05 | 3727 | 1774 | 0.47 |
| json.fast | 509 | 436 | 0.86 | 2523 | 389 | 0.15 |
| json.balanced | 194 | 97 | 0.50 | 457 | 110 | 0.24 |
| json.best | 85 | 28 | 0.34 | 376 | 48 | 0.13 |
| json.opt | 8 | 5 | 0.70 | 21 | 7 | 0.31 |
| json.ultra | 3 | 2 | 0.81 | 6 | 3 | 0.49 |
| text.fastest | 380 | 469 | 1.23 | 2586 | 1514 | 0.59 |
| text.fast | 371 | 329 | 0.89 | 1958 | 308 | 0.16 |
| text.balanced | 987 | 758 | 0.77 | 891 | 424 | 0.48 |
| text.best | 248 | 184 | 0.74 | 267 | 173 | 0.62 |
| text.opt | 136 | 79 | 0.60 | 122 | 90 | 0.74 |
| text.ultra | 73 | 54 | 0.73 | 69 | 59 | 0.84 |
| jsonreal.fastest | 943 | 1009 | 1.07 | 4460 | 1872 | 0.41 |
| jsonreal.fast | 865 | 732 | 0.85 | 3044 | 626 | 0.20 |
| jsonreal.balanced | 247 | 193 | 0.78 | 754 | 201 | 0.26 |
| jsonreal.best | 58 | 38 | 0.67 | 136 | 73 | 0.53 |
| jsonreal.opt | 26 | 11 | 0.44 | 57 | 14 | 0.24 |
| jsonreal.ultra | 9 | 6 | 0.65 | 18 | 7 | 0.36 |
| textreal.fastest | 334 | 426 | 1.27 | 1921 | 1419 | 0.75 |
| textreal.fast | 276 | 250 | 0.91 | 1480 | 241 | 0.16 |
| textreal.balanced | 77 | 64 | 0.84 | 243 | 127 | 0.52 |
| textreal.best | 12 | 11 | 0.94 | 36 | 21 | 0.57 |
| textreal.opt | 6 | 4 | 0.65 | 14 | 5 | 0.39 |
| textreal.ultra | 3 | 3 | 0.83 | 6 | 3 | 0.53 |
| dll100.fastest | 701 | 531 | 0.76 | 1760 | 1974 | 1.13 |
| dll100.fast | 463 | 370 | 0.81 | 1385 | 427 | 0.30 |
| dll100.balanced | 199 | 177 | 0.88 | 357 | 252 | 0.71 |
| dll100.best | 34 | 31 | 0.94 | 78 | 66 | 0.86 |
| dll100.opt | 20 | 12 | 0.62 | 56 | 29 | 0.52 |
| dll100.ultra | 8 | 9 | 1.13 | 15 | 18 | 1.16 |

Single-thread streaming wins most cells: json.fastest 1.05, json.fast 0.86, json.balanced 0.50, json.best 0.34, json.opt 0.70 and json.ultra 0.81; text.fastest 1.23 and text.fast through ultra 0.60 to 0.89; jsonreal.fast 0.85 and its deep rows 0.44 to 0.67; dll100 fastest through best 0.76 to 0.94, opt 0.62, and ultra 1.13. At mt8 the README figure reads jsonreal fastest 0.41 against 1.58 in the 2026-12-09 pass, jsonreal best 0.53 against 0.81, text.balanced 0.48 against 1.85, json.best 0.13 against 0.15, and dll100 fast 0.30 and opt 0.52 against 0.48 and 0.46 on the old payload. The deep opt and ultra stream-MT cells carry the 25-40 percent wall price R140 lane C recorded for its density landing.

## Decode multi-thread scaling

Fixtures are the same files as in the single-thread table, and throughput is MiB/s at 1, 2, 4, 8 and 16 workers. The reference column is zstd's single-thread streaming decode, because libzstd has no MT decode, so the scaling columns have no zstd counterpart. The dll row comes from `files --threads`.

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| json.zst3 | 2118 | 1746 | 2656 | 3108 | 3288 | 3280 |
| text.zst3 | 1985 | 1517 | 2115 | 2846 | 2983 | 3088 |
| skewed.zst9 | 950 | 716 | 1078 | 1559 | 1705 | 1436 |
| random.zst3 | 9703 | 8835 | 9542 | 9547 | 9656 | 9142 |
| dll100.zst3 | 2092 | 1875 | 2855 | 3214 | 3325 | 3432 |

Json mt16 reads 1.88 times the reference and 1.55 times its own single-thread, text 2.04 and 1.56, skewed 2.38 times the reference at mt8 and 1.80 times single-thread, dll100 1.83 and 1.64, and random holds 0.94 to 1.00 of single-thread. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 (`todograph show 1`).

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 | 3462 | 2876 | 4031 | 4462 | 4592 | 4435 |
| textreal.zst3 | 1737 | 1311 | 1919 | 2146 | 2713 | 2676 |

Jsonreal mt16 reads 1.54 times the reference and 1.28 times its own single-thread, textreal 2.04 and 1.54. The multi-frame payloads scale at 2.42 to 2.67 times single-thread at mt16 in the [matrix](matrix.md) files-multi table, and the two-domain payload at 1.50.

## Compression-ratio sweep

The sweep runs `zstdx-bench ratio` on 5 shapes, 6 tiers, bulk and stream modes and single-thread and 4-worker MT, one deterministic pass per cell with checksums off. The delta is ours over zstd's ratio minus 1, aggregated as a geo-mean. The geo-mean over 120 cells is **+4.04%**, up from +4.02 on the same corpus, whose fingerprint `5707501d12bb9ec7` keys it. By mode it reads bulk-st +2.25, bulk-mt +5.86, stream-st +2.22 and stream-mt +5.88. By shape it reads json +7.07, text +8.45, skewed +2.85, random plus or minus zero and zeros +2.05. The best cell is text.balanced.stream-mt at +60.05 and the worst is text.opt.stream-mt at -0.61; the losing set also carries text.balanced -0.33, text.best -0.21 to -0.22, json.fast MT -0.12 to -0.14 and skewed MT -0.01 to -0.03. The sweep ran its stock parallel-16 schedule in 59.9 s. Details are in the [matrix](matrix.md) ratio sections.

## Real-corpus record

The 48-cell ratio sweep reads a geo-mean of **+1.46%**, jsonreal **+2.81%** and textreal **+0.13%**, from the 2026-12-09 pass's +1.67, jsonreal +3.49 and textreal -0.12. The best row reads +3.76 to +4.12 percent by mode, +11.62 on jsonreal.balanced.stream-mt; the opt row reads -1.15 to -1.22, with jsonreal.opt -1.58 to -2.05 and textreal.opt -0.31 to -0.86. Jsonreal.best reads +7.56 to +8.42 percent over zstd-13 at +5.00 percent larger than the 2026-12-09 frame, and textreal.best reads +0.10 to +0.12 percent on the ST rows and -0.29 stream-mt at +0.35 percent size. Textreal.balanced.stream-mt flips to +0.35 percent, so jsonreal.opt.bulk-st is the worst recorded cell at -2.05 percent.

Decode reads jsonreal at x0.90 to 0.95 and textreal at 0.78 to 0.90, the pinned dll100 at 0.89 to 0.99, and the multi frame at 0.81 bulk and 0.78 stream. The MT rows scale jsonreal.zst3 to 1.54 and textreal.zst3 to 2.04 times the zstd stream reference at mt16. The stream ladder covers all five payloads and feeds the README encode figure; every non-dll frame holds or improves its 2026-12-09 x, with jsonreal levels 13-17 and text levels 13-15 the largest wins.

## Open and closed deficits

Each row names a measured deficit and its status in this pass. The x figures are wall-time ratios, so values below 1 mean we are faster.

| Deficit | Status in this pass |
|---|---|
| textreal.best wall | Closed: reads x0.99 and 1.00 at +0.35 percent size against zstd-13, from 1.27 and 1.29 in the 2026-12-09 pass. The stream ladder rows 13-15 read 0.73, 0.78 and 0.70 at +0.35 to +0.49 percent size |
| Balanced-row speed and ratio | Held and improved: json.balanced x0.60, text.balanced 0.67, jsonreal.balanced 0.92 and 0.81, textreal.balanced 1.06 and 0.93. The text.balanced ratio sits -0.33 percent at the regenerated corpus |
| Best-tier core | Held and improved: json.best x0.38 at unchanged bytes, text.best 0.73, jsonreal.best 0.71 and 0.71 at +5.00 percent size, textreal.best 0.99 and 1.00 at +0.35, dll100.best 0.98 and 0.99 at 19,610,037 B on the pinned payload |
| Decode single-thread on compressible shapes | Held: json and text read x0.80 to 0.97 across bulk and stream, skewed 0.25 to 0.76, the dll100 rows 0.89 to 0.99, with attribution in [dec-gap](dec-gap.md) |
| json opt and ultra | Held: json.opt x0.76 bulk and 0.70 stream, json.ultra 0.89 and 0.81; jsonreal.opt 0.47 and jsonreal.ultra 0.64 at +1.83 and +0.53 percent size; dll100.opt 0.72 at 7.6 percent fewer bytes |
| json.fastest | Closed to 1.11 bulk and 1.05 stream, from 1.23 in the 2026-12-09 pass; jsonreal.fastest 1.13 and 1.07, textreal.fastest 1.39 and 1.27. The fastest prose spine remains tracked as todograph r139-fastest-prose-st-wall |
| MT decode scaling | Json mt16 1.88 times the reference, text 2.04, dll100 1.83, skewed 1.80 times single-thread and 2.38 times the reference at mt8, the real payloads 1.54 on jsonreal and 2.04 on textreal, and the multi-frame payloads 2.42 to 2.67 times single-thread. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 |
| dll100 balanced and deep rows | x0.79 fastest, 0.91 fast, 0.96 balanced, 0.98 best, 0.72 opt and 0.96 ultra on the pinned payload, with 33.8 percent fewer bytes at fastest and 7.6 to 9.1 percent fewer from balanced up. The chain chase remains, with its differential attribution in [enc-dll-gap](enc-dll-gap.md) |
| Small-payload level 9 | Json reads x0.955, 0.852, 0.618 and 0.952 over 1K, 4K, 64K and 1M, and text 1.352, 1.181, 2.108 and 1.072; every cell improves against the 2026-12-09 pass, and the plain small-payload residues stay tracked as todograph small-payload-plain-residue |
| Deep zeros rows | Regressed against the 2026-12-09 pass: zeros.opt and ultra read 28,545 and 28,550 MiB/s against 44,771 and 44,622, and ladder rows 14-22 fall 16 to 57 percent while fastest and fast improve to 64,398 and 64,504. Only 0.4 ms per 32 MiB; a clean-worktree reproduction confirmed the delta on l7/l8/l17/l19/l20, and the candidate commits stay unvalidated, tracked as todograph zeros-deep-rows-regression |
| Fast-row screen tax on compressible-flat data | Random fastest and fast read x0.90 and 0.85, zeros 0.15 and 0.14, and skewed chain rows at or below 0.04. Every cell still wins |
| Ratio residues | Text.opt -0.60 to -0.61, text.balanced -0.33, text.best -0.21 to -0.22, json.fast MT -0.12 to -0.14 and skewed MT -0.01 to -0.03, all inside one percent |
| dll100 streaming-MT encode | Stream-mt8 leads at fast 0.30, balanced 0.71, best 0.86 and opt 0.52; trails at fastest 1.13 and ultra 1.16 on the pinned payload, where the fastest frame is 31.7 MB against libzstd's 47.9 MB |
| Real-corpus stream-side storage substitution | Closed: textreal.balanced.stream-mt reads +0.35 percent and jsonreal.balanced.stream-mt +11.62 percent, with the reach-band history forms in [mt-stream](../perf/mt-stream.md) |
| Placement-phase regressions | Closed class since 2026-10-25: the R32 two-copy entry stub in `count_run` pins the loop head's phase, and the pass's readings stay inside the recorded spreads |
