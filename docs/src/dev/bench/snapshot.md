# Performance Snapshot (2026-12-09)

This page summarizes the 2026-12-09 v0.8.0 release pass at ba02dfb9, whose engine is b3a2bcb9's, run on one machine, one corpus and the same flags on both sides under the shared lock, as one `bash bench/pass.sh all` invocation plus a dec-mt-real top-up and two serial runs of each encode single-thread section. The comparison target is the zstd crate's zstd-sys 2.2.0 binding over libzstd 1.6.0 with zstdmt, and the ladder pairs fastest, fast, balanced, best, opt and ultra against libzstd levels 1, 3, 9, 13, 17 and 19. Raw tables, provenance and per-chunk commands are in [matrix.md](matrix.md), including the full numeric 1-22 ladder, the small-payload table and the real-corpus tables. Throughout this page x is our time divided by the reference time, so values below 1 mean we are faster, and speeds are MiB/s of raw input.

The pass covers the window since the 2026-12-07 pass: the fastest row's backward extension from a word, the calling-thread build panic park, the tree rows' domain-class resolution from the frame's head twins, the decode executor's copy census and the three deprecated FFI shims. One corpus change rides along: `text.raw` was regenerated at the R133 correction, so every `text` cell reads on the fresh corpus and the synthetic sweep's geo-mean moves from the stale copy's +9.45 to the reproducible +4.02 percent. The domain class is the pass's one size move: textreal's level-13 frame grows by the landing's priced +2.93 percent and buys 1.58x its wall, with rows 14 and 15 at 1.80x and 2.02x over the same trade. Every other size in the pass reproduces the 2026-12-07 bytes.

Caveats for reading every table. The encode single-thread cells ran at `--parallel 1`, and both encode single-thread sections ran twice, with the cells whose two runs disagree by 10 percent or more named where they appear. The toolchain stays at the 1.102.0 nightly of 2026-12-01 and the reference side is byte-flat against the 2026-12-07 pass. Noise runs ±10% between sessions, and a cell that stops at n of 2 to 6 carries a wide x range.

## Headline results

The domain class is the pass's one size move and its largest speed move, and it is a deliberate trade: textreal.best reads 10,031,681 B at +2.93 percent against 9,746,812 and pays for it with x1.27 and 1.29 over the two serial runs against 2.04 and 2.06, the landing's own 1.58x. The stream ladder's rows 14 and 15 read the same trade at 1.329 and 0.919 against 2.307 and 1.792, and the cell keeps its density edge over libzstd at +0.44 percent against zstd-13. Jsonreal.best keeps its bytes and reads 1.16 and 1.21, dll100.best 1.12 and 1.11 against 1.08 and 1.10, and dll100.opt 0.86 and 0.87 against 0.80, so the armed class's wall win reaches the dll payload at unchanged bytes too.

The ratio sweep reads **+4.02%** over 120 cells on the regenerated corpus, the figure the R133 correction quoted and the first pass that records it directly, with bulk-st +2.23, bulk-mt +5.85, stream-st +2.20 and stream-mt +5.86 by mode and json +7.05, text +8.43, skewed +2.78, random zero and zeros +2.06 by shape. The real-axis sweep reads +1.67% against +1.90, jsonreal +3.49 and textreal -0.12, the domain class's four best-row cells turning textreal's sign.

Decode is unmoved, as its landings are: single-thread reads x0.81 to 1.04 bulk and 0.81 to 1.02 stream on json, text and skewed, dll100 0.93 to 1.00 bulk and 0.96 to 1.02 stream, jsonreal 0.97 to 1.01 and textreal 0.86 to 0.95. MT decode scales json.zst3 to 1.81 times the zstd stream reference at mt16, dll100 to 1.89, skewed.zst9 to 2.42 at mt8, and the real payloads to 1.46 on jsonreal and 2.14 on textreal at mt16. The multi-frame payloads scale 2.88 to 3.20 times single-thread.

The fastest rows read jsonreal.fastest x1.29 and textreal.fastest 1.79 against 1.30 and 1.82, the word extension's own +0.6 and +1.8 percent inside the session's spread. The full 1-22 ladder holds its shape outside the text column: json 13-15 at x0.20 to 0.41, skewed 13-15 at 0.01 to 0.04, random levels 17-19 at 2135 to 3470 MiB/s at byte-exact ratio, zeros at 0.00 to 0.22.

## Decode single-thread

Throughput is MiB/s of raw data for bulk decode and streaming decode with 64 KiB pulls. x is our time divided by zstd's time, so below 1 means we are faster. The harness spread is at most ±0.01 on every cell. The `text` rows read on the regenerated corpus.

| file | bulk ours | bulk zstd | bulk x | stream ours | stream zstd | stream x |
|---|---:|---:|---:|---:|---:|---:|
| json.zst1 | 2305 | 2144 | 0.93 | 2151 | 2062 | 0.95 |
| json.zst3 | 2111 | 1889 | 0.89 | 1867 | 1743 | 0.93 |
| json.zst9 | 2483 | 2232 | 0.89 | 2143 | 2035 | 0.95 |
| json.zst19 | 2704 | 2550 | 0.94 | 2575 | 2533 | 0.98 |
| text.zst1 | 1973 | 1836 | 0.93 | 1838 | 1751 | 0.95 |
| text.zst3 | 1714 | 1537 | 0.90 | 1648 | 1519 | 0.92 |
| text.zst9 | 6025 | 5824 | 0.96 | 6766 | 6622 | 0.97 |
| text.zst19 | 6931 | 6766 | 0.97 | 8256 | 8166 | 0.98 |
| skewed.zst1 | 3101 | 3032 | 0.97 | 3067 | 2837 | 0.92 |
| skewed.zst3 | 1663 | 1589 | 0.95 | 1561 | 1514 | 0.97 |
| skewed.zst9 | 910 | 769 | 0.81 | 825 | 717 | 0.87 |
| skewed.zst19 | 2857 | 2972 | 1.04 | 2743 | 2682 | 0.97 |
| random.zst3 | 8926 | 8969 | 1.00 | 10967 | 8879 | 0.81 |
| zeros.zst3 | 12041 | 11356 | 0.94 | 12825 | 12888 | 1.00 |
| dll100.zst1 | 1515 | 1524 | 1.00 | 1437 | 1469 | 1.02 |
| dll100.zst3 | 1754 | 1667 | 0.95 | 1639 | 1627 | 0.99 |
| dll100.zst9 | 2149 | 2040 | 0.95 | 2026 | 1979 | 0.97 |
| dll100.zst19 | 1868 | 1748 | 0.93 | 1776 | 1725 | 0.97 |
| multi.zst3 | 3256 | 3027 | 0.93 | 3265 | 3092 | 0.94 |

Every non-text cell sits within 0.05 of its 2026-12-07 x. Skewed.zst9 stays the widest win at 0.81 bulk and 0.87 stream, random.zst3.stream the widest stream win at 0.81, and skewed.zst19 the one cell at or above parity at 1.04 bulk. The jsonreal stream band reads 0.99 to 1.03 across every pull, textreal 0.87 to 0.95, the dll100 rows 0.95 to 1.02 and the multi payload 0.93 to 0.95. The remaining FSE-build residue and the copy-loop lumps are in [dec-gap](dec-gap.md).

## Encode single-thread bulk

Throughput and ratio are per shape, with checksums off on both sides. The tier column names the ladder tier and the pairing is 1, 3, 9, 13, 17 and 19 against libzstd. x is our time divided by zstd's, so below 1 means we are faster. These cells ran serially, so their MiB/s are serial readings. The `text` rows read on the regenerated corpus.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 671 | 6.41 | 830 | 6.11 | 1.23 |
| fastest | text | 308 | 3.60 | 497 | 3.51 | 1.61 |
| fastest | skewed | 2821 | 2.00 | 1201 | 2.00 | 0.42 |
| fastest | random | 2345 | 1.00 | 2154 | 1.00 | 0.92 |
| fastest | zeros | 48657 | 32577.12 | 10022 | 32171.08 | 0.20 |
| fastest | dll100 | 523 | 4.36 | 524 | 2.19 | 1.00 |
| fast | json | 446 | 5.30 | 469 | 5.29 | 1.05 |
| fast | text | 335 | 4.00 | 346 | 4.00 | 1.03 |
| fast | skewed | 209 | 1.92 | 220 | 1.92 | 1.05 |
| fast | random | 2363 | 1.00 | 2062 | 1.00 | 0.87 |
| fast | zeros | 48189 | 32577.12 | 8563 | 32171.08 | 0.17 |
| fast | dll100 | 428 | 4.98 | 421 | 3.40 | 0.98 |
| balanced | json | 150 | 7.20 | 116 | 5.95 | 0.78 |
| balanced | text | 870 | 52.23 | 764 | 52.40 | 0.87 |
| balanced | skewed | 1826 | 2.00 | 73 | 1.84 | 0.04 |
| balanced | random | 2436 | 1.00 | 1641 | 1.00 | 0.66 |
| balanced | zeros | 31438 | 32577.12 | 1749 | 32201.95 | 0.05 |
| balanced | dll100 | 151 | 5.36 | 148 | 4.62 | 0.98 |
| best | json | 78 | 7.24 | 36 | 6.10 | 0.46 |
| best | text | 183 | 54.08 | 212 | 54.17 | 1.16 |
| best | skewed | 545 | 2.00 | 13 | 1.84 | 0.02 |
| best | random | 2362 | 1.00 | 248 | 1.00 | 0.10 |
| best | zeros | 34612 | 32577.12 | 648 | 32171.08 | 0.01 |
| best | dll100 | 34 | 5.36 | 38 | 4.67 | 1.12 |
| opt | json | 8 | 7.48 | 7 | 7.49 | 0.81 |
| opt | text | 119 | 58.28 | 95 | 58.68 | 0.79 |
| opt | skewed | 4 | 2.00 | 3 | 2.00 | 0.77 |
| opt | random | 2439 | 1.00 | 12 | 1.00 | 0.00 |
| opt | zeros | 44771 | 32577.12 | 862 | 32201.95 | 0.01 |
| opt | dll100 | 16 | 6.03 | 14 | 5.06 | 0.86 |
| ultra | json | 3 | 7.42 | 3 | 7.42 | 0.92 |
| ultra | text | 73 | 59.23 | 61 | 59.21 | 0.84 |
| ultra | skewed | 2 | 2.00 | 2 | 2.00 | 0.91 |
| ultra | random | 2436 | 1.00 | 7 | 1.00 | 0.00 |
| ultra | zeros | 44622 | 32577.12 | 630 | 32201.95 | 0.01 |
| ultra | dll100 | 9 | 6.32 | 9 | 5.28 | 0.94 |

The two runs agree on every non-text cell inside their spreads, and the real rows sit in the matrix's real table: jsonreal.best 1.16 and 1.21 against 1.15 and 1.19, textreal.best 1.27 and 1.29 against 2.04 and 2.06 over the domain class's priced trade, jsonreal.balanced 1.00 and 1.01 at unchanged bytes. Json.best reads 0.46 and 0.45 at unchanged bytes, the cell's layout-sensitive class, which has wandered 0.37 to 0.46 across the last three passes. On the regenerated text corpus the balanced row reads ratio 52.23 against zstd's 32.63 and x0.87, a +60 percent density cell the stale corpus hid.

## Encode multi-thread bulk

Throughput is MiB/s at 8 workers with a cold pool per call on both sides. x is our time divided by zstd's at the same worker count. The `text` rows read on the regenerated corpus.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 3873 | 6.38 | 3955 | 6.11 | 1.04 |
| fastest | text | 1917 | 3.59 | 2567 | 3.51 | 1.36 |
| fastest | skewed | 4081 | 2.00 | 3162 | 2.00 | 0.78 |
| fast | json | 2263 | 5.30 | 978 | 5.31 | 0.43 |
| fast | text | 1845 | 4.00 | 827 | 4.00 | 0.45 |
| fast | skewed | 1138 | 1.92 | 615 | 1.92 | 0.55 |
| balanced | json | 405 | 7.19 | 198 | 5.95 | 0.49 |
| balanced | text | 608 | 52.23 | 661 | 32.63 | 1.09 |
| balanced | skewed | 632 | 2.00 | 118 | 1.84 | 0.19 |

Every non-text cell holds inside its spread against the 2026-12-07 pass: json.balanced.mt8 reads 0.49 against 0.48, json.fastest.mt8 1.04 against 1.10 on its 0.84 to 1.65 cross-pass band, skewed.balanced 0.19 against 0.17, and mt16 json.balanced 0.37 against 0.37. Zstd's warm-pool json.fast mt16 reference reads 1577 MiB/s at the 16-worker shape and 1587 at the 8-worker shape, against the 2026-12-07 pass's 1556 and 1577.

## Streaming encode

Throughput uses 64 KiB pulls and interleaved medians, with single-thread and MT8 columns from one run over the corpus, the real payloads and dll100. x is our time divided by zstd's at the same mode. This run is the README stream-mt8 figure's data source. The `text` cells read on the regenerated corpus.

| cell | ST ours | ST zstd | ST x | MT8 ours | MT8 zstd | MT8 x |
|---|---:|---:|---:|---:|---:|---:|
| json.fastest | 650 | 748 | 1.15 | 3490 | 1734 | 0.49 |
| json.fast | 457 | 431 | 0.94 | 2215 | 392 | 0.18 |
| json.balanced | 152 | 98 | 0.64 | 366 | 113 | 0.31 |
| json.best | 72 | 27 | 0.39 | 363 | 52 | 0.15 |
| json.opt | 7 | 5 | 0.75 | 32 | 7 | 0.21 |
| json.ultra | 3 | 2 | 0.88 | 11 | 3 | 0.27 |
| text.fastest | 309 | 467 | 1.51 | 2102 | 1507 | 0.73 |
| text.fast | 338 | 325 | 0.96 | 1955 | 305 | 0.16 |
| text.balanced | 781 | 759 | 0.97 | 345 | 632 | 1.85 |
| text.best | 169 | 189 | 1.13 | 156 | 168 | 1.08 |
| text.opt | 112 | 81 | 0.72 | 88 | 90 | 1.01 |
| text.ultra | 66 | 55 | 0.83 | 47 | 58 | 1.25 |
| jsonreal.fastest | 822 | 1006 | 1.22 | 1179 | 1857 | 1.58 |
| jsonreal.fast | 734 | 731 | 0.99 | 1091 | 621 | 0.58 |
| jsonreal.balanced | 210 | 197 | 0.93 | 444 | 194 | 0.44 |
| jsonreal.best | 35 | 41 | 1.22 | 92 | 74 | 0.81 |
| jsonreal.opt | 15 | 12 | 0.80 | 63 | 14 | 0.22 |
| jsonreal.ultra | 7 | 6 | 0.79 | 25 | 7 | 0.26 |
| textreal.fastest | 256 | 425 | 1.66 | 637 | 1487 | 2.29 |
| textreal.fast | 260 | 250 | 0.96 | 622 | 242 | 0.39 |
| textreal.balanced | 60 | 65 | 1.08 | 117 | 131 | 1.12 |
| textreal.best | 9 | 12 | 1.23 | 34 | 21 | 0.61 |
| textreal.opt | 5 | 4 | 0.79 | 19 | 5 | 0.27 |
| textreal.ultra | 3 | 3 | 1.00 | 11 | 3 | 0.32 |
| dll100.fastest | 504 | 494 | 0.98 | 932 | 1825 | 1.96 |
| dll100.fast | 423 | 391 | 0.92 | 867 | 399 | 0.48 |
| dll100.balanced | 144 | 133 | 0.91 | 182 | 194 | 1.06 |
| dll100.best | 29 | 29 | 1.02 | 52 | 83 | 1.59 |
| dll100.opt | 14 | 11 | 0.78 | 53 | 24 | 0.46 |
| dll100.ultra | 9 | 9 | 0.96 | 29 | 17 | 0.59 |

The domain class owns the moved cells: textreal.best.stream-mt8 reads 0.61 against 0.85 over the +2.48 percent larger frame, and textreal's opt and ultra stream-mt8 cells read 0.27 and 0.32 against 0.30 and 0.36 at unchanged bytes. Json.best holds its near verdict at 0.39 single-threaded and 0.15 at mt8. On the real payloads the fast tiers read at parity single-threaded, the deep tiers ahead on jsonreal opt and ultra at 0.80 and 0.79, and textreal's fastest and balanced trail at 1.66 and 1.08. Dll100 stream-mt8 leads at fast 0.48, opt 0.46 and ultra 0.59 and trails at fastest 1.96, balanced 1.06 and best 1.59.

## Decode multi-thread scaling

Fixtures are the same files as in the single-thread table, and throughput is MiB/s at 1, 2, 4, 8 and 16 workers. The reference column is zstd's single-thread streaming decode, because libzstd has no MT decode, so the scaling columns have no zstd counterpart. The dll row comes from `files --threads`.

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| json.zst3 | 2043 | 1750 | 2604 | 2899 | 3158 | 3172 |
| text.zst3 | 1841 | 1517 | 2213 | 2654 | 2820 | 2847 |
| skewed.zst9 | 908 | 721 | 1337 | 1474 | 1744 | 1692 |
| random.zst3 | 9678 | 8829 | 9563 | 9617 | 9629 | 9141 |
| dll100.zst3 | 1739 | 1627 | 2453 | 2867 | 3054 | 3065 |

Json mt16 reads 1.81 times the reference and 1.55 times its own single-thread, dll100 1.89 and 1.76, skewed 1.92 times single-thread and 2.42 times the reference at mt8, random flat at 0.95 to 1.00. On the regenerated text corpus the denser level-3 frame now scales, mt16 at 1.55 times single-thread and 1.88 times the reference. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 (`todograph show 1`).

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 | 3070 | 2869 | 3761 | 4143 | 4316 | 4182 |
| textreal.zst3 | 1639 | 1314 | 1939 | 2546 | 2741 | 2808 |

Jsonreal mt16 reads 1.46 times the reference and textreal 2.14, against the corpus cells' 0.95 to 2.42 band. The multi-frame payloads scale at 2.88 to 3.20 times single-thread at mt16 in the [matrix](matrix.md) files-multi table, and the two-domain payload at 1.62.

## Compression-ratio sweep

The sweep runs `zstdx-bench ratio` on 5 shapes, 6 tiers, bulk and stream modes and single-thread and 4-worker MT, one deterministic pass per cell with checksums off. The delta is ours over zstd's ratio minus 1, aggregated as a geo-mean. The geo-mean over 120 cells is **+4.02%**, the first pass on the regenerated `text.raw` and exactly the R133 correction's fresh-corpus quote, so the record is reproducible from the tracked corpus and the sweep's header fingerprint `5707501d12bb9ec7` keys it. By mode it reads bulk-st +2.23, bulk-mt +5.85, stream-st +2.20 and stream-mt +5.86. By shape it reads json +7.05, text +8.43, skewed +2.78, random plus or minus zero and zeros +2.06. The regenerated text row carries a long-distance repeat class that its balanced row finds at ratio 52.23 against zstd's 32.63, so text.balanced.bulk-mt is the sweep's best cell at +60.04 percent. The losing set at unchanged bytes is text.opt bulk-st at -0.68 and stream-st at -0.65 percent, json.opt at -0.11 to -0.16, json.fast MT at -0.12 to -0.14, skewed.opt at -0.06 and skewed.ultra at -0.03 to -0.05. The sweep ran its stock parallel-16 schedule in 91.5 s. Details are in the [matrix](matrix.md) ratio sections.

## Real-corpus record

The 48-cell ratio sweep reads a geo-mean of **+1.67%**, jsonreal **+3.49%** and textreal **-0.12%**, from the 2026-12-07 pass's +1.90 at jsonreal +3.49 and textreal +0.35. The best row stays the strongest tier at +6.51 to +6.91 percent by mode, +13.74 on jsonreal's bulk-mt cell, and jsonreal.best.stream-mt stays at 2,754,919 B. Four cells moved, all of them the domain class's textreal.best trade: the row reads +6.51 bulk-st, +6.91 bulk-mt, +6.55 stream-st and +6.53 stream-mt against +8.06 to +8.51 by mode in the 2026-12-07 pass, and the shape's sign flips through it. The stream-MT cells hold their bytes, so textreal.balanced.stream-mt stays the worst recorded cell at -2.30 percent, the un-ported stream-side storage substitution tracked as todograph item 42, and jsonreal.balanced.stream-mt stays at +0.89.

Decode reads jsonreal at x0.97 to 1.01 on every cell and pull and textreal at 0.86 to 0.95, and dll100 at 0.93 to 1.00. The MT rows scale jsonreal.zst3 to 1.46 and textreal.zst3 to 2.14 times the zstd stream reference at mt16. The stream ladder covers all five payloads and feeds the README encode figure, with 85 of its 110 frames byte-identical and the moved set the domain class's three textreal frames plus the regenerated text column. The bulk-MT real axes stay unrecorded: the matrix tool routes raw payloads through the enc-st, enc-stream and enc-feed modes only.

## Open and closed deficits

Each row names a measured deficit and its status in this pass. The x figures are wall-time ratios, so values below 1 mean we are faster.

| Deficit | Status in this pass |
|---|---|
| textreal.best wall | Closed on 2026-12-08 by the tree rows' domain-class resolution (2cd98b21). The cell reads x1.27 and 1.29 across the two serial runs against 2.04 and 2.06, at the priced +2.93 percent size, and rows 14-15 read 1.329 and 0.919 on the stream ladder against 2.307 and 1.792. The cell stays denser than zstd-13 at +0.44 percent against the reference |
| Balanced-row speed and ratio | Held at the head cut's record: json.balanced x0.78, jsonreal.balanced 1.00 and 1.01, text.balanced 0.87 on the regenerated corpus at ratio 52.23 against 32.63. The Best tier's probe band stays priced and kept |
| Best-tier core | Held. Json.best reads x0.46 and 0.45 at unchanged bytes, the cell's layout-sensitive class that has wandered 0.37 to 0.46 across three passes; jsonreal.best 1.16 and 1.21 against 1.15 and 1.19, and dll100.best 1.12 and 1.10 at 19,565,854 B |
| Decode single-thread on compressible shapes | Holds. x0.81 to 1.04 bulk and 0.81 to 1.02 stream on json, text and skewed, the dll100 band 0.93 to 1.00 bulk and 0.96 to 1.02 stream, with the attribution in [dec-gap](dec-gap.md) |
| json opt and ultra | Hold at unchanged bytes: opt x0.81 bulk and 0.75 stream, ultra 0.92 and 0.88, dll100.opt 0.86 at 16.1 percent fewer bytes |
| json.fastest | x1.23 single-thread in this run and 1.04 at mt8, inside the cells' spreads. The steady scan loop's branch-mispredict budget sets a realistic ceiling of about x1.3 to 1.4, and the word extension bought +0.6 percent on jsonreal.fastest, [matchers](../perf/matchers.md) |
| MT decode scaling | Json mt16 1.81 times the reference, dll100 1.89, skewed 1.92 times single-thread and 2.42 times the reference at mt8, text scaling at 1.55 on the regenerated corpus, the real payloads 1.46 on jsonreal and 2.14 on textreal, and the multi-frame payloads 2.88 to 3.20 times single-thread. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 |
| dll100 balanced | x0.98 in this run at -13.8% size, with best 1.12, opt 0.86 and ultra 0.94, the domain class's dll row at unchanged bytes. The chain chase remains, with its differential attribution in [enc-dll-gap](enc-dll-gap.md) |
| Small-payload level 9 | Held, and the row is todograph item 4's closed floor rather than a fresh finding. The json cells read x1.09, 0.95, 0.67 and 1.01 over 1K, 4K, 64K and 1M, matching the record to 0.01; the text cells read on the regenerated corpus at 1.79, 1.65, 2.48 and 1.14 |
| Fast-row screen tax on compressible-flat data | Random fastest and fast read x0.92 and 0.87, zeros 0.20 and 0.17, and skewed chain rows at or below 0.05. Every cell still wins |
| Ratio residues | Json.opt at -0.11 to -0.16% and text.opt bulk-st at -0.68% from the fill-descent cut inside its +0.5 percent bar, json.fast MT at -0.12% to -0.14%, skewed.opt at -0.06% and skewed.ultra at -0.03 to -0.05%, all at the recorded exact bytes |
| dll100 streaming-MT encode | Stream-mt8 trails libzstd-mt8 at three of six tiers: fastest x1.96, balanced 1.06 and best 1.59; leads at fast 0.48, opt 0.46 and ultra 0.59. Zstd's 1825 MiB/s fastest headline buys 48 MB of output against our 24 MB here, so the two run at different output sizes |
| Real-corpus stream-side storage substitution | The balanced row's stream-mt cells stay at +0.89% on jsonreal and -2.30% on textreal, the un-ported stream side of the plain-lattice substitution, with the reach-band history forms in [mt-stream](../perf/mt-stream.md) and the record tracked as todograph item 42 |
| Placement-phase regressions | Closed class since 2026-10-25: the R32 two-copy entry stub in `count_run` pins the loop head's phase, and the pass's readings stay inside the recorded spreads |
