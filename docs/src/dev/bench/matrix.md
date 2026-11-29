# Bench Matrix (2026-11-30)

This page holds the raw measurement tables for the 2026-11-30 release pass. Each section states what the table measures and how to read its columns. Throughout the page `x = ours_time / zstd_time`, so values below 1 mean we are faster, throughput is MiB/s of raw input, and ratio is input bytes divided by output bytes. The comparison target is libzstd 1.6.0 with `zstdmt` enabled, reached through the zstd crate's zstd-sys 2.2.0 binding. Conclusions are in [snapshot.md](snapshot.md), and earlier archives from the 2026-11-25 R130, 2026-11-23 R111, 2026-11-21 R110, 2026-11-16 R109, 2026-11-07 R104, 2026-11-03 R94, 2026-11-02 R89, 2026-11-01 R86 and the 2026-10-31, 10-30, 10-25, 10-18, 10-01, 09-28, 09-27 and 09-19 passes live in this file's git history.

## Run provenance

The pass ran on the v0.7.3 release tree, as individual sections under the shared machine lock rather than one `bash bench/pass.sh all` invocation, with no other bench session inside a section. The machine is an AMD Eng Sample 100-000000870-32_Y, a Zen4-class part with 32 visible cores, AVX-512 and BMI2, a maximum clock of 5386 MHz, and the same machine as every pass since 09-12. The toolchain is rustc 1.102.0-nightly (5f4effd57 2026-11-13), unchanged since R110, in the release profile with codegen-units set to 1. The reference side is unchanged since R130, and the harness header reads `libzstd 1.6.0, binding 10600`. The corpus is unchanged, with json.raw from 2026-09-15 and the other four shapes from 2026-09-07, `bench/big/dll100.*` the same 2026-09-19 set with dll100.raw at 104857600 bytes, and the real payloads built by `bench/gen_real.sh` from the same pinned downloads as the 2026-11-24 calibration. The suites were green on the release tree: 833 workspace nextest tests, 25 doctests, 326 no-default-features tests, 595 paranoid lib tests, the ffi C harness against the pinned reference tree reading 0 failures, and a parity stride sample reading PARITY OK with 0 hard divergences, 36 oneshot asymmetries and 16 block-cap. Roundtrip verification was on for every cell. The ratio section ran its stock parallel-16 schedule in 87.5 s and the real-axis sweep in 41.2 s.

The dependency lock moved before the pass, within patch releases: arrayvec 0.7.9, find-msvc-tools 0.1.16, gungraun and gungraun-runner 0.20.1, gungraun-macros 0.10.1, with bitflags 2.13.2, cfg_aliases 0.2.2 and nix 0.32.0 arriving as transitive crates. None of them is a direct dependency of a workspace crate. Clippy fixes on the release tree carry allows with their reasons on the Huffman rebuild and the unaligned stores, a `std` gate on the LDM probe freeze, and iterator forms in a bench command and a stream test. The binary built at 14422dd6 without them reads inside the release binary's spreads on all 27 cells of the attribution lane's narrowed set.

Two investigation lanes followed the MT encode moves against R130. A commit ladder of eight binaries from v0.7.2 to the release tree places one real move: text.balanced.mt8 falls from 1260 MiB/s at 869ecf05 to 978 at 1f524b03 and stays at 976 to 980 through every later commit, over a reference flat inside 1163 to 1245 and at an unchanged frame size. A same-binary latch A/B with the shared strip build armed against disarmed reads 998 to 1013 against 1175 to 1208 MiB/s. The commit's gate measured the jsonreal and textreal walls alone, and the synthetic text cell loses 22 percent there.

The other MT cells that looked moved against R130 read inside their run-to-run spread once the v0.7.2 binary runs in this pass's section shape. Skewed.balanced.mt8 is bimodal at 604 to 757 MiB/s on every binary. The dll100 balanced stream-mt8 cell reads 153 to 175 on the v0.7.2 binary and 141 to 167 on the release binary. The text opt and ultra stream-mt8 cells match their R130 values at a 3000 ms budget, where the stock 500 ms budget leaves them 4 to 6 bimodal rounds. The stream MT core never constructs the shared strip job, so 1f524b03 cannot reach the open-stream cells.

No fix is validated at the cut. The shared strip build stays for its ratio gain on the two moved cells of the real-axis sweep, and todograph item `mt-shared-strip-cost` carries the throughput cost.

The window since the R130 pass and the v0.7.2 cut carries 15 commits. The engine commits are the fast rows' per-sequence emit trim (8996274c), the pledged stream's windowed capture band (869ecf05), the reach-band shared strip build for the balanced row's MT jobs (1f524b03), the X2 Huffman build diet (b5fe6672), the level-1 fastest scan census (749454bd), the LDM alphabet gate over the job's fed window (b4b73371), the pledged stream's extent reservation (5bacda21), the per-block entropy rebuild diet (7f640e86), the FFI single-threaded burst held in the core (caf34968) and the stream buffer generation swap (14422dd6). Determinism: the core-five sweep reproduces all 120 R130 cells byte for byte on both sides, and the full ladder reproduces all 110 rows. The real-axis sweep moved two cells, both in the balanced row's bulk-mt mode, and the stream path moved dll100.ultra.stream-mt8 from 19,371,225 to 19,371,298 B inside the 1f524b03 to b4b73371 step, the one size line that moved in the attribution lane's binaries.

The timing harness is unchanged from R130: the enc-st and enc-stream single-thread cells run two at a time, so the header reads `st cells parallel 2`; a warmup round pair at eight times the budget runs twice instead of three; asymmetric cells stop once the slow side spent the full budget and the fast side one sixteenth of it; and every timed encode cell gates on its own last round. The dec-st section stays serial, the stream-ladder section passes `--parallel 1` per the [methodology](methodology.md) page, and absolute MiB/s on the shared cells reads below the serial readings of every pre-R86 table, so cross-pass comparisons on those cells use x. The README figures read this pass's logs through `bench/plot_readme.py`: the decode figure from `dec-st-real.log`, `dec-mt-real.log` and `files-dll.log`, the encode pareto from the stream ladder under `bench/data/stream-ladder-20261130/`, and the stream-mt8 figure from `enc-stream-mt8-real.log`.

## Decode single-thread

Throughput is MiB/s of raw data for bulk and streaming decode with 64 KiB pulls. x is our time divided by zstd's time, so below 1 means we are faster, and the harness spread is at most ±0.01 on every cell.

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

Every corpus shape reads at or under parity bulk except skewed.zst19 at 1.02, with skewed.zst9 the widest win at 0.83, and the stream column holds 0.88 to 1.04 with random's 0.81 the widest win. Every cell sits within 0.02 of its R130 x. The dll100 bulk band reads 0.94 to 1.01 and the stream band 0.96 to 1.01. The multi payload reads x0.93 bulk and 0.95 stream against libzstd in its first interleaved cell, and its solo single-thread decode reads 3428 MiB/s in the files-multi section below.

## Decode single-thread, real corpus

The real payloads run the same interleaved bulk and streaming cells as the section above, with the streaming rows at five pull sizes. The table carries the 64 KiB pull. The jsonreal stream band across every pull reads 1.00 to 1.04, textreal 0.88 to 0.96, the dll100 rows 0.96 to 1.02 and the multi payload 0.94 to 0.95.

| file | bulk ours | bulk zstd | bulk x | stream ours | stream zstd | stream x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 2946 | 2960 | 1.01 | 2832 | 2913 | 1.03 |
| jsonreal.zst3 | 2965 | 2910 | 0.98 | 2853 | 2858 | 1.00 |
| jsonreal.zst9 | 2974 | 2900 | 0.97 | 3111 | 3156 | 1.02 |
| textreal.zst1 | 1807 | 1714 | 0.95 | 1722 | 1643 | 0.95 |
| textreal.zst3 | 1568 | 1367 | 0.87 | 1492 | 1314 | 0.88 |
| textreal.zst9 | 1664 | 1451 | 0.87 | 1479 | 1324 | 0.90 |
| multi.zst3 | 3270 | 3050 | 0.93 | 3255 | 3086 | 0.95 |

Jsonreal decodes at 0.97 to 1.04 of the reference time on every cell, textreal ahead at 0.87 to 0.96 with its widest wins on the zst3 and zst9 cells. This section is the README decode figure's data source.

## Decode multi-thread scaling

Throughput is MiB/s at 1, 2, 4, 8 and 16 workers, and libzstd has no MT decode, so the reference column is its single-thread streaming cell. The dll row comes from `files --threads`, the solo tool at the same budget, with its reference taken from this pass's `dll100.zst3` streaming cell.

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| json.zst3 | 2057 | 1745 | 2595 | 2995 | 3152 | 3169 |
| text.zst3 | 11878 | 11070 | 11728 | 11696 | 11730 | 11694 |
| skewed.zst9 | 967 | 718 | 1386 | 1589 | 1763 | 1708 |
| random.zst3 | 9689 | 8997 | 9561 | 9649 | 9600 | 9115 |
| dll100.zst3 | 1735 | 1626 | 2464 | 2878 | 3086 | 3085 |

Json mt16 runs at 1.82 times the reference and 1.54 times its own single-thread, dll100 mt16 at 1.90 times the reference and 1.78 times its own. Skewed reads 1.82 times single-thread and 2.46 times the reference at mt8, with mt16 at 1.77 and 2.38. Text stays flat at 0.99 and random at 0.94 to 0.99 times single-thread. The remaining walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 (`todograph show 1`).

The real payloads run the same solo scaling section, and their denser frames give the segment-parallel decoder more work per staging span:

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 | 2769 | 2880 | 3715 | 4147 | 4277 | 4157 |
| textreal.zst3 | 1635 | 1311 | 2168 | 2573 | 2811 | 2601 |

Jsonreal mt16 reads 1.44 times the reference and textreal mt16 1.98, against the corpus cells' 0.94 to 2.38 band. Textreal scales to 1.59 times its single-thread decode at mt16 and peaks at mt8 with 2811 MiB/s.

The files-multi section times the four multi-frame payloads at every worker count, the lane budget's home ground:

| payload | ST | mt2 | mt4 | mt8 | mt16 | mt16 / ST |
|---|---:|---:|---:|---:|---:|---:|
| multi.zst3 | 3428 | 4385 | 6214 | 9225 | 9738 | 2.84 |
| multi_small.zst3 | 2520 | 2883 | 4375 | 6101 | 6549 | 2.60 |
| multi_balanced.zst3 | 2512 | 3221 | 4077 | 6013 | 7995 | 3.18 |
| multi_twodom.zst3 | 3433 | 4415 | 4881 | 4884 | 5313 | 1.55 |

Multi Balanced at mt16 runs 3.18 times its single-thread decode, multi 2.84 and multi_small 2.60, against the single-frame corpus cells' 0.94 to 1.82 band, so the lane budget's staging split holds at release scale. The two-domain payload scales at 1.55, its second frame's restart-poor half setting the pace, which is the R101 twodom pricing's predicted shape.

## Encode single-thread bulk

Throughput and ratio are per shape with checksums off on both sides, and the tier column names the ladder tier. The pairing is libzstd levels 1, 3, 9, 13, 17 and 19, and x is our time divided by zstd's, so below 1 means we are faster. These cells share the machine in pairs, so the absolute MiB/s reads below the serial tables and x is the comparable column.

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

The best row keeps its R130 shape: json.best at 73 MiB/s x0.41 and skewed.best at 457 MiB/s x0.021 against zstd's 30 and 8, and dll100.best at 26 MiB/s x1.17 in its Dense class at 19,565,854 B. The balanced row reads json 0.75, text 0.90 and skewed 0.039. Json.fast reads 434 MiB/s against zstd's 466 at x1.07, where R130 read 1.00, and skewed.fast reads 1.11 against 1.04. Json.fastest reads 662 MiB/s at x1.24 against R130's 616 at 1.33, and text.fastest 12157 at 0.67. Zeros reads x0.13 to 0.21. The dll rows keep their landed geometry: fastest 1.02, fast 0.98, balanced 1.00 at 19,570,844 B against zstd's 22,701,602, best 1.17, opt 0.87 and ultra 0.94.

## Encode single-thread bulk, real corpus

The real payloads run the same six-tier cells. Dll100's rows sit in the table above, measured in the same section.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---:|---:|---:|---:|---:|---:|
| fastest | jsonreal | 842 | 7.94 | 1116 | 7.89 | 1.33 |
| fastest | textreal | 243 | 2.47 | 451 | 2.45 | 1.86 |
| fast | jsonreal | 753 | 9.11 | 855 | 9.09 | 1.14 |
| fast | textreal | 244 | 2.82 | 260 | 2.82 | 1.07 |
| balanced | jsonreal | 192 | 11.86 | 217 | 10.69 | 1.11 |
| balanced | textreal | 51 | 3.23 | 72 | 3.21 | 1.40 |
| best | jsonreal | 35 | 12.20 | 43 | 10.81 | 1.22 |
| best | textreal | 6 | 3.44 | 10 | 3.33 | 1.81 |
| opt | jsonreal | 14 | 12.16 | 13 | 12.19 | 0.92 |
| opt | textreal | 5 | 3.57 | 4 | 3.59 | 0.84 |
| ultra | jsonreal | 8 | 12.75 | 7 | 12.76 | 0.80 |
| ultra | textreal | 3 | 3.68 | 3 | 3.68 | 0.99 |

The tier map matches the 2026-11-24 calibration: the fast tiers lose their synthetic amplification (jsonreal fastest at x1.33 against the synthetic 1.24, textreal fastest at 1.86 against 0.67), the balanced tier stays denser but slower (jsonreal at +11.01 percent size and x1.11, textreal at +0.61 and 1.40), and the deep tiers read near parity or ahead (jsonreal opt and ultra at 0.92 and 0.80, textreal at 0.84 and 0.99). Jsonreal.best reads +12.94 percent against libzstd-13 at 2,749,265 B and x1.22, and textreal.best x1.81.

The section ran twice. The first run read jsonreal.best at 31 MiB/s x1.35 and textreal.balanced at 50 MiB/s x1.45, and the recorded run reads 35 at 1.22 and 51 at 1.40, against R130's 33 at 1.18 and 53 at 1.37. Jsonreal.best reads 4 to 15 percent behind R130 across the two runs on an n=3 cell, and textreal.balanced 2 to 6 percent behind.

## Encode multi-thread bulk

Throughput is MiB/s with a cold pool per call on both sides, at 8 workers in the first table and at 16 in the second, and the ratio columns sit at the table's worker count. The x8 and x16 columns are our time divided by zstd's at the same worker count, so below 1 means we are faster. The enc-mt16 section is recorded this pass.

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

| cell | ours mt16 | zstd mt16 | x16 | ratio ours mt16 | ratio zstd mt16 |
|---|---:|---:|---:|---:|---:|
| json.fastest | 5529 | 1748 | 0.32 | 6.35 | 6.11 |
| json.fast | 3275 | 1013 | 0.32 | 5.30 | 5.31 |
| json.balanced | 527 | 198 | 0.37 | 7.19 | 5.95 |
| text.fastest | 17829 | 2194 | 0.12 | 309.08 | 39.78 |
| text.fast | 10975 | 2131 | 0.19 | 332.94 | 189.16 |
| text.balanced | 992 | 1241 | 1.24 | 384.59 | 378.30 |
| skewed.fastest | 3525 | 1528 | 0.44 | 2.00 | 2.00 |
| skewed.fast | 1618 | 630 | 0.39 | 1.92 | 1.92 |
| skewed.balanced | 692 | 119 | 0.18 | 2.00 | 1.84 |

Text.balanced.mt8 reads 980 MiB/s at x1.23 against R130's 1229 at 0.96, with three runs of this pass at 980, 976 and 983 over a reference that reads 1218 MiB/s against R130's 1202, and mt16 reads 992 at 1.24. The reach-band shared strip build carries the whole move, as the provenance records, and the cell turns from 4 percent ahead of libzstd to 23 percent behind it. Skewed.balanced.mt8 reads 755 at x0.16, with runs at 755, 622 and 634 inside the cell's bimodal band.

Every other cell holds or improves. Text.fastest.mt8 reads 20007 MiB/s at x0.52, text.fast 0.18, json.balanced 0.50 and skewed.fast 0.53. Json.fastest.mt8 at x1.06 stays the one zstd MT win, inside the cell's known noise band of 0.95 to 1.65 across passes. At 16 workers text.fastest reads 17829 MiB/s at x0.12, and the balanced row reads json 0.37, text 1.24 and skewed 0.18.

## Encode streaming

Throughput uses 64 KiB pulls and interleaved medians, with single-thread and MT8 columns from the enc-stream-mt8-real section, which covers the corpus, the real payloads and dll100 in one run. x is our time divided by zstd's at the same mode, so below 1 means we are faster.

| cell | ST ours | ST zstd | ST x | MT8 ours | MT8 zstd | MT8 x |
|---|---:|---:|---:|---:|---:|---:|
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
| jsonreal.fastest | 808 | 1008 | 1.25 | 1179 | 1910 | 1.62 |
| jsonreal.fast | 740 | 737 | 1.00 | 1085 | 617 | 0.57 |
| jsonreal.balanced | 189 | 196 | 1.02 | 440 | 188 | 0.44 |
| jsonreal.best | 33 | 41 | 1.20 | 89 | 73 | 0.83 |
| jsonreal.opt | 14 | 12 | 0.81 | 58 | 14 | 0.24 |
| jsonreal.ultra | 7 | 6 | 0.79 | 25 | 7 | 0.28 |
| textreal.fastest | 251 | 426 | 1.70 | 633 | 1435 | 2.30 |
| textreal.fast | 257 | 250 | 0.97 | 622 | 242 | 0.39 |
| textreal.balanced | 51 | 64 | 1.25 | 119 | 133 | 1.11 |
| textreal.best | 6 | 11 | 1.78 | 24 | 22 | 0.91 |
| textreal.opt | 5 | 4 | 0.72 | 18 | 5 | 0.30 |
| textreal.ultra | 3 | 3 | 0.94 | 10 | 4 | 0.37 |

The corpus cells agree with the core enc-stream section on their shared cells. Json.best reads 70 MiB/s at x0.38 single-threaded and 358 at x0.14 at mt8, the near verdict holding through the streaming path. Text.balanced reads 1501 at x1.06 single-threaded and 1196 at x0.79 at mt8. Text.best.stream-mt8 reads x1.51 on an n=4 draw whose range runs 0.75 to 1.73. The text opt and ultra stream-mt8 cells read x0.50 ±0.022 and 0.85 ±0.120 on 6 and 4 bimodal rounds, and the attribution lane reads them alike for the v0.7.2 binary and this tree at a 3000 ms budget.

On the real payloads the fast tiers read at parity single-threaded, jsonreal fast x1.00 and textreal fast 0.97, and the deep tiers read ahead on jsonreal opt and ultra at 0.81 and 0.79 and on textreal opt at 0.72. The balanced row trails at 1.02 on jsonreal and 1.25 on textreal, and the fastest tiers at 1.25 and 1.70. Stream-mt8 wins the jsonreal balanced and deep rows at x0.44, 0.24 and 0.28 and trails at fastest 1.62 and best 0.83. Textreal's stream-mt8 reads fastest 2.30, balanced 1.11 and best 0.91, and wins fast, opt and ultra at 0.39, 0.30 and 0.37. Unknown-size text.fastest streaming has zstd emitting 1.84 MB at ratio 18.3 against our 108 KB at ratio 309.

The dll100 cells from the same run:

| cell | ST ours | ST zstd | ST x | MT8 ours | MT8 zstd | MT8 x |
|---|---:|---:|---:|---:|---:|---:|
| dll100.fastest | 493 | 497 | 1.00 | 1001 | 1818 | 1.77 |
| dll100.fast | 428 | 386 | 0.90 | 848 | 406 | 0.48 |
| dll100.balanced | 143 | 132 | 0.92 | 155 | 192 | 1.25 |
| dll100.best | 27 | 29 | 1.07 | 51 | 84 | 1.64 |
| dll100.opt | 13 | 10 | 0.78 | 52 | 24 | 0.47 |
| dll100.ultra | 9 | 9 | 0.96 | 27 | 18 | 0.65 |

The dll100 stream cells read single-thread fastest 493 against 497 at x1.00, fast 428 against 386 at 0.90, balanced 143 against 132 at 0.92, best 27 against 29 at 1.07, opt 13 against 10 at 0.78 and ultra 9 against 9 at 0.96. Stream-mt8 reads fastest 1001 against 1818 at x1.77, fast 848 against 406 at 0.48, balanced 155 against 192 at 1.25, best 51 against 84 at 1.64, opt 52 against 24 at 0.47 and ultra 27 against 18 at 0.65.

## Stream ladder

The stream-ladder section runs `matrix --mode enc-stream --full-ladder --no-mt --parallel 1` over json, text, jsonreal, textreal and dll100, levels 1-22 on both sides at 64 KiB pulls, and feeds the README encode figure cell by cell. All 110 sizes reproduce the 2026-11-26 ladder byte for byte on both sides, and no cell's x moved by 15 percent or more.

## Compression-ratio sweep

The sweep runs `zstdx-bench ratio` on the 5 synthetic shapes, 6 tiers, bulk and stream modes and single-thread and 4-worker MT, one deterministic pass per cell with checksums off. The delta is ours over zstd's ratio minus 1, aggregated as a geo-mean, and every cell is roundtrip-gated. The wall time is 87.5 s at the stock parallel 16.

The geo-mean over 120 cells is **+9.51%**, the R130 value on identical bytes. By mode it reads bulk single-thread **+2.24%**, bulk MT **+11.92%**, stream single-thread **+12.30%** and stream MT **+11.95%**. By shape it reads json +7.05%, text +40.27%, skewed +2.78%, random plus or minus zero and zeros +2.06%.

Every one of the 120 cells reproduces the R130 sizes byte for byte on both sides. The losing set is unchanged: text.opt at -0.29 to -0.31 percent across its modes, json.opt bulk-st at -0.13% and stream-st at -0.11% with the MT modes at parity, json.fast bulk MT at -0.14% and stream MT at -0.12%, skewed.opt at -0.06% and skewed.ultra at -0.03 to -0.05%. Random ties byte-exact at every cell, and text.balanced reads +1.65 to +1.71%.

## Real-corpus ratio sweep

The same sweep over the two real shapes runs 48 cells and took 41.2 s. The geo-mean is **+1.91%**, up from R130's +1.79%, reading jsonreal **+3.49%** and textreal **+0.36%**. By mode it reads bulk-st +2.30%, bulk-mt +2.05%, stream-st +2.38% and stream-mt +0.92%. The best row is the strongest tier at +8.06 to +8.51 percent by mode over the two shapes, +12.94 to +13.74 on jsonreal alone, and jsonreal.best.stream-mt reads 2,754,919 B at +13.51% against libzstd's 3,127,129.

The two moved cells sit in the balanced row's bulk-mt mode, where the shared strip build replaced the per-job clear-plus-fill: jsonreal.balanced.bulk-mt from 3,012,775 to 2,852,298 B and its delta from +5.00% to +10.91%, textreal.balanced.bulk-mt from 10,480,749 to 10,434,286 B and from -0.27% to +0.18%.

The recorded deficits sit in the stream side of the balanced row and the MT modes of the deep tiers. Jsonreal.balanced reads +11.01% bulk-st and +11.08% stream-st against +0.89% stream-mt. Textreal.balanced reads +0.61% and +0.63% single-threaded against -2.30% stream-mt, the worst cell of the sweep, tracked as todograph item 42. Jsonreal.opt reads -1.81% and jsonreal.ultra -0.60% at mt, textreal.opt -1.66% and textreal.ultra -1.23%, against -0.25, -0.03, -0.73 and 0.00 single-threaded.

## Full numeric ladder

The cell text reads ours/zstd throughput followed by the x ratio. Cells whose three minimum rounds already cover the 500 ms budget stop at n=3, which affects json levels 6-22 and skewed 4-22, so those absolutes carry the widest drift band and share the machine in pairs. The asymmetric-cell cap stops random levels 17-22 at n of 3 to 5. x is our time divided by zstd's, so below 1 means we are faster. Every ladder size reproduces the R130 bytes on both sides.

### Ladder speed

| level | json | text | skewed | random | zeros |
|---|---|---|---|---|---|
| 1 | 650/810 x1.25 | 11884/8025 x0.68 | 2587/1194 x0.46 | 2028/1895 x0.93 | 44831/9907 x0.22 |
| 2 | 522/600 x1.15 | 11929/7980 x0.67 | 2556/850 x0.33 | 2015/1920 x0.95 | 44712/9966 x0.22 |
| 3 | 435/459 x1.06 | 11668/6989 x0.60 | 199/216 x1.09 | 2008/1853 x0.92 | 43517/8366 x0.19 |
| 4 | 441/444 x1.01 | 9970/6560 x0.66 | 148/160 x1.08 | 1974/1826 x0.92 | 47622/8447 x0.18 |
| 5 | 193/258 x1.34 | 6639/4500 x0.68 | 2106/125 x0.059 | 2132/1659 x0.77 | 45503/6288 x0.14 |
| 6 | 142/185 x1.30 | 5248/2532 x0.48 | 1941/105 x0.054 | 2152/1618 x0.76 | 45040/2769 x0.062 |
| 7 | 125/162 x1.29 | 4559/2409 x0.53 | 1959/98 x0.051 | 2155/1561 x0.73 | 44874/2744 x0.061 |
| 8 | 101/124 x1.22 | 3781/1611 x0.43 | 1837/80 x0.043 | 2173/1617 x0.74 | 41526/1762 x0.042 |
| 9 | 148/110 x0.75 | 1811/1620 x0.89 | 1713/69 x0.041 | 2199/1376 x0.63 | 30920/1734 x0.055 |
| 10 | 65/84 x1.26 | 3165/1453 x0.46 | 1644/54 x0.032 | 2216/923 x0.42 | 39935/1661 x0.041 |
| 11 | 50/58 x1.16 | 2566/1339 x0.54 | 1684/32 x0.019 | 2187/1064 x0.49 | 42718/1678 x0.039 |
| 12 | 45/48 x1.07 | 2490/770 x0.31 | 1449/20 x0.014 | 1882/506 x0.26 | 41335/900 x0.022 |
| 13 | 71/29 x0.40 | 980/579 x0.59 | 468/8 x0.018 | 2090/114 x0.054 | 31641/626 x0.020 |
| 14 | 59/21 x0.36 | 876/487 x0.55 | 160/8 x0.048 | 2132/75 x0.035 | 30647/544 x0.018 |
| 15 | 55/13 x0.21 | 832/380 x0.46 | 164/6 x0.036 | 2059/71 x0.034 | 30606/482 x0.016 |
| 16 | 8/8 x0.99 | 946/485 x0.51 | 3/4 x1.61 | 2047/11 x0.005 | 43196/987 x0.023 |
| 17 | 7/6 x0.82 | 941/425 x0.45 | 3/2 x0.70 | 2182/9 x0.004 | 37617/810 x0.022 |
| 18 | 4/4 x1.05 | 538/356 x0.66 | 2/2 x0.97 | 3497/8 x0.002 | 33636/793 x0.023 |
| 19 | 3/3 x0.88 | 495/243 x0.49 | 2/1 x0.82 | 3402/6 x0.002 | 30957/592 x0.019 |
| 20 | 3/2 x0.75 | 316/188 x0.60 | 2/1 x0.74 | 2115/5 x0.003 | 30882/356 x0.011 |
| 21 | 2/2 x0.83 | 309/129 x0.42 | 1/1 x0.88 | 2091/7 x0.003 | 27125/203 x0.008 |
| 22 | 2/1 x0.53 | 324/117 x0.36 | 1/1 x0.89 | 2065/9 x0.004 | 26272/174 x0.007 |

Json 13-15 read x0.21 to 0.40 at the store gate's bytes, and skewed 13-15 x0.018 to 0.048 against zstd's 6 to 8 MiB/s. Skewed reads behind at levels 3 and 4, 1.09 and 1.08, and at level 16, 1.61. Json's deep rows read 0.53 to 1.05, and text keeps its chain-row wins at levels 12-22, x0.31 to 0.68, with the balanced level 9 cell at 0.89. Random levels 17-19 read 2182 to 3497 MiB/s at byte-exact ratio 1.00 through the raw-block fast path. Zeros reads 26272 to 47622 MiB/s at x0.007 to 0.22, the free noise-calibration cell. Cross-pass absolute moves on the deep rows stay inside the wander the methodology records for the n=2 and n=3 class.

### Ladder ratio

The ratio table reads ours over zstd at the same numeric level, where a higher number means we are denser. Every row reproduces the R130 bytes.

| level | json | text | skewed | random | zeros |
|---|---:|---:|---:|---:|---:|
| 1 | 6.41/6.11 | 309.23/308.94 | 2.00/2.00 | 1.00/1.00 | 32577/32171 |
| 2 | 6.39/5.73 | 312.55/315.95 | 2.00/2.00 | 1.00/1.00 | 32577/32171 |
| 3 | 5.30/5.29 | 333.03/332.90 | 1.92/1.92 | 1.00/1.00 | 32577/32171 |
| 4 | 5.29/5.28 | 333.26/333.23 | 1.81/1.81 | 1.00/1.00 | 32577/32171 |
| 5 | 5.86/5.57 | 356.06/358.32 | 2.00/1.86 | 1.00/1.00 | 32577/32171 |
| 6 | 6.63/5.76 | 367.53/370.17 | 2.00/1.86 | 1.00/1.00 | 32577/32202 |
| 7 | 6.75/5.84 | 372.60/374.93 | 2.00/1.84 | 1.00/1.00 | 32577/32202 |
| 8 | 7.16/5.99 | 375.02/378.25 | 2.00/1.84 | 1.00/1.00 | 32577/32202 |
| 9 | 7.20/5.95 | 384.66/378.41 | 2.00/1.84 | 1.00/1.00 | 32577/32202 |
| 10 | 7.18/6.03 | 378.68/381.88 | 2.00/1.84 | 1.00/1.00 | 32577/32202 |
| 11 | 7.25/6.08 | 380.76/383.83 | 2.00/1.84 | 1.00/1.00 | 32577/32202 |
| 12 | 7.25/6.08 | 380.79/383.85 | 2.00/1.84 | 1.00/1.00 | 32577/32202 |
| 13 | 7.24/6.10 | 386.06/385.90 | 2.00/1.84 | 1.00/1.00 | 32577/32171 |
| 14 | 7.24/6.13 | 388.09/388.11 | 2.00/1.84 | 1.00/1.00 | 32577/32171 |
| 15 | 7.24/6.16 | 388.96/388.95 | 2.00/1.84 | 1.00/1.00 | 32577/32171 |
| 16 | 7.30/7.10 | 408.54/406.09 | 2.00/2.00 | 1.00/1.00 | 32577/32202 |
| 17 | 7.48/7.49 | 408.84/410.11 | 2.00/2.00 | 1.00/1.00 | 32577/32202 |
| 18 | 7.42/7.42 | 413.37/412.91 | 2.00/2.00 | 1.00/1.00 | 32577/32202 |
| 19 | 7.42/7.42 | 414.12/413.98 | 2.00/2.00 | 1.00/1.00 | 32577/32202 |
| 20 | 7.42/7.41 | 414.12/413.98 | 2.00/2.00 | 1.00/1.00 | 32577/32233 |
| 21 | 7.41/7.41 | 414.20/414.09 | 2.00/2.00 | 1.00/1.00 | 32577/32233 |
| 22 | 7.41/7.41 | 414.22/414.12 | 2.00/2.00 | 1.00/1.00 | 32577/32233 |

## Small-payload encode

Each cell is a per-call encode of the given size with checksums off, and x is our time divided by zstd's, so below 1 means we are faster. Sizes run 1 KiB, 4 KiB, 64 KiB and 1024 KiB for json and text at levels 1, 3 and 9.

| level | shape | 1K | 4K | 64K | 1024K |
|---|---|---:|---:|---:|---:|
| 1 | json | 1.22 | 1.31 | 1.35 | 1.22 |
| 1 | text | 1.60 | 1.45 | 1.62 | 1.41 |
| 3 | json | 1.31 | 1.13 | 1.01 | 1.18 |
| 3 | text | 1.38 | 1.13 | 1.09 | 1.05 |
| 9 | json | 1.10 | 0.94 | 0.67 | 1.02 |
| 9 | text | 1.80 | 1.53 | 2.86 | 1.01 |

The cells sit under the dump gates at deterministic sizes. Level 1 reads 1.22 to 1.35 on json and 1.41 to 1.62 on text, against R130's 1.31 to 1.60 and 1.53 to 1.85, and level 3 reads 1.01 to 1.38. Text level 9 keeps the swap's bytes at x1.80, 1.53, 2.86 and 1.01, and its 64K cell reads 2.86 at the top of the 2.76 to 2.86 spread.
