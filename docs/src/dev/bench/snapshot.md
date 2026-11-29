# Performance Snapshot (2026-11-30)

This page summarizes the 2026-11-30 release pass for v0.7.3, run on one machine, one corpus and the same flags on both sides under the shared lock, as individual sections rather than one `pass.sh all` invocation. The comparison target is the zstd crate's zstd-sys 2.2.0 binding over libzstd 1.6.0 with zstdmt, and the ladder pairs fastest, fast, balanced, best, opt and ultra against libzstd levels 1, 3, 9, 13, 17 and 19. Raw tables, provenance and per-chunk commands are in [matrix.md](matrix.md), including the full numeric 1-22 ladder, the small-payload table and the real-corpus tables. Throughout this page x is our time divided by the reference time, so values below 1 mean we are faster, and speeds are MiB/s of raw input.

The pass covers the window since the 2026-11-25 R130 pass and the v0.7.2 cut: the fast rows' per-sequence emit trim, the pledged stream's windowed capture band, the reach-band shared strip build for the balanced row's MT jobs, the X2 Huffman build diet, the level-1 fastest scan census, the LDM alphabet gate over the job's fed window, the pledged stream's extent reservation, the per-block entropy rebuild diet, the FFI single-threaded burst and the stream buffer generation swap, with a dependency refresh and the version bump riding the release. Every core-five byte reproduces R130 on both sides. The real-axis sweep moved two balanced bulk-mt cells through the shared strip build, and the stream path moved dll100.ultra.stream-mt8 by 73 bytes.

Caveats for reading every table: the pass runs the R86 harness with the adaptive sample floor, whose enc-st and enc-stream single-thread cells share the machine in pairs, so absolute MiB/s on those cells reads below the serial tables of pre-R86 passes and cross-pass comparisons use x; a verdict on a 10 GB/s-class cell needs a `--parallel 1` rerun per the [methodology](methodology.md). Noise runs ±10% between sessions. The toolchain holds at rustc 1.102.0-nightly since R110, and the reference side is byte-flat against R130. A cell that stops at n of 2 to 6 carries a wide x range, widest on the text opt and ultra stream-mt8 cells, whose per-round x is bimodal, so a verdict there needs a 3000 ms budget.

## Headline results

The release's one measured cost sits in bulk MT encode. The reach-band shared strip build (1f524b03) moved jsonreal.balanced.bulk-mt from +5.00% to +10.91% and textreal.balanced.bulk-mt from -0.27% to +0.18%, and text.balanced.mt8 fell from 1229 to 980 MiB/s against R130, x0.96 to 1.23. A commit ladder of eight binaries places the whole move at that commit, and a same-binary latch A/B reads 998 to 1013 MiB/s with the build armed against 1175 to 1208 disarmed. The build stays in the release for its ratio gain, and todograph item `mt-shared-strip-cost` carries the cost.

The real-corpus record reads a +1.91% geo-mean over 48 cells, jsonreal +3.49% and textreal +0.36%, with the best row the strongest tier at +12.94 to +13.74 percent on jsonreal. Decode reads jsonreal at x0.97 to 1.04, textreal ahead at 0.87 to 0.96 and dll100 at 0.94 to 1.02. MT decode scales jsonreal.zst3 to 1.44 and textreal.zst3 to 1.98 times the zstd stream reference at mt16. Streaming encode reads the real payloads single-threaded at fast x1.00 and balanced 1.02 on jsonreal, textreal fastest and balanced trailing at 1.70 and 1.25, and jsonreal.balanced.stream-mt8 winning at x0.44. The worst recorded cell is textreal.balanced.stream-mt at -2.30%, the un-ported stream-side storage substitution tracked as todograph item 42. The README figures draw their cells from these payloads.

Decode single-thread reads x0.83 to 1.02 bulk and x0.88 to 1.04 stream on json, text and skewed, with skewed.zst9 at 0.83 the widest win and random.zst3 stream at 0.81. Dll100 holds its band at 0.94 to 1.01 bulk and 0.96 to 1.01 stream, and the pull sweep reads 0.96 to 1.02 across 4 KiB to 1 MiB pulls.

Encode multi-thread keeps one zstd win, json.fastest.mt8 at x1.06 inside its known noise band of 0.95 to 1.65, and adds the text.balanced.mt8 loss at 1.23. Every other cell is ahead, text.fastest at 0.52, text.fast at 0.18 and skewed.balanced at 0.16. The mt16 bulk section is recorded this pass, with text.balanced at 1.24 and text.fastest at 0.12.

Streaming encode single-thread reads json.best 0.38, json.opt 0.76 and json.ultra 0.89, text.best 0.86, text.opt 0.46 and text.ultra 0.51. The balanced row reads text at 1.06 and json at 0.64, and the fast rows at 0.96 and 0.79. Stream-mt8 keeps every json cell at or below x0.50 and wins five of six text cells, with balanced at 0.79 and best at 1.51 on an n=4 draw. Dll100 stream-mt8 leads at fast 0.48, opt 0.47 and ultra 0.65, and trails at fastest 1.77, balanced 1.25 and best 1.64.

Decode MT held its scaling: json mt16 at 1.82 times the zstd stream reference, dll100 at 1.90, skewed at 1.82 times single-thread and 2.46 times the reference at mt8, and the multi-frame payloads at 2.60 to 3.18 times single-thread at mt16.

The ratio sweep holds **+9.51%** over 120 cells on bytes identical to R130, and the losing set is unchanged at the same bytes.

The full 1-22 ladder holds its shape: json 13-15 at x0.21 to 0.40, skewed 13-15 at 0.018 to 0.048, text chain rows at 0.31 to 0.68, random levels 17-19 at 2182 to 3497 MiB/s at byte-exact ratio, and zeros levels 1-4 at 0.18 to 0.23. Small payloads held their band at deterministic sizes, with json l3 4K at 1.13 and text l3 4K at 1.13.

## Decode single-thread

Throughput is MiB/s of raw data for bulk decode and streaming decode with 64 KiB pulls. x is our time divided by zstd's time, so below 1 means we are faster.

| file | bulk ours | bulk zstd | bulk x | stream ours | stream zstd | stream x |
|---|---:|---:|---:|---:|---:|---:|
| json.zst1 | 2303 | 2130 | 0.93 | 2171 | 2059 | 0.95 |
| json.zst3 | 2118 | 1883 | 0.89 | 1875 | 1749 | 0.93 |
| json.zst9 | 2480 | 2229 | 0.90 | 2148 | 2038 | 0.95 |
| json.zst19 | 2704 | 2554 | 0.94 | 2586 | 2534 | 0.98 |
| text.zst1 | 7539 | 6584 | 0.88 | 7399 | 7358 | 1.00 |
| text.zst3 | 9700 | 9131 | 0.94 | 10959 | 11002 | 1.00 |
| text.zst9 | 10151 | 9876 | 0.97 | 11804 | 12034 | 1.02 |
| text.zst19 | 10178 | 9775 | 0.96 | 11606 | 12085 | 1.04 |
| skewed.zst1 | 3101 | 3029 | 0.98 | 3063 | 2845 | 0.93 |
| skewed.zst3 | 1663 | 1587 | 0.96 | 1554 | 1512 | 0.97 |
| skewed.zst9 | 960 | 794 | 0.83 | 819 | 719 | 0.88 |
| skewed.zst19 | 2927 | 2978 | 1.02 | 2729 | 2694 | 0.99 |
| random.zst3 | 8970 | 9003 | 1.00 | 11057 | 8965 | 0.81 |
| zeros.zst3 | 12162 | 11282 | 0.93 | 12846 | 12864 | 1.00 |
| dll100.zst1 | 1508 | 1526 | 1.01 | 1451 | 1469 | 1.01 |
| dll100.zst3 | 1753 | 1671 | 0.95 | 1681 | 1626 | 0.97 |
| dll100.zst9 | 2138 | 2034 | 0.95 | 2049 | 1980 | 0.97 |
| dll100.zst19 | 1858 | 1749 | 0.94 | 1795 | 1722 | 0.96 |
| multi.zst3 | 3271 | 3036 | 0.93 | 3259 | 3097 | 0.95 |

Every corpus shape reads at or under parity bulk except skewed.zst19 at 1.02, and the stream column holds 0.88 to 1.04 with random's 0.81 the widest win. Dll100's bulk band reads 0.94 to 1.01 and the stream band 0.96 to 1.01. The pull-size sweep behind the README figure agrees, with dll100 streaming x cells of 0.96 to 1.02 across 4 KiB to 1 MiB pulls. The remaining FSE-build residue and the copy-loop lumps are in [dec-gap](dec-gap.md).

## Encode single-thread bulk

Throughput and ratio are per shape, with checksums off on both sides. The tier column names the ladder tier and the pairing is 1, 3, 9, 13, 17 and 19 against libzstd. x is our time divided by zstd's, so below 1 means we are faster. These cells share the machine in pairs, so x is the comparable column.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---:|---:|---:|---:|---:|---:|
| fastest | json | 662 | 6.41 | 821 | 6.11 | 1.24 |
| fastest | text | 12157 | 309.23 | 8156 | 308.94 | 0.67 |
| fastest | skewed | 2595 | 2.00 | 1205 | 2.00 | 0.47 |
| fastest | random | 2094 | 1.00 | 1891 | 1.00 | 0.90 |
| fastest | zeros | 48603 | 32577 | 9932 | 32171 | 0.21 |
| fastest | dll100 | 504 | 4.36 | 516 | 2.19 | 1.02 |
| fast | json | 434 | 5.30 | 466 | 5.29 | 1.07 |
| fast | text | 12172 | 333.03 | 7128 | 332.90 | 0.58 |
| fast | skewed | 198 | 1.92 | 221 | 1.92 | 1.11 |
| fast | random | 2160 | 1.00 | 1943 | 1.00 | 0.90 |
| fast | zeros | 49067 | 32577 | 8572 | 32171 | 0.18 |
| fast | dll100 | 428 | 4.98 | 420 | 3.40 | 0.98 |
| balanced | json | 150 | 7.20 | 113 | 5.95 | 0.75 |
| balanced | text | 1807 | 384.66 | 1621 | 378.41 | 0.90 |
| balanced | skewed | 1788 | 2.00 | 72 | 1.84 | 0.039 |
| balanced | random | 2210 | 1.00 | 1375 | 1.00 | 0.61 |
| balanced | zeros | 31685 | 32577 | 1732 | 32202 | 0.055 |
| balanced | dll100 | 142 | 5.36 | 144 | 4.62 | 1.00 |
| best | json | 73 | 7.24 | 30 | 6.10 | 0.41 |
| best | text | 924 | 386.06 | 582 | 385.90 | 0.64 |
| best | skewed | 457 | 2.00 | 8 | 1.84 | 0.021 |
| best | random | 2028 | 1.00 | 124 | 1.00 | 0.062 |
| best | zeros | 32172 | 32577 | 625 | 32171 | 0.019 |
| best | dll100 | 26 | 5.36 | 31 | 4.67 | 1.17 |
| opt | json | 7 | 7.48 | 6 | 7.49 | 0.79 |
| opt | text | 928 | 408.84 | 418 | 410.11 | 0.46 |
| opt | skewed | 3 | 2.00 | 2 | 2.00 | 0.71 |
| opt | random | 2223 | 1.00 | 9 | 1.00 | 0.004 |
| opt | zeros | 38840 | 32577 | 816 | 32202 | 0.021 |
| opt | dll100 | 14 | 6.03 | 12 | 5.06 | 0.87 |
| ultra | json | 3 | 7.42 | 3 | 7.42 | 0.94 |
| ultra | text | 493 | 414.12 | 247 | 413.98 | 0.50 |
| ultra | skewed | 2 | 2.00 | 2 | 2.00 | 0.96 |
| ultra | random | 2149 | 1.00 | 6 | 1.00 | 0.003 |
| ultra | zeros | 44133 | 32577 | 590 | 32202 | 0.013 |
| ultra | dll100 | 9 | 6.32 | 8 | 5.28 | 0.94 |

The balanced row reads healthy in-pass with no lottery carry: json.balanced at x0.75 against R130's 0.77, text.balanced at 0.90 against 0.90, and the fast rows at 1.07 and 0.58. The best row carries the verdict family: json.best denser and faster at 7.24 against 6.10, skewed.best at 2.00 against 1.84 and 457 against 8 MiB/s, dll100.best at x1.17 through the Dense stock ring at 19,565,854 B. The opt and ultra rows hold the v0.7.1 family's gains at byte-identical output: json.opt 0.79 and json.ultra 0.94, text.opt 0.46 and text.ultra 0.50, dll100.opt 0.87 and dll100.ultra 0.94. We stay denser or at parity on json and text at every level, skewed wins everywhere, random and zeros tie or win, and dll is denser at every tier, dll100 balanced at 19,570,844 B against zstd's 22,701,602, 13.8 percent smaller, best 12.9, opt 16.1 and ultra 16.6. Checksums on versus off on our side read json.fast 1.00 and text.fast 0.85.

## Encode multi-thread bulk

Throughput is MiB/s at 8 workers with one pass, using a cold pool per call on both sides. The x8 column is our time divided by zstd's at the same worker count, and the ratio columns are at mt8. The 16-worker table is in the [matrix](matrix.md).

| cell | ours mt8 | zstd mt8 | x8 | ratio ours mt8 | ratio zstd mt8 |
|---|---:|---:|---:|---:|---:|
| json.fastest | 3908 | 4075 | 1.06 | 6.38 | 6.11 |
| json.fast | 2397 | 1004 | 0.40 | 5.30 | 5.31 |
| json.balanced | 405 | 202 | 0.50 | 7.19 | 5.95 |
| text.fastest | 20007 | 10083 | 0.52 | 309.15 | 39.78 |
| text.fast | 12283 | 2127 | 0.18 | 332.94 | 189.16 |
| text.balanced | 980 | 1218 | 1.23 | 384.59 | 378.30 |
| skewed.fastest | 4032 | 3234 | 0.79 | 2.00 | 2.00 |
| skewed.fast | 1193 | 626 | 0.53 | 1.92 | 1.92 |
| skewed.balanced | 755 | 119 | 0.16 | 2.00 | 1.84 |

Json.fastest.mt8 at x1.06 stays the one zstd MT win inside its known noise band of 0.95 to 1.65 across passes, and text.balanced at 1.23 is the shared strip build's cost against R130's 0.96, with three runs of this pass at 976 to 983 MiB/s. Every other cell is ahead, text.fastest at 0.52 against 0.56 and skewed.balanced at 0.16 against 0.14. The warm-pool reference reads zstd json.fast mt16 at 1539 MiB/s against R130's 1556.

## Streaming encode

Throughput uses 64 KiB pulls and interleaved medians, with single-thread and MT8 columns from the enc-stream-mt8-real section. x is our time divided by zstd's at the same mode, so below 1 means we are faster.

| json.fastest | 640 | 744 | 1.16 | 3419 | 1704 | 0.50 |
| json.fast | 450 | 432 | 0.96 | 2247 | 392 | 0.18 |
| json.balanced | 149 | 96 | 0.64 | 382 | 113 | 0.30 |
| json.best | 70 | 26 | 0.38 | 358 | 50 | 0.14 |
| json.opt | 7 | 5 | 0.76 | 31 | 7 | 0.22 |
| json.ultra | 3 | 2 | 0.89 | 11 | 3 | 0.28 |
| text.fastest | 6791 | 1700 | 0.25 | 7690 | 3864 | 0.51 |
| text.fast | 6448 | 5078 | 0.79 | 5608 | 1605 | 0.28 |
| text.balanced | 1501 | 1592 | 1.06 | 1196 | 925 | 0.79 |
| text.best | 966 | 833 | 0.86 | 199 | 303 | 1.51 |
| text.opt | 872 | 403 | 0.46 | 732 | 368 | 0.50 |
| text.ultra | 481 | 246 | 0.51 | 273 | 232 | 0.85 |

The corpus cells agree with the core enc-stream section on their shared cells, so no pairing split shows this session. Json.best reads 0.38 single-threaded and 0.14 at mt8, the near verdict holding through the streaming path. Text.best's mt8 cell reads 1.51 on an n=4 draw whose range runs 0.75 to 1.73. The balanced row reads healthy in both runs, text at 1491 and 1501 single-threaded. Unknown-size text.fastest streaming has zstd emitting 1.84 MB at ratio 18.3 against our 108 KB at ratio 309. The text opt and ultra stream-mt8 cells stop at 4 to 6 bimodal rounds, and the matrix provenance records their spread.

The real payloads' cells and the dll100 stream cells are in the [matrix](matrix.md) streaming section.

## Decode multi-thread scaling

Fixtures are the same files as in the single-thread table, and throughput is MiB/s at 1, 2, 4, 8 and 16 workers. The last column is zstd's single-thread streaming decode, because libzstd has no MT decode, so the scaling columns have no zstd counterpart.

| file | ours ST | mt2 | mt4 | mt8 | mt16 | zstd ST stream ref |
|---|---:|---:|---:|---:|---:|---:|
| json.zst3 | 2057 | 2595 | 2995 | 3152 | 3169 | 1745 |
| text.zst3 | 11878 | 11728 | 11696 | 11730 | 11694 | 11070 |
| skewed.zst9 | 967 | 1386 | 1589 | 1763 | 1708 | 718 |
| random.zst3 | 9689 | 9561 | 9649 | 9600 | 9115 | 8997 |
| dll100.zst3 | 1735 | 2464 | 2878 | 3086 | 3085 | 1626 |

Dll100 is measured through `files --threads`, with its reference taken from this pass's dll100.zst3 streaming cell. Json mt16 reads 1.82 times the reference and 1.54 times its own single-thread, dll100 1.90 and 1.78, skewed 1.82 times single-thread and 2.46 times the reference at mt8, text flat at 0.99, random at 0.94 to 0.99. The multi-frame payloads scale at 2.60 to 3.18 times single-thread at mt16 in the [matrix](matrix.md) files-multi table, and the real payloads reach 1.44 times the reference on jsonreal and 1.98 on textreal at mt16. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 (`todograph show 1`).

## Compression-ratio sweep

The sweep runs `zstdx-bench ratio` on 5 shapes, 6 tiers, bulk and stream modes and single-thread and 4-worker MT, one deterministic pass per cell with checksums off. The reported delta is ours over zstd's ratio minus 1, aggregated as a geo-mean, and every cell is roundtrip-gated. The geo-mean over 120 cells is **+9.51%**, the R130 value: every cell reproduces the R130 bytes on both sides. By mode it reads bulk single-thread +2.24%, bulk MT +11.92%, stream single-thread +12.30% and stream MT +11.95%. By shape it reads json +7.05%, text +40.27%, skewed +2.78%, random plus or minus zero and zeros +2.06%. The losing set is unchanged from R130 at identical bytes: text.opt at -0.29 to -0.31 percent, json.opt bulk-st at -0.13% and stream-st at -0.11%, json.fast MT at -0.12% to -0.14%, skewed.opt at -0.06% and skewed.ultra at -0.03 to -0.05%. The sweep ran its stock parallel-16 schedule in 87.5 s. Details are in the [matrix](matrix.md) ratio sections.

## Real-corpus record

The 48-cell ratio sweep reads a geo-mean of **+1.91%**, jsonreal **+3.49%** and textreal **+0.36%**, up from R130's +1.79% on the two moved cells, with the best row the strongest tier: +12.94 to +13.74 percent on jsonreal, +2.46 to +3.51 on textreal, and jsonreal.best.stream-mt at 2,754,919 bytes at +13.51%. The balanced row's MT cells carry the open residue: jsonreal reads +11.01 and +11.08 percent single-threaded, +10.91 bulk-mt after the shared strip build and +0.89 stream-mt, textreal +0.61 and +0.63 against +0.18 and -2.30, the worst recorded cell, the un-ported stream-side storage substitution tracked as todograph item 42.

Decode reads jsonreal at x0.97 to 1.04 on every cell and pull, textreal ahead at 0.87 to 0.96, and dll100 at 0.94 to 1.02. The MT rows scale jsonreal.zst3 to 1.44 and textreal.zst3 to 1.98 times the zstd stream reference at mt16. Bulk single-thread encode reads jsonreal fastest x1.33, balanced 1.11 at +11.01 percent size, best 1.22 at +12.94, and textreal fastest 1.86, balanced 1.40, best 1.81. Streaming reads the real payloads at fast x1.00 and balanced 1.02 on jsonreal, textreal fastest and balanced at 1.70 and 1.25, and stream-mt8 wins the jsonreal balanced and deep rows with balanced at 0.44 and opt at 0.24 while textreal's fastest and balanced trail at 2.30 and 1.11. The stream ladder covers all five payloads and feeds the README encode figure. The bulk-MT real axes stay unrecorded: the matrix tool routes raw payloads through the enc-st, enc-stream and enc-feed modes only.

## Open and closed deficits

Each row names a measured deficit and its status in this pass. The x figures are wall-time ratios, so values below 1 mean we are faster.

| Deficit | Status in this pass |
|---|---|
| Small-payload level 9 | Closed on 2026-09-28. The flip was the small-src btlazy swap, now an 8 KiB head verdict with a 48-distinct bar. The cells read json level 9 at x1.10, 0.94, 0.67 and 1.02 at 1K, 4K, 64K and 1M on the stock row, text at 1.80, 1.53, 2.86 and 1.01 on the swap row. The level 1 slide at 1K-4K remains the accepted trade |
| Json chain rows 5-8 and 10-12 | Closed on 2026-10-01 with the head-gated attempts diet. The rows carry the ladder at x1.07 to 1.34 and the byte wins against zstd, with the mechanism and `RowAttempts::Light` in [matchers](../perf/matchers.md) |
| text.balanced bulk-MT speed | Reopened on 2026-11-30. The reach-band shared strip build (1f524b03) reads x1.23 at mt8 and 1.24 at mt16 against R130's 0.96, at 980 MiB/s against 1229, and the same-binary latch A/B reads 998 to 1013 armed against 1175 to 1208 disarmed. The build buys +5.91 percent ratio on jsonreal.balanced.bulk-mt and +0.45 on textreal. Stream-mt8 reads 0.79, the single-thread bulk cell reads 0.90, and ratio holds +1.65 to +1.71% denser than zstd-9. Tracked as todograph item `mt-shared-strip-cost` |
| Decode single-thread on compressible shapes | Closed on 2026-11-02 by the libzstd-shaped sequence loop: x0.83 to 1.02 bulk and 0.88 to 1.04 stream on json, text and skewed this pass. The dll100 band reads 0.94 to 1.01 bulk, with the attribution in [dec-gap](dec-gap.md) |
| Best-tier core | Closed on 2026-11-25 by the store gate with the per-frame tree-domain verdict and the verdict fix. Json.best reads x0.41 in-pass at 73 MiB/s, skewed.best x0.021 at 457 MiB/s, at 13.5 and 7.7 percent denser output past the balanced-tier cells. Dll100.best keeps a measured residue at x1.17 through the Dense stock ring, with the mechanism in [matchers](../perf/matchers.md) |
| json opt and ultra | The v0.7.1 opt-tier family's gains hold at unchanged bytes: opt x0.79 bulk and 0.76 stream, ultra 0.94 and 0.89, dll100.opt 0.87 at 16.1 percent fewer bytes, with the deep-row attribution in [enc-dll-gap](enc-dll-gap.md) |
| json.fastest | x1.24 single-thread and 1.06 mt8, both inside the cells' known spreads. The steady scan loop's branch-mispredict budget sets a realistic ceiling of about x1.3 to 1.4, and the issue-and-serialization decomposition closed the asm family. Json.fast reads 1.07 against R130's 1.00 |
| MT decode scaling | Skewed runs 1.82 times single-thread at mt8 and 2.46 times the reference, the multi-frame payloads 2.60 to 3.18 times single-thread at mt16, json mt16 1.82 times the reference, dll100 1.90, text flat at 0.99, and the real payloads 1.44 on jsonreal and 1.98 on textreal at mt16. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 |
| dll100 balanced | Bulk reads x1.00 in-pass at -13.8% size, with best at 1.17 through the Dense stock ring and the deep rows ahead at 0.87 and 0.94. The chain chase remains, with its differential attribution in [enc-dll-gap](enc-dll-gap.md). Fastest and fast are speed near-parity at 1.02 and 0.98 carrying -49.8% and -31.8% size |
| text single-thread stream fastest and fast | Closed on 2026-11-21 by the pooled window capacity shrink at level-down (a5050ae4). The cells read 6791 and 6448 MiB/s at x0.25 and 0.79 this pass. The mechanism and reproducer of the one-sided family stay recorded in the [workflow pitfalls](../pitfalls/workflow/measurement.md) |
| Balanced-row layout lottery | Dormant this pass: the balanced row read healthy in the enc-stream section, text at 1501 MiB/s, and the enc-st bulk cells at 0.75 and 0.90, with no solo-median carry anywhere. The family's record and trigger stay in the [workflow pitfalls](../pitfalls/workflow/measurement.md): a preceding row in the same process scatters the pooled single-thread core's layout |
| Fast-row screen tax on compressible-flat data | Random fastest and fast read x0.90 and 0.90 from the shortened bar leg plus the 1 MiB twin-scan reject, a deliberate arming-recall bound. Zeros fastest and fast read 0.21 and 0.18, and skewed chain rows read at or below 0.06. Every cell still wins |
| Ratio residues | Json.opt at -0.11 to -0.13% and text.opt stream-mt at -0.31% from the fill-descent cut inside its +0.5 percent bar, json.fast MT at -0.12% to -0.14%, skewed.opt at -0.06% and skewed.ultra at -0.03 to -0.05% as near-ties, and the dictionary small-payload parse on the encoding side. All at R130's exact bytes. On the real axes the opt and ultra MT cells read -0.60 to -1.81 percent where their single-thread cells read at or near parity |
| dll100 streaming-MT encode | Stream-mt8 trails libzstd-mt8 at three of six tiers: fastest x1.77, balanced 1.25 and best 1.64; leads at fast 0.48, opt 0.47 and ultra 0.65. Zstd's 1818 MiB/s fastest headline buys 48 MB of output against our 24 MB, so the two run at different output sizes |
| Real-corpus stream-side storage substitution | The balanced row's stream-mt cells read +0.89% on jsonreal and -2.30% on textreal against libzstd, where their bulk-mt cells read +10.91% and +0.18% after the shared strip build, the un-ported stream side of the plain-lattice substitution, with the reach-band history forms in [mt-stream](../perf/mt-stream.md) and the record tracked as todograph item 42 |
| Placement-phase regressions | Closed class since 2026-10-25: the nbSeq emit fix shifted the dubt count loop onto a 64-byte line boundary for a 10% dll100.best loss at identical instruction counts. The R32 two-copy entry stub in `count_run` now pins the loop head at a phase of 31 or less, following `extend_match_aligned`. The full walk is in [matchers](../perf/matchers.md) |
