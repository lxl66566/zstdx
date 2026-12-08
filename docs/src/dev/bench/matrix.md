# Bench Matrix (2026-12-07)

This page holds the raw measurement tables for the 2026-12-07 R132 measurement pass. Each section states what the table measures and how to read its columns. Throughout the page `x = ours_time / zstd_time`, so values below 1 mean we are faster, throughput is MiB/s of raw input, and ratio is input bytes divided by output bytes. The comparison target is libzstd 1.6.0 with `zstdmt` enabled, reached through the zstd crate's zstd-sys 2.2.0 binding. Conclusions are in [snapshot.md](snapshot.md), and earlier archives from the 2026-11-30, 2026-11-25 R130, 2026-11-23 R111, 2026-11-21 R110, 2026-11-16 R109, 2026-11-07 R104, 2026-11-03 R94, 2026-11-02 R89, 2026-11-01 R86 and the 2026-10-31, 10-30, 10-25, 10-18, 10-01, 09-28, 09-27 and 09-19 passes live in this file's git history.

## Run provenance

The pass ran on the tree at f81b654d, two rounds of landings after the 2026-11-30 release pass, as individual sections under the shared machine lock rather than one `bash bench/pass.sh all` invocation, with no other bench session inside a section. The machine is an AMD Eng Sample 100-000000870-32_Y, a Zen4-class part with 32 visible cores, AVX-512 and BMI2, a maximum clock of 5386 MHz, and the same machine as every pass since 09-12. The toolchain moved inside the 1.102.0 nightly line, from rustc 1.102.0-nightly (5f4effd57 2026-11-13) to rustc 1.102.0-nightly (852931e6d 2026-12-01), in the release profile with codegen-units set to 1, which is the one provenance change besides the engine. The reference side is unchanged with the harness header reading `libzstd 1.6.0, binding 10600`. The corpus is unchanged, with json.raw from 2026-09-15 and the other four shapes from 2026-09-07, `bench/big/dll100.*` the same 2026-09-19 set with dll100.raw at 104857600 bytes, the multi-frame payloads unchanged, and the real payloads built by `bench/gen_real.sh` from the same pinned downloads as the 2026-11-24 calibration.

The round's other lanes compiled and tested in their own worktrees throughout the session, so the host was not quiet: the load average read 1.6 at the pass start, 2.4 to 9.8 across the first encode sections and 1.0 during the stream ladder, inside 32 cores and with no other bench session holding the lock. The encode single-thread cells are the class pairing and co-tenant load has moved before, so this pass ran `enc-st` and `enc-st-real` at `--parallel 1` instead of the 2026-11-30 pass's width 2: their absolutes are serial and read above that pass's, the `x` column is the comparable one, and both sections ran twice to give the spread those cells carry. Every other section passes the 2026-11-30 flags, and every timing section ran serial. The `enc-stream` corpus section, `enc-feed`, `parity`, `mtcheck`, `tierdiff` and the tourbillon suite were not re-run: the round's landings are encode-side and the corpus streaming cells the `enc-stream` section would add sit behind the `enc-stream-mt8-real` run, which carries the two synthetic pair payloads, both real shapes and dll100 in one section. The correctness suites are the R131 gate's at 63f7bf34: 599 debug, 594 release, 325 no-default-features and 599 paranoid tests, `parity --cases 4000` reading PARITY OK with 0 hard divergences, `mtcheck` 24/24 and `tierdiff` 96 cells.

Wall times, one lock hold per row: enc-st 361 s and 307 s on the second run, enc-st-real 240 s and 204 s, dec-st 43 s, dec-st-real 73 s, dec-mt 13 s, dec-mt-real 7 s, files-dll 3 s, files-multi 10 s, enc-mt8 13 s, enc-mt16 12 s, enc-stream-mt8-real 485 s, stream-ladder 1251 s, ratio 88 s, ratio-real 45 s, small 23 s, and the per-shape ladders 233 s (json), 13 s (text), 322 s (skewed), 58 s (random) and 19 s (zeros), 3395 s of timing in total.

Determinism pins the engine changes. Against the 2026-11-30 tree the pass moves 3 of the 120 ratio cells, 6 of the 48 real-axis ratio cells, 1 of the 36 corpus bulk encode cells, 2 of the 12 real bulk encode cells, 3 of the 30 streaming cells, 3 of the 110 stream-ladder frames and text's level 9 row alone in the per-shape ladders, and every moved cell is a level-9 balanced-row frame moving by the head cut's own priced amount. Every other size reproduces the 2026-11-30 bytes on both sides, so the compare prime, both descent resolves, the candidate buffer's uninitialized start, the publisher's single-scan segment, the retired generation's page release and the DUBT null-link reject are byte-identical across the whole recorded grid.

The README figures read this pass's logs through `bench/plot_readme.py`: the decode figure from `pass-082/dec-st-real.log`, `pass-082/dec-mt-real.log` and `pass-082/files-dll.log`, the encode pareto from the stream ladder under `bench/data/stream-ladder-20261207/`, and the stream-mt8 figure from `pass-082/enc-stream-mt8-real.log`.

## Deltas against the 2026-11-30 pass

Between the two trees sit the compare run's first-word prime (2632fe00), the fastest scan's entry-domain candidate resolve (645d51ae), the tree descent's distance-domain resolve (861bd08e) and its entry-domain bound checks (ffcf583a), the balanced row's candidate buffer starting uninitialized (2c2a458c), the pledged publisher's single-scan segment (cf75eefb), the retired generation's uncovered-page release (f706beb5), the balanced row's cold-start head cut (fdfa959d), the shared row strip's pre-build phases (2a824c43), the DUBT null-link reject (5add13e9) and the dictionary-frame checksum fix (23e7a589).

Every size that moved belongs to the head cut (fdfa959d), which resolves `BALANCED_ROW_HEAD_COLD_START = false` and parses the balanced row's 1.125 MiB head span with the row twin. Its per-cell price was +2.53 percent on the generated `text` shape and +0.058 / +0.080 percent on jsonreal and textreal, and the pass reproduces those three figures to the byte. The stream-MT cells keep their bytes, because that entry arms no head:

| cell | 2026-11-30 | 2026-12-07 | delta | landing |
|---|---:|---:|---:|---|
| text.balanced bulk-st | 87,231 B | 89,436 B | +2.528% | head cut (fdfa959d) |
| text.balanced bulk-mt | 87,247 B | 89,452 B | +2.528% | head cut (fdfa959d) |
| text.balanced stream-st | 87,234 B | 89,439 B | +2.528% | head cut (fdfa959d) |
| jsonreal.balanced bulk-st | 2,828,334 B | 2,829,985 B | +0.058% | head cut (fdfa959d) |
| jsonreal.balanced bulk-mt | 2,852,298 B | 2,853,955 B | +0.058% | head cut (fdfa959d) |
| jsonreal.balanced stream-st | 2,828,337 B | 2,829,988 B | +0.058% | head cut (fdfa959d) |
| textreal.balanced bulk-st | 10,379,907 B | 10,388,175 B | +0.080% | head cut (fdfa959d) |
| textreal.balanced bulk-mt | 10,434,286 B | 10,442,320 B | +0.077% | head cut (fdfa959d) |
| textreal.balanced stream-st | 10,379,910 B | 10,388,178 B | +0.080% | head cut (fdfa959d) |

The head cut also carries the pass's largest speed move, because the head is a third of the balanced encode: text.balanced reads x0.44 bulk single-threaded against 0.90, x0.52 streaming against 1.06, x0.37 on the full ladder at level 9 against 0.89 and x0.50 on the stream ladder against 1.03, and the real cells move with it at the magnitudes their own lane A/Bs recorded (jsonreal.balanced x1.103 and textreal.balanced x1.069). The shared strip pre-build (2a824c43) is the MT recovery: text.balanced.mt8 reads 1078 MiB/s at x1.09 against 980 at 1.23, and mt16 1055 at 1.12 against 992 at 1.24, over a frame that the head cut made 2.53 percent larger.

| cell | 2026-11-30 | 2026-12-07 | landing |
|---|---:|---:|---|
| text.balanced bulk-st x | 0.898 | 0.439 / 0.364 | head cut (fdfa959d) |
| text.balanced stream-st x | 1.058 | 0.515 | head cut (fdfa959d) |
| text.balanced stream ladder l9 x | 1.034 | 0.503 | head cut (fdfa959d) |
| text.balanced per-shape ladder l9 x | 0.890 | 0.374 | head cut (fdfa959d) |
| text.balanced.mt8 x | 1.23 | 1.09 | head cut plus the strip pre-build (2a824c43) |
| text.balanced.mt16 x | 1.24 | 1.12 | head cut plus the strip pre-build (2a824c43) |
| text.balanced.stream-mt8 x | 0.785 | 0.759 | inside the cell's spread |
| jsonreal.balanced bulk-st x | 1.112 | 1.038 / 1.015 | head cut (fdfa959d) |
| textreal.balanced bulk-st x | 1.403 | 1.239 / 1.230 | head cut (fdfa959d) |
| jsonreal.balanced stream-st x | 1.021 | 0.951 | head cut (fdfa959d) |
| textreal.balanced stream-st x | 1.245 | 1.139 | head cut (fdfa959d) |
| jsonreal.l9 stream ladder x | 1.036 | 0.909 | head cut (fdfa959d) |
| textreal.l9 stream ladder x | 1.141 | 1.061 | head cut (fdfa959d) |
| ratio geo-mean (stale corpus) | +9.51% | +9.45% | head cut (fdfa959d) |
| ratio-real geo-mean | +1.91% | +1.90% | head cut (fdfa959d) |
| jsonreal.fastest x | 1.325 | 1.304 / 1.295 | entry-domain scan resolve (645d51ae), +1.1% on the lane's A/B |
| textreal.fastest x | 1.856 | 1.816 / 1.818 | entry-domain scan resolve (645d51ae), +0.8% on the lane's A/B |
| json.best x | 0.412 | 0.374 / 0.436 | compare prime and both descent resolves; the run spread spans the old reading |
| jsonreal.best x | 1.218 | 1.154 / 1.192 | compare prime and both descent resolves, -5.17, -3.32 and -0.8 percent on the lanes' A/Bs |
| textreal.best x | 1.813 | 2.041 / 2.061 | reference-side drift, see below |
| dll100.fastest x | 1.024 | 0.947 / 0.975 | none, see below |
| dll100.best x | 1.172 | 1.081 / 1.097 | compare prime and both descent resolves |
| dll100.opt x | 0.865 | 0.801 / 0.867 | inside the cell's n=2 spread |
| skewed.best x | 0.021 | 0.015 / 0.025 | inside the 1 ms cell's spread |

Two cells carry no landing and are recorded as readings that do not reproduce. textreal.best's x move is the reference side: this section's own reference reads 14 MiB/s at level 13 against the 2026-11-30 pass's 10, the R131 round-opening matrix read 7 against 15, and a same-session position-rotating A/B of this tree against the 2026-11-30 tree reads textreal l13 4.3045 s against 4.4805 s, so our side is 3.9 percent ahead of the release tree while x reads 12 percent behind it. dll100.fastest's x move is not a regression either: the same A/B reads dll100 l1 0.3765 s against 0.3885 s (ours 3.1 percent faster), l13 2.9120 against 3.0115 (3.3 percent faster) and l17 6.3275 against 6.2590 (1.1 percent slower), and jsonreal l13 0.8660 against 0.8865 (2.3 percent faster), so the twenty landings do not cost the dll100 rows and the x movement sits in the reference-side and absolute readings between sessions. The A/B ran four rounds a side under the lock, alternating order round by round, on the two release binaries with the corpus and payloads this page uses.

## Decode single-thread

Throughput is MiB/s of raw data for bulk and streaming decode with 64 KiB pulls. x is our time divided by zstd's time, so below 1 means we are faster, and the harness spread is at most ±0.01 on every cell.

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

Every cell sits within 0.05 of its 2026-11-30 x, and the widest is skewed.zst1.stream at 0.93 to 0.88, so the two rounds' landings are single-thread encode only. Skewed.zst9 stays the widest win at 0.83 bulk and 0.88 stream, random.zst3.stream the widest stream win at 0.81, and skewed.zst19 the one cell at or above parity at 1.02 bulk. The dll100 bulk band reads 0.95 to 1.01 and the stream band 0.96 to 1.01, and the multi payload reads x0.94 bulk and 0.94 stream.

## Decode single-thread, real corpus

The real payloads run the same interleaved bulk and streaming cells, with the streaming rows at five pull sizes. The table carries the 64 KiB pull. Jsonreal's stream band reads 0.99 to 1.02 across every pull, textreal 0.89 to 0.96, the dll100 rows 0.96 to 1.02 and the multi payload 0.94 to 0.95. This section is the README decode figure's data source.

| file | bulk ours | bulk zstd | bulk x | stream ours | stream zstd | stream x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 2902 | 2962 | 1.02 | 2834 | 2905 | 1.02 |
| jsonreal.zst3 | 2920 | 2907 | 1.00 | 2856 | 2826 | 0.99 |
| jsonreal.zst9 | 2918 | 2843 | 0.98 | 3099 | 3152 | 1.02 |
| textreal.zst1 | 1801 | 1716 | 0.95 | 1692 | 1629 | 0.96 |
| textreal.zst3 | 1537 | 1366 | 0.89 | 1469 | 1310 | 0.89 |
| textreal.zst9 | 1653 | 1455 | 0.88 | 1467 | 1321 | 0.90 |
| dll100.zst1 | 1511 | 1524 | 1.01 | 1445 | 1469 | 1.02 |
| dll100.zst3 | 1746 | 1672 | 0.96 | 1647 | 1627 | 0.99 |
| dll100.zst9 | 2138 | 2041 | 0.95 | 2038 | 1979 | 0.97 |
| dll100.zst19 | 1851 | 1749 | 0.94 | 1782 | 1723 | 0.97 |
| multi.zst3 | 3253 | 3048 | 0.94 | 3269 | 3096 | 0.95 |

## Decode multi-thread scaling

Throughput is MiB/s at 1, 2, 4, 8 and 16 workers, and libzstd has no MT decode, so the reference is its single-thread streaming cell. The dll row comes from `files --threads` at the same budget, with its reference taken from this pass's `dll100.zst3` streaming cell.

| file | mode | MiB/s |
|---|---|---:|
| json.zst3 | st1 | 2038 |
| json.zst3 | zstdref | 1739 |
| json.zst3 | mt2 | 2645 |
| json.zst3 | mt4 | 2979 |
| json.zst3 | mt8 | 3176 |
| json.zst3 | mt16 | 3182 |
| text.zst3 | st1 | 11871 |
| text.zst3 | zstdref | 11054 |
| text.zst3 | mt2 | 11739 |
| text.zst3 | mt4 | 11689 |
| text.zst3 | mt8 | 11709 |
| text.zst3 | mt16 | 11671 |
| skewed.zst9 | st1 | 887 |
| skewed.zst9 | zstdref | 711 |
| skewed.zst9 | mt2 | 1097 |
| skewed.zst9 | mt4 | 1632 |
| skewed.zst9 | mt8 | 1737 |
| skewed.zst9 | mt16 | 1696 |
| random.zst3 | st1 | 9719 |
| random.zst3 | zstdref | 8942 |
| random.zst3 | mt2 | 9636 |
| random.zst3 | mt4 | 9692 |
| random.zst3 | mt8 | 9707 |
| random.zst3 | mt16 | 9156 |

| file | mode | MiB/s |
|---|---|---:|
| jsonreal.zst3 | st1 | 3041 |
| jsonreal.zst3 | zstdref | 2869 |
| jsonreal.zst3 | mt2 | 3829 |
| jsonreal.zst3 | mt4 | 4216 |
| jsonreal.zst3 | mt8 | 4320 |
| jsonreal.zst3 | mt16 | 4210 |
| textreal.zst3 | st1 | 1634 |
| textreal.zst3 | zstdref | 1305 |
| textreal.zst3 | mt2 | 1925 |
| textreal.zst3 | mt4 | 2237 |
| textreal.zst3 | mt8 | 2511 |
| textreal.zst3 | mt16 | 2567 |

Json mt16 runs at 1.83 times the reference and 1.56 times its own single-thread, dll100 mt16 at 1.89 and 1.77. Skewed reads 1.96 times single-thread and 2.44 times the reference at mt8, text stays flat at 0.98 and random at 0.94 to 1.00. The real payloads reach 1.47 times the reference on jsonreal and 1.97 on textreal at mt16. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 (`todograph show 1`).

bench/big/dll100.zst3: 100.00 MiB raw, 1732 MiB/s (med; min 1725)
  mt2: 2441 MiB/s (med; min 2267)
  mt4: 2863 MiB/s (med; min 2819)
  mt8: 3077 MiB/s (med; min 2955)
  mt16: 3074 MiB/s (med; min 2964)

bench/big/multi.zst3: 32.00 MiB raw, 3412 MiB/s (med; min 3267)
  mt2: 4491 MiB/s (med; min 3264)
  mt4: 6256 MiB/s (med; min 4084)
  mt8: 9347 MiB/s (med; min 6263)
  mt16: 9964 MiB/s (med; min 7275)
bench/big/multi_small.zst3: 6.23 MiB raw, 2504 MiB/s (med; min 2453)
  mt2: 2906 MiB/s (med; min 2378)
  mt4: 4569 MiB/s (med; min 2339)
  mt8: 5853 MiB/s (med; min 4158)
  mt16: 7257 MiB/s (med; min 3828)
bench/big/multi_balanced.zst3: 33.00 MiB raw, 2498 MiB/s (med; min 2370)
  mt2: 3139 MiB/s (med; min 2516)
  mt4: 4087 MiB/s (med; min 2946)
  mt8: 5968 MiB/s (med; min 4634)
  mt16: 8005 MiB/s (med; min 6133)
bench/big/multi_twodom.zst3: 25.41 MiB raw, 3407 MiB/s (med; min 3256)
  mt2: 4470 MiB/s (med; min 2732)
  mt4: 4892 MiB/s (med; min 2993)
  mt8: 4719 MiB/s (med; min 2633)
  mt16: 5517 MiB/s (med; min 3593)

The multi-frame payloads scale at 2.90 to 3.20 times single-thread at mt16, multi_balanced 3.20, multi 2.92 and multi_small 2.90, against the single-frame corpus cells' 0.98 to 1.83 band, and the two-domain payload reads 1.62, its second frame's restart-poor half setting the pace.

## Encode single-thread bulk

Throughput and ratio are per shape with checksums off on both sides, and the tier column names the ladder tier. The pairing is libzstd levels 1, 3, 9, 13, 17 and 19, and x is our time divided by zstd's, so below 1 means we are faster. These cells ran at `--parallel 1`, so their absolutes are serial readings.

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

The reference's own reading of the same cells moved inside their spreads between the two runs. Text.balanced is the pass's moved cell at x0.44 against 0.90 and 3377 against 1807 MiB/s, on the 2.53 percent larger frame the head cut prices. Json.balanced holds at 0.77 against 0.75, because json's 39-symbol head keeps the stock chain row, whose row-9 head gate is inert behind the same 48-symbol bar. The best row reads json 0.37 against 0.41 and 55 against 73 MiB/s, and the dll rows read fastest 0.95, fast 0.98, balanced 0.97, best 1.08, opt 0.80 and ultra 0.90 at unchanged bytes. Text.fastest and text.fast read 0.71 and 0.67 against 0.67 and 0.58 over a spread of 0.61 to 0.95 and 0.46 to 0.98, the 10 GB/s class's own wander, and the second run reads 0.62 and 0.56, so neither cell carries a verdict this pass.

Sizes are byte-identical to the 2026-11-30 pass except text.balanced: dll100 stays at 19,570,844 B balanced and 19,565,854 B best against libzstd's 22,701,602 and 22,456,971, 13.8 and 12.9 percent smaller, opt 16.1 and ultra 16.6.

## Encode single-thread bulk, real corpus

The real payloads run the same six-tier cells at `--parallel 1`. Dll100's rows sit in the table above, measured in the same section.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | jsonreal | 856 | 7.94 | 1115 | 7.89 | 1.30 |
| fastest | textreal | 248 | 2.47 | 451 | 2.45 | 1.82 |
| fast | jsonreal | 740 | 9.11 | 844 | 9.09 | 1.14 |
| fast | textreal | 243 | 2.82 | 262 | 2.82 | 1.08 |
| balanced | jsonreal | 211 | 11.86 | 218 | 10.69 | 1.04 |
| balanced | textreal | 60 | 3.23 | 74 | 3.21 | 1.24 |
| best | jsonreal | 37 | 12.20 | 44 | 10.81 | 1.15 |
| best | textreal | 7 | 3.44 | 14 | 3.33 | 2.04 |
| opt | jsonreal | 16 | 12.16 | 13 | 12.19 | 0.82 |
| opt | textreal | 6 | 3.57 | 5 | 3.59 | 0.80 |
| ultra | jsonreal | 8 | 12.75 | 6 | 12.76 | 0.81 |
| ultra | textreal | 3 | 3.68 | 3 | 3.68 | 0.90 |

The head cut is the only size move: jsonreal.balanced 2,829,985 B against 2,828,334 and textreal.balanced 10,388,175 against 10,379,907, at +0.058 and +0.080 percent. Jsonreal.balanced reads x1.038 and x1.015 across the two runs against 1.112, textreal.balanced 1.239 and 1.230 against 1.403. Jsonreal.best reads 1.154 and 1.192 against 1.218, textreal.best 2.041 and 2.061 against 1.813 with the reference-side drift recorded above, and jsonreal.ultra 0.805 against 0.802. The fastest tiers read 1.295 to 1.304 on jsonreal against 1.325 and 1.816 to 1.818 on textreal against 1.856.

## Encode multi-thread bulk

Throughput is MiB/s with a cold pool per call on both sides, at 8 workers in the first table and 16 in the second, and the ratio columns sit at the table's worker count. x is our time divided by zstd's at the same worker count, so below 1 means we are faster.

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

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 5529 | 6.35 | 1662 | 6.11 | 0.30 |
| fastest | text | 17234 | 309.08 | 2089 | 39.78 | 0.12 |
| fastest | skewed | 3471 | 2.00 | 1446 | 2.00 | 0.41 |
| fast | json | 3042 | 5.30 | 995 | 5.31 | 0.32 |
| fast | text | 10950 | 332.94 | 1951 | 189.16 | 0.18 |
| fast | skewed | 1469 | 1.92 | 609 | 1.92 | 0.41 |
| balanced | json | 528 | 7.19 | 193 | 5.95 | 0.37 |
| balanced | text | 1055 | 375.11 | 1188 | 378.30 | 1.12 |
| balanced | skewed | 623 | 2.00 | 119 | 1.84 | 0.19 |

Text.balanced reads 1078 MiB/s at x1.09 against the 2026-11-30 pass's 980 at 1.23 and mt16 1055 at 1.12 against 992 at 1.24, over the cut's 2.53 percent larger frame: the shared row strip's pre-build phases (2a824c43) moved the adopters' table-independent half ahead of the build wait for +5.0 percent on the lane's locked A/B, and the cell reads +10 percent pass to pass. Json.fastest.mt8 reads x1.10 against 1.06, inside the cell's recorded 0.95 to 1.65 band across passes. Text.fastest.mt8 reads 20235 MiB/s at 0.54 and text.fast 0.17, skewed.balanced 0.17. The warm-pool reference reads zstd json.fast mt16 at 1556 MiB/s at the 16-worker shape and 1577 at the 8-worker shape, against the 2026-11-30 pass's 1539.

## Encode streaming

Throughput uses 64 KiB pulls and interleaved medians, with single-thread and MT8 columns from one `--shape json,text,jsonreal,textreal --file bench/big/dll100.raw` run. x is our time divided by zstd's at the same mode, so below 1 means we are faster. This run is the README stream-mt8 figure's data source.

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

The head cut owns the corpus streaming move: text.balanced reads 3093 MiB/s at x0.52 single-threaded against 1501 at 1.06, on the 2.53 percent larger frame, and json.balanced holds at 0.65 against 0.64. The best rows hold their near verdict, json.best at 0.39 single-threaded and 0.14 at mt8. Text.best.stream-mt8 reads 1.24 on an n=4 draw whose range runs 0.861 to 1.944 against the 2026-11-30 pass's 1.51 on a 0.75 to 1.73 draw, and text.ultra.stream-mt8 0.65 on a 0.53 to 0.91 draw, so both cells stay bimodal and neither carries a verdict. On the real payloads the fast tiers read at parity single-threaded, jsonreal.fast 0.98 and textreal.fast 0.98, the deep tiers ahead on jsonreal opt and ultra at 0.81 and the balanced row at 0.95 jsonreal against 1.02 and 1.14 textreal against 1.25. Stream-mt8 wins the jsonreal balanced and deep rows at 0.44, 0.24 and 0.27, and textreal's fastest and balanced trail at 2.25 and 1.20. Dll100's stream cells read fastest 0.98, fast 0.91, balanced 0.89, best 1.05, opt 0.78 and ultra 0.95, and its stream-mt8 cells leading at fast 0.49, opt 0.47 and ultra 0.63 and trailing at fastest 1.88, balanced 1.25 and best 1.66.

The bulk-MT ceilings the same run prints, MiB/s at 8 workers: json fastest 3886, fast 2385, balanced 437, best 77, opt 20 and ultra 8; text 20405, 13729, 758, 884, 662 and 395; jsonreal 1261, 1158, 414, 35, 42 and 19; textreal 806, 780, 186, 7, 13 and 8; dll100 1008, 889, 198, 52, 56 and 30.

## Stream ladder

The stream-ladder section runs `matrix --mode enc-stream --full-ladder --no-mt --parallel 1` over json, text, jsonreal, textreal and dll100, levels 1-22 on both sides at 64 KiB pulls, and feeds the README encode figure cell by cell. 107 of the 110 frames reproduce the 2026-11-30 ladder byte for byte on both sides: text.l9 moves 87,234 to 89,439 B, jsonreal.l9 2,828,337 to 2,829,988 and textreal.l9 10,379,910 to 10,388,178, the head cut's three cells. No x moved by 15 percent or more outside those three, which read text.l9 1.034 to 0.503, jsonreal.l9 1.036 to 0.909 and textreal.l9 1.141 to 1.061. The rest of the ladder holds inside the wander its n=2 and n=3 class carries: outside level 9 json's widest residual is level 21's 0.767 to 0.828 and text's 0.508 to 0.535 at level 15, jsonreal's 1.270 to 1.211 at level 14, dll100's 1.093 to 1.021 at level 5, and textreal's 2.019 to 1.888 at level 13 at unchanged frame sizes.

## Compression-ratio sweep

The sweep runs `zstdx-bench ratio` on the 5 synthetic shapes, 6 tiers, bulk and stream modes and single-thread and 4-worker MT, one deterministic pass per cell with checksums off. The delta is ours over zstd's ratio minus 1, aggregated as a geo-mean, and every cell is roundtrip-gated. The wall time is 87.3 s at the stock parallel 16.

The geo-mean over 120 cells is **+9.45%**, down from the 2026-11-30 pass's +9.51% by the head cut's priced 2.53 percent on `text`. By mode it reads bulk single-thread **+2.15%**, bulk MT **+11.82%**, stream single-thread **+12.20%** and stream MT **+11.95%**. By shape it reads json +7.05%, text +39.84%, skewed +2.78%, random plus or minus zero and zeros +2.06%.

Three cells moved and all 120 roundtrip-gate: text.balanced.bulk-st 87,231 to 89,436 B at +1.65 to -0.85 percent against libzstd, text.balanced.bulk-mt 87,247 to 89,452 and text.balanced.stream-st 87,234 to 89,439, the head cut's cells. The losing set otherwise carries the 2026-11-30 residues at identical bytes, and text.balanced.bulk-st is now the worst cell of the sweep. Text's geo-mean falls from +40.27 to +39.84 and the three moved modes lose 0.09 to 0.10 points, all of it the same three cells; stream-MT holds at +11.95 because the substitution never arms on that entry.

A corpus regenerated at this tree does not reproduce that summary, so the two figures above are stale-corpus readings. `bench/gen_corpus.sh` writes `text.raw` only when it is absent, and the recorded passes measured a persistent copy whose repeat period sits under libzstd's fast-tier window: text.fastest.bulk-st reads 108,509 B for us and 108,613 B for libzstd there, against 9,331,386 and 9,550,721 B at a corpus generated from this tree. The shape's geo-mean therefore reads +39.84 percent there against +8.42 percent here, which carries the sweep from +9.45 to +4.02. A corpus generated at f81b654d reads the same +8.41 for the shape, so no recorded tree reproduces the +9.45 sweep. The reconciled record quotes the reproducible **+4.02%** over the same 120 cells: by mode bulk-st **+2.23%**, bulk-mt **+5.84%**, stream-st **+2.20%** and stream-mt **+5.85%**, by shape json +7.05%, text +8.42%, skewed +2.78%, random zero and zeros +2.06%, worst cell text.opt.stream-mt at -0.67 percent and best text.balanced.bulk-mt at +59.91, stable across two runs in one session at byte-identical rows. A geo-mean across different corpora is a different statistic, so the sweep prints its corpus fingerprint in the header, a quote carries it, and a cross-round reading diffs the per-cell rows at one corpus. The `ratio` item in [methodology](methodology.md) states the rule.

## Real-corpus ratio sweep

The same sweep over the two real shapes runs 48 cells and took 44.5 s. The geo-mean is **+1.90%**, from the 2026-11-30 pass's +1.91%, reading jsonreal **+3.49%** and textreal **+0.35%**. By mode it reads bulk-st +2.29%, bulk-mt +2.04%, stream-st +2.37% and stream-mt +0.92%. The best row is the strongest tier at +8.06 to +8.51 percent by mode over the two shapes, +13.74 on jsonreal's bulk-mt cell, and jsonreal.best.stream-mt stays at 2,754,919 B.

Six cells moved, all of them the head cut's: jsonreal.balanced.bulk-st 2,828,334 to 2,829,985 B at +11.01 to +10.94 percent against libzstd, its bulk-mt 2,852,298 to 2,853,955 at +10.91 to +10.84 and its stream-st 2,828,337 to 2,829,988 at +11.08 to +11.01, then textreal.balanced.bulk-st 10,379,907 to 10,388,175 at +0.61 to +0.53, its bulk-mt 10,434,286 to 10,442,320 at +0.18 to +0.10 and its stream-st 10,379,910 to 10,388,178 at +0.63 to +0.55. The stream-MT cells hold their bytes, so textreal.balanced.stream-mt stays the worst cell of the sweep at -2.30 percent, tracked as todograph item 42, and jsonreal.balanced.stream-mt stays at +0.89 percent.

## Full numeric ladder

The cell text reads ours/zstd throughput followed by the x ratio. Cells whose three minimum rounds already cover the 500 ms budget stop at n=3, which affects json levels 6-22 and skewed 4-22, so those absolutes carry the widest drift band. The asymmetric-cell cap stops random levels 17-22 at n of 3 to 5. x is our time divided by zstd's, so below 1 means we are faster. Every ladder size reproduces the 2026-11-30 bytes except text level 9, which moves 87,234 to 89,439 B with the head cut.

### Ladder speed

| level | json | text | skewed | random | zeros |
|---|---|---|---|---|---|
| 1 | 661/814 x1.23 | 11954/8069 x0.68 | 2503/1191 x0.47 | 2003/1811 x0.90 | 44431/9969 x0.22 |
| 2 | 536/614 x1.15 | 11949/8014 x0.67 | 2438/763 x0.31 | 2006/1755 x0.88 | 44545/9907 x0.22 |
| 3 | 426/461 x1.08 | 11839/7059 x0.60 | 198/215 x1.08 | 2004/1802 x0.90 | 47825/8449 x0.18 |
| 4 | 407/425 x1.04 | 10145/6548 x0.65 | 147/161 x1.09 | 1977/1557 x0.79 | 47969/8424 x0.18 |
| 5 | 192/258 x1.34 | 6691/4508 x0.67 | 1953/124 x0.06 | 2192/1536 x0.70 | 45665/6318 x0.14 |
| 6 | 142/184 x1.30 | 5287/2534 x0.48 | 1847/104 x0.06 | 2188/1524 x0.69 | 44646/2764 x0.06 |
| 7 | 123/162 x1.32 | 4766/2414 x0.50 | 1870/99 x0.05 | 2189/1352 x0.62 | 45196/2746 x0.06 |
| 8 | 100/124 x1.24 | 4026/1617 x0.41 | 1705/80 x0.05 | 2194/1381 x0.62 | 41982/1766 x0.04 |
| 9 | 148/113 x0.77 | 4195/1565 x0.37 | 1699/71 x0.04 | 2160/1316 x0.61 | 30131/1737 x0.06 |
| 10 | 70/82 x1.16 | 3085/1442 x0.47 | 1577/54 x0.04 | 2164/1038 x0.48 | 40284/1683 x0.04 |
| 11 | 52/57 x1.09 | 2568/1349 x0.52 | 1703/32 x0.02 | 2164/942 x0.43 | 42977/1687 x0.04 |
| 12 | 46/49 x1.07 | 2504/788 x0.32 | 1409/21 x0.01 | 1847/527 x0.26 | 42698/919 x0.02 |
| 13 | 78/31 x0.41 | 1009/584 x0.58 | 444/8 x0.02 | 1897/179 x0.10 | 31979/630 x0.02 |
| 14 | 68/22 x0.32 | 892/493 x0.55 | 163/8 x0.05 | 1809/77 x0.04 | 31882/545 x0.02 |
| 15 | 64/12 x0.20 | 853/383 x0.45 | 174/6 x0.04 | 1836/79 x0.04 | 33005/483 x0.01 |
| 16 | 8/8 x1.04 | 931/471 x0.51 | 3/5 x1.54 | 2023/12 x0.01 | 43611/965 x0.02 |
| 17 | 7/5 x0.79 | 946/427 x0.45 | 2/2 x0.74 | 2144/9 x0.00 | 35095/800 x0.02 |
| 18 | 3/4 x1.06 | 532/357 x0.67 | 2/2 x1.24 | 3303/8 x0.00 | 35000/787 x0.02 |
| 19 | 3/3 x0.91 | 490/248 x0.51 | 2/1 x0.82 | 3398/6 x0.00 | 36908/591 x0.02 |
| 20 | 3/2 x0.73 | 312/191 x0.62 | 2/1 x0.72 | 2112/6 x0.00 | 33102/345 x0.01 |
| 21 | 2/2 x0.82 | 304/134 x0.43 | 1/1 x0.81 | 2101/7 x0.00 | 41238/195 x0.01 |
| 22 | 2/1 x0.51 | 319/118 x0.37 | 2/1 x0.89 | 2164/9 x0.00 | 42649/174 x0.00 |

Json 13-15 read x0.20 to 0.41 at the store gate's bytes and skewed 13-15 x0.01 to 0.05 against zstd's 6 to 8 MiB/s. Text's level 9 row moves to 0.37 against 0.89, and its chain rows 12-22 hold at 0.32 to 0.67. Skewed reads behind at levels 3 and 4, 1.08 and 1.09, and at level 16, 1.54. Random levels 17-19 read 2144 to 3398 MiB/s at byte-exact ratio 1.00, and zeros 26272 to 47622 MiB/s at x0.00 to 0.22, the free noise-calibration cell whose own rounds read 0.005 to 0.148 on level 21. Cross-pass absolute moves on the n=2 and n=3 class stay inside the wander the methodology records.

### Ladder ratio

The ratio table reads ours over zstd at the same numeric level, where a higher number means we are denser. Text level 9 reads 375.18/378.41 against the 2026-11-30 pass's 384.66/378.41, and every other row reproduces the 2026-11-30 bytes.

| level | json | text | skewed | random | zeros |
|---|---:|---:|---:|---:|---:|
| 1 | 6.41/6.11 | 309.23/308.94 | 2.00/2.00 | 1.00/1.00 | 32577.12/32171.08 |
| 2 | 6.39/5.73 | 312.55/315.95 | 2.00/2.00 | 1.00/1.00 | 32577.12/32171.08 |
| 3 | 5.30/5.29 | 333.03/332.90 | 1.92/1.92 | 1.00/1.00 | 32577.12/32171.08 |
| 4 | 5.29/5.28 | 333.26/333.23 | 1.81/1.81 | 1.00/1.00 | 32577.12/32171.08 |
| 5 | 5.86/5.57 | 356.06/358.32 | 2.00/1.86 | 1.00/1.00 | 32577.12/32171.08 |
| 6 | 6.63/5.76 | 367.53/370.17 | 2.00/1.86 | 1.00/1.00 | 32577.12/32201.95 |
| 7 | 6.75/5.84 | 372.60/374.93 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 8 | 7.16/5.99 | 375.02/378.25 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 9 | 7.20/5.95 | 375.18/378.41 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 10 | 7.18/6.03 | 378.68/381.88 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 11 | 7.25/6.08 | 380.76/383.83 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 12 | 7.25/6.08 | 380.79/383.85 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 13 | 7.24/6.10 | 386.06/385.90 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 14 | 7.24/6.13 | 388.09/388.11 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 15 | 7.24/6.16 | 388.96/388.95 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 16 | 7.30/7.10 | 408.54/406.09 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 17 | 7.48/7.49 | 408.84/410.11 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 18 | 7.42/7.42 | 413.37/412.91 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 19 | 7.42/7.42 | 414.12/413.98 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 20 | 7.42/7.41 | 414.12/413.98 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |
| 21 | 7.41/7.41 | 414.20/414.09 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |
| 22 | 7.41/7.41 | 414.22/414.12 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |

## Small-payload encode

Each cell is a per-call encode of the given size with checksums off, and x is our time divided by zstd's, so below 1 means we are faster. Sizes run 1 KiB, 4 KiB, 64 KiB and 1024 KiB for json and text at levels 1, 3 and 9, and the round's landings cannot reach this row: the balanced-row head needs a declared length of at least 4 MiB, so these 1 KiB to 1 MiB frames never armed it. Three cells are named here rather than left to the log: text-64K at level 9 reads x2.726 on a 2.723 to 2.731 range, text-1K at level 9 x1.715 on 1.712 to 1.716 and json-64K at level 9 x0.670 on 0.667 to 0.678. All three match the floor record in todograph item 4, whose level-9 band is closed as a deliberate per-class trade: the 2026-11-30 pass records text at 1.80, 1.53, 2.86 and 1.01 and json at 1.10, 0.94, 0.67 and 1.02 over the four sizes, so the text 64K cell sits at the bottom of its recorded 2.76 to 2.86 spread, the text 1K cell reads 0.09 faster than its recorded 1.80, and the json cells match to 0.01. No cell contradicts the record, and the round's landings do not reach this band.

| cell | x | ±MAD | range | n |
|---|---:|---:|---|---:|
| json-1K | 1.221 | 0.001 | 1.174..1.226 | 35 |
| json-4K | 1.306 | 0.001 | 1.302..1.380 | 63 |
| json-64K | 1.353 | 0.025 | 1.244..1.449 | 94 |
| json-1024K | 1.217 | 0.001 | 1.206..1.233 | 86 |
| text-1K | 1.609 | 0.002 | 1.606..1.613 | 23 |
| text-4K | 1.443 | 0.001 | 1.437..1.448 | 42 |
| text-64K | 1.639 | 0.027 | 1.543..1.725 | 63 |
| text-1024K | 1.393 | 0.002 | 1.379..1.404 | 113 |
| json-1K | 1.343 | 0.001 | 1.340..1.345 | 29 |
| json-4K | 1.109 | 0.001 | 1.090..1.112 | 64 |
| json-64K | 1.038 | 0.009 | 1.000..1.092 | 97 |
| json-1024K | 1.168 | 0.001 | 1.162..1.179 | 61 |
| text-1K | 1.366 | 0.001 | 1.362..1.369 | 23 |
| text-4K | 1.125 | 0.001 | 1.113..1.129 | 48 |
| text-64K | 1.083 | 0.011 | 1.053..1.119 | 73 |
| text-1024K | 1.046 | 0.002 | 1.026..1.055 | 123 |
| json-1K | 1.097 | 0.001 | 1.094..1.099 | 17 |
| json-4K | 0.946 | 0.000 | 0.942..0.948 | 22 |
| json-64K | 0.670 | 0.001 | 0.667..0.678 | 14 |
| json-1024K | 1.012 | 0.002 | 1.006..1.046 | 17 |
| text-1K | 1.715 | 0.001 | 1.712..1.716 | 8 |
| text-4K | 1.462 | 0.015 | 1.445..1.507 | 9 |
| text-64K | 2.726 | 0.002 | 2.723..2.731 | 5 |
| text-1024K | 1.006 | 0.002 | 0.998..1.039 | 31 |
