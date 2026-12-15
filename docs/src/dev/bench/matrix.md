# Bench Matrix (2026-12-09)

This page holds the raw measurement tables for the 2026-12-09 v0.8.0 release pass. Each section states what the table measures and how to read its columns. Throughout the page `x = ours_time / zstd_time`, so values below 1 mean we are faster, throughput is MiB/s of raw input, and ratio is input bytes divided by output bytes. The comparison target is libzstd 1.6.0 with `zstdmt` enabled, reached through the zstd crate's zstd-sys 2.2.0 binding. Conclusions are in [snapshot.md](snapshot.md), and earlier archives from the 2026-12-07, 2026-11-30, 2026-11-25 R130, 2026-11-23 R111, 2026-11-21 R110, 2026-11-16 R109, 2026-11-07 R104, 2026-11-03 R94, 2026-11-02 R89, 2026-11-01 R86 and the 2026-10-31, 10-30, 10-25, 10-18, 10-01, 09-28, 09-27 and 09-19 passes live in this file's git history.

## Run provenance

The pass ran on the tree at ba02dfb9, the release-prep tree whose engine is b3a2bcb9's, as one `bash bench/pass.sh all` invocation under the shared machine lock with no other bench or compile session on the host, plus a `dec-mt --shape jsonreal,textreal` top-up the pass script does not carry and two `--parallel 1` runs of `enc-st` and `enc-st-real` each, because the record's methodology keeps every encode single-thread verdict serial. The machine is an AMD Eng Sample 100-000000870-32_Y, a Zen4-class part with 32 visible cores, AVX-512 and BMI2, a maximum clock of 5386 MHz, and the same machine as every pass since 09-12. The toolchain is the 1.102.0 nightly line at rustc 1.102.0-nightly (852931e6d 2026-12-01), unchanged from the 2026-12-07 pass, in the release profile with codegen-units set to 1. The reference side is unchanged with the harness header reading `libzstd 1.6.0, binding 10600`.

The corpus carries one change: `text.raw` was regenerated on 2026-12-09 at the R133 correction (c821e80f records the stale-copy history), so every `text` cell and every `text.zst*` decode fixture reads on the fresh corpus and carries the fingerprint `5707501d12bb9ec7` in the ratio sweep's header. The other four synthetic shapes, `bench/big/dll100.*`, the multi-frame payloads and the real payloads are unchanged. The correctness gates on the release tree are the workspace nextest suite at 850 passed, the no-default-features suite at 330, the paranoid zstdx and zstdx-cli suites at 607 plus 8, the ffi C harness against the pinned zstd ref, clippy clean on both feature sets and the fuzz-target check.

Wall times, one lock hold per row: enc-st 313 s and 313 s on the second run, enc-st-real 200 s and 200 s, dec-st 43 s, dec-st-real 73 s, dec-mt 13 s, dec-mt-real 7 s, files-dll 3 s, files-multi 10 s, enc-mt8 14 s, enc-mt16 13 s, enc-stream-mt8-real 473 s, stream-ladder 1254 s, ratio 92 s, ratio-real 40 s, small 23 s, and the per-shape ladders 236 s (json), 24 s (text), 320 s (skewed), 57 s (random) and 14 s (zeros), 3737 s of timing in total.

Determinism pins the engine changes. Against the 2026-12-07 tree the pass moves the four `textreal` level-13 cells of the real ratio sweep and the three level 13-15 frames of the stream ladder, all of them the tree rows' domain-class resolution (2cd98b21) at its own priced amounts, plus the whole `text` row through the corpus regeneration. Every other size reproduces the 2026-12-07 bytes on both sides, so the fastest row's word extension, the calling-thread build panic park, the decode copy census and the FFI shims are byte-identical across the whole recorded grid.

The README figures read this pass's logs through `bench/plot_readme.py`: the decode figure from `pass-083/dec-st-real.log`, `pass-083/dec-mt-real.log` and `pass-083/files-dll.log`, the encode pareto from the stream ladder under `bench/data/stream-ladder-20261209/`, and the stream-mt8 figure from `pass-083/enc-stream-mt8-real.log`.

## Deltas against the 2026-12-07 pass

Between the two trees sit the fastest row's backward extension from a word (d006cc01), the calling-thread build panic park (5c1920b6), the tree rows' domain-class resolution from the frame's head twins (2cd98b21), the decode executor's copy census (a4bea065, measurement only), the three deprecated FFI shims (05336b0d), the tourbillon pair-grid growth (74443edb), the ratio sweep's corpus fingerprint (c821e80f) and the release tree's import and clippy repairs (b3a2bcb9, ba02dfb9).

Every size that moved belongs to 2cd98b21, whose head-twin scan arms the `Dense` tree domain on the far-repeat class and rows 13-15 of textreal. The landing priced textreal.best at 10,031,681 B, and the pass reproduces that number exactly:

| cell | 2026-12-07 | 2026-12-09 | delta | landing |
|---|---:|---:|---:|---|
| textreal.best bulk-st | 9,746,812 B | 10,031,681 B | +2.93% | domain class (2cd98b21) |
| textreal.best bulk-mt | 9,746,816 B | 10,039,746 B | +3.01% | domain class (2cd98b21) |
| textreal.best stream-st | 9,746,815 B | 10,031,684 B | +2.93% | domain class (2cd98b21) |
| textreal.best stream-mt | 9,847,162 B | 10,091,109 B | +2.48% | domain class (2cd98b21) |
| textreal l14 stream ladder | 9,616,502 B | 9,962,696 B | +3.60% | domain class (2cd98b21) |
| textreal l15 stream ladder | 9,590,249 B | 9,950,556 B | +3.76% | domain class (2cd98b21) |

The trade buys the cell's wall: textreal.best reads x1.27 and 1.29 across the two serial runs against 2.04 and 2.06, the landing's own 1.58x, and the ladder's rows 14-15 read 1.15 and 1.08 against the 2026-12-07 pass's 0.55 and 0.45. Jsonreal.best keeps its bytes and reads 1.16 and 1.21 against 1.15 and 1.19, dll100.best 1.12 and 1.11 against 1.08 and 1.10, and dll100.opt 0.86 and 0.87 against 0.80. Json.best reads 0.46 and 0.45 against 0.37 and 0.44 at unchanged bytes, the cell's own layout-sensitive class, which has wandered 0.37 to 0.46 across the last three passes. The fastest row's word extension (d006cc01) is byte-identical and reads jsonreal.fastest x1.29 and textreal.fastest 1.79 against 1.30 and 1.82, inside the lane's own locked A/B of +0.6 and +1.8 percent.

| cell | 2026-12-07 | 2026-12-09 | landing |
|---|---:|---:|---|
| textreal.best bulk-st x | 2.041 / 2.061 | 1.273 / 1.290 | domain class (2cd98b21), +2.93 percent size |
| textreal.best stream-mt8 x | 0.854 | 0.613 | domain class (2cd98b21), +2.48 percent size |
| jsonreal.best bulk-st x | 1.154 / 1.192 | 1.159 / 1.207 | none, inside the cell's spread |
| dll100.best bulk-st x | 1.081 / 1.097 | 1.116 / 1.130 | domain class (2cd98b21) at unchanged bytes |
| dll100.opt bulk-st x | 0.839 | 0.860 / 0.868 | domain class (2cd98b21) at unchanged bytes |
| json.best bulk-st x | 0.374 / 0.436 | 0.457 / 0.451 | none, the cell's layout wander |
| jsonreal.fastest x | 1.304 / 1.295 | 1.294 | none, inside the spread |
| textreal.fastest x | 1.816 / 1.818 | 1.793 | word extension (d006cc01), -1.9 percent on the lane's A/B |
| textreal.l14 stream ladder x | 2.307 | 1.329 | domain class (2cd98b21), +3.60 percent size |
| textreal.l15 stream ladder x | 1.792 | 0.919 | domain class (2cd98b21), +3.76 percent size |
| textreal.zst3 mt16 over zstd stream | 1.97x | 2.14x | decode census pass, inside the cells' spread |
| ratio-real geo-mean | +1.90% | +1.67% | the domain class's four textreal.best cells |

## Decode single-thread

Throughput is MiB/s of raw data for bulk and streaming decode with 64 KiB pulls. x is our time divided by zstd's time, so below 1 means we are faster, and the harness spread is at most ±0.01 on every cell. The `text` rows read on the regenerated corpus, so their frames and both sides' absolutes are new; every other cell reproduces its 2026-12-07 reading inside the spread.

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

Every non-text cell sits within 0.05 of its 2026-12-07 x, and the widest is skewed.zst9.bulk at 0.83 to 0.81. Skewed.zst9 stays the widest win at 0.81 bulk and 0.87 stream, random.zst3.stream the widest stream win at 0.81, and skewed.zst19 the one cell at or above parity at 1.04 bulk. The dll100 bulk band reads 0.93 to 1.00 and the stream band 0.97 to 1.02, and the multi payload reads x0.93 bulk and 0.94 stream. On the regenerated text corpus the MT-decode-relevant frames stay ahead: text.zst9 reads 0.96 bulk and 0.97 stream.

## Decode single-thread, real corpus

The real payloads run the same interleaved bulk and streaming cells, with the streaming rows at five pull sizes. The table carries the 64 KiB pull. Jsonreal's stream band reads x0.99 to 1.03 across every pull, textreal 0.87 to 0.95, the dll100 rows 0.95 to 1.02 and the multi payload 0.93 to 0.95. This section is the README decode figure's data source.

| file | bulk ours | bulk zstd | bulk x | stream ours | stream zstd | stream x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 2936 | 2964 | 1.01 | 2841 | 2897 | 1.02 |
| jsonreal.zst3 | 2956 | 2915 | 0.98 | 2856 | 2851 | 0.99 |
| jsonreal.zst9 | 2952 | 2871 | 0.97 | 3109 | 3142 | 1.01 |
| textreal.zst1 | 1802 | 1714 | 0.95 | 1716 | 1632 | 0.95 |
| textreal.zst3 | 1567 | 1360 | 0.86 | 1492 | 1304 | 0.87 |
| textreal.zst9 | 1666 | 1457 | 0.87 | 1476 | 1318 | 0.89 |
| dll100.zst1 | 1500 | 1523 | 1.01 | 1445 | 1459 | 1.01 |
| dll100.zst3 | 1742 | 1672 | 0.95 | 1681 | 1620 | 0.96 |
| dll100.zst9 | 2135 | 2041 | 0.95 | 2039 | 1964 | 0.96 |
| dll100.zst19 | 1854 | 1750 | 0.94 | 1790 | 1714 | 0.95 |
| multi.zst3 | 3264 | 3050 | 0.93 | 3260 | 3075 | 0.94 |

Every cell sits within 0.03 of its 2026-12-07 x, so the decode census landed no wall change. Textreal's zst3 and zst9 rows stay the widest wins at 0.86 and 0.87 bulk, and jsonreal.zst3 reads the one row at or under parity on the bulk side.

## Decode multi-thread scaling

Throughput is MiB/s at 1, 2, 4, 8 and 16 workers, and libzstd has no MT decode, so the reference is its single-thread streaming cell. The dll row comes from `files --threads` at the same budget, with its reference taken from this pass's `dll100.zst3` streaming cell. The `text` row reads on the regenerated corpus.

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| json.zst3 | 2043 | 1750 | 2604 | 2899 | 3158 | 3172 |
| text.zst3 | 1841 | 1517 | 2213 | 2654 | 2820 | 2847 |
| skewed.zst9 | 908 | 721 | 1337 | 1474 | 1744 | 1692 |
| random.zst3 | 9678 | 8829 | 9563 | 9617 | 9629 | 9141 |
| dll100.zst3 | 1739 | 1627 | 2453 | 2867 | 3054 | 3065 |

Json mt16 reads 1.81 times the reference and 1.55 times its own single-thread, dll100 1.89 and 1.76, skewed 1.92 times single-thread and 2.42 times the reference at mt8, random flat at 0.95 to 1.00. On the regenerated text corpus the denser level-3 frame now scales: mt16 reads 1.55 times single-thread and 1.88 times the reference, where the stale corpus's nearly incompressible frame stayed flat. The walls are sequence-read and aggregate-bandwidth bound, tracked as todograph item 1 (`todograph show 1`).

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 | 3070 | 2869 | 3761 | 4143 | 4316 | 4182 |
| textreal.zst3 | 1639 | 1314 | 1939 | 2546 | 2741 | 2808 |

Jsonreal mt16 reads 1.46 times the reference and textreal 2.14, against the corpus cells' 0.95 to 2.42 band, and the real pair moved by no more than 4 percent pass to pass.

```
bench/big/multi.zst3: 32.00 MiB raw, 3412 MiB/s (med; min 3340)
  mt2: 4379 MiB/s (med; min 2709)
  mt4: 6207 MiB/s (med; min 4169)
  mt8: 9315 MiB/s (med; min 6240)
  mt16: 9867 MiB/s (med; min 7533)
bench/big/multi_small.zst3: 6.23 MiB raw, 2517 MiB/s (med; min 2426)
  mt2: 2882 MiB/s (med; min 2388)
  mt4: 4593 MiB/s (med; min 2489)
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
```

The multi-frame payloads scale at 2.88 to 3.20 times single-thread at mt16, multi_balanced 3.20, multi 2.89 and multi_small 2.88, against the single-frame corpus cells' 0.95 to 2.42 band, and the two-domain payload reads 1.62, its second frame's restart-poor half setting the pace.

## Encode single-thread bulk

Throughput and ratio are per shape with checksums off on both sides, and the tier column names the ladder tier. The pairing is libzstd levels 1, 3, 9, 13, 17 and 19, and x is our time divided by zstd's, so below 1 means we are faster. These cells ran at `--parallel 1`, so their absolutes are serial readings. The `text` rows read on the regenerated corpus.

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

The two runs agree on every non-text cell inside their spreads. Json.balanced holds at 0.78 against 0.77, json.best reads 0.46 and 0.45 against 0.37 and 0.44, and the dll rows read fastest 1.00, fast 0.98, balanced 0.98, best 1.12, opt 0.86 and ultra 0.94 at unchanged bytes. The tree rows' domain class is the pass's one wall move on these cells: dll100.best reads 1.12 and 1.11 against 1.08 and 1.10 and dll100.opt 0.86 and 0.87 against 0.80.

Sizes are byte-identical to the 2026-12-07 pass outside `text`: dll100 stays at 19,570,844 B balanced and 19,565,854 B best against libzstd's 22,701,602 and 22,456,971, 13.8 and 12.9 percent smaller, opt 16.1 and ultra 16.6. On the regenerated text corpus the level-9 row reads 642,473 B at ratio 52.23 against zstd's 1,028,240 at 32.63, a +60 percent density cell that the stale corpus's near-incompressible frame hid.

## Encode single-thread bulk, real corpus

The real payloads run the same six-tier cells at `--parallel 1`. Dll100's rows sit in the table above, measured in the same section.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | jsonreal | 866 | 7.94 | 1122 | 7.89 | 1.29 |
| fastest | textreal | 252 | 2.47 | 453 | 2.45 | 1.79 |
| fast | jsonreal | 751 | 9.11 | 857 | 9.09 | 1.14 |
| fast | textreal | 247 | 2.82 | 259 | 2.82 | 1.04 |
| balanced | jsonreal | 218 | 11.86 | 218 | 10.69 | 1.00 |
| balanced | textreal | 61 | 3.23 | 75 | 3.21 | 1.23 |
| best | jsonreal | 39 | 12.20 | 46 | 10.81 | 1.16 |
| best | textreal | 12 | 3.34 | 15 | 3.33 | 1.27 |
| opt | jsonreal | 17 | 12.16 | 14 | 12.19 | 0.84 |
| opt | textreal | 6 | 3.57 | 5 | 3.59 | 0.82 |
| ultra | jsonreal | 8 | 12.75 | 7 | 12.76 | 0.80 |
| ultra | textreal | 4 | 3.68 | 3 | 3.68 | 0.97 |

The domain class is the only size move: textreal.best reads 10,031,681 B against 9,746,812 at +2.93 percent, the priced trade, and every other row keeps its bytes. The same cell buys the wall: textreal.best reads x1.27 and 1.29 across the two runs against 2.04 and 2.06, and textreal.opt and ultra read 0.82 and 0.97 at unchanged bytes against 0.80 and 0.90. Jsonreal.best reads 1.16 and 1.21 against 1.15 and 1.19, jsonreal.balanced 1.00 and 1.01 against 1.04 and 1.02, and the fastest tiers read 1.29 on jsonreal against 1.30 and 1.29 and 1.79 on textreal against 1.82.

## Encode multi-thread bulk

Throughput is MiB/s with a cold pool per call on both sides, at 8 workers in the first table and 16 in the second, and the ratio columns sit at the table's worker count. x is our time divided by zstd's at the same worker count, so below 1 means we are faster. The `text` rows read on the regenerated corpus.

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

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 5603 | 6.35 | 1750 | 6.11 | 0.31 |
| fastest | text | 3157 | 3.58 | 1522 | 3.51 | 0.49 |
| fastest | skewed | 3524 | 2.00 | 1543 | 2.00 | 0.45 |
| fast | json | 3169 | 5.30 | 1015 | 5.31 | 0.32 |
| fast | text | 2541 | 4.00 | 834 | 4.00 | 0.33 |
| fast | skewed | 1552 | 1.92 | 623 | 1.92 | 0.40 |
| balanced | json | 534 | 7.19 | 197 | 5.95 | 0.37 |
| balanced | text | 623 | 52.23 | 664 | 32.63 | 1.06 |
| balanced | skewed | 652 | 2.00 | 115 | 1.84 | 0.18 |

Every non-text cell holds inside its spread against the 2026-12-07 pass: json.balanced.mt8 reads 0.49 against 0.48, mt16 0.37 against 0.37, skewed.balanced 0.19 and 0.18 against 0.17 and 0.19, and json.fastest.mt8 1.04 against 1.10 on the cell's recorded 0.84 to 1.65 cross-pass band. On the regenerated text corpus the balanced row's frame carries the 52.23 ratio and reads 1.09 at mt8 and 1.06 at mt16. The warm-pool reference reads zstd json.fast mt16 at 1577 MiB/s at the 16-worker shape and 1587 at the 8-worker shape, against the 2026-12-07 pass's 1556 and 1577.

## Encode streaming

Throughput uses 64 KiB pulls and interleaved medians, with single-thread and MT8 columns from one `--shape json,text,jsonreal,textreal --file bench/big/dll100.raw` run. x is our time divided by zstd's at the same mode, so below 1 means we are faster. This run is the README stream-mt8 figure's data source. The `text` cells read on the regenerated corpus.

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

The domain class owns the moved cells. Textreal.best.stream-mt8 reads 0.61 against 0.85 over the +2.48 percent larger frame, and the same payload's opt and ultra stream-mt8 cells read 0.27 and 0.32 against 0.30 and 0.36 at unchanged bytes, so the tree rows' MT stream cells read the landing's own win there too. The best rows hold their near verdict on the corpus side, json.best at 0.39 single-threaded and 0.15 at mt8, and text.best.stream-mt8 stays bimodal on the regenerated corpus at 1.08 on a draw whose range runs 1.030 to 1.097. On the real payloads the fast tiers read at parity single-threaded, jsonreal.fast 0.99 and textreal.fast 0.96, and stream-mt8 wins the jsonreal balanced and deep rows at 0.44, 0.22 and 0.26, dll100's fast, opt and ultra at 0.48, 0.46 and 0.59, while textreal's fastest and balanced trail at 2.29 and 1.12 and dll100's fastest, best at 1.96 and 1.59.

The bulk-MT ceilings the same run prints, MiB/s at 8 workers: json fastest 3892, fast 2326, balanced 440, best 80, opt 20 and ultra 8; text 1887, 1858, 613, 180, 99 and 58; jsonreal 1252, 1145, 476, 39, 44 and 20; textreal 817, 770, 189, 17, 14 and 8; dll100 1007, 886, 204, 54, 57 and 31.

## Stream ladder

The stream-ladder section runs `matrix --mode enc-stream --full-ladder --no-mt --parallel 1` over json, text, jsonreal, textreal and dll100, levels 1-22 on both sides at 64 KiB pulls, and feeds the README encode figure cell by cell. 85 of the 110 frames reproduce the 2026-12-07 ladder byte for byte on both sides. The 22 `text` frames are the regenerated corpus, and the three textreal frames at levels 13, 14 and 15 are the domain class: l13 moves 9,746,815 to 10,031,684 B at x2.019 to 1.207, l14 9,616,502 to 9,962,696 at 2.307 to 1.329 and l15 9,590,249 to 9,950,556 at 1.792 to 0.919, the landing's priced 1.80x and 2.02x on rows 14 and 15. The rest of the ladder holds inside the wander its n=2 and n=3 class carries: outside those three jsonreal's widest residual is l11's 0.890 to 0.930, dll100's l16 1.126 to 1.101 and json's l17 0.791 to 0.797 at unchanged frame sizes.

## Compression-ratio sweep

The sweep runs `zstdx-bench ratio` on the 5 synthetic shapes, 6 tiers, bulk and stream modes and single-thread and 4-worker MT, one deterministic pass per cell with checksums off. The delta is ours over zstd's ratio minus 1, aggregated as a geo-mean, and every cell is roundtrip-gated. The wall time is 91.5 s at the stock parallel 16, and the header carries the corpus fingerprint `5707501d12bb9ec7`.

The geo-mean over 120 cells is **+4.02%**, the first recorded pass on the regenerated corpus and exactly the figure the R133 correction quoted from a fresh-corpus run (research.md). By mode it reads bulk single-thread **+2.23%**, bulk MT **+5.85%**, stream single-thread **+2.20%** and stream MT **+5.86%**. By shape it reads json +7.05%, text +8.43%, skewed +2.78%, random plus or minus zero and zeros +2.06%. The worst cell is text.opt.bulk-st at -0.68 percent and the best text.balanced.bulk-mt at +60.04, the regenerated text row's long-distance repeat class that the stale corpus's flat frame hid.

The losing set is the recorded residue at unchanged bytes: json.opt at -0.11 to -0.16 percent, text.opt bulk-st at -0.68 and stream-st at -0.65, skewed.opt at -0.06 and skewed.ultra at -0.03 to -0.05, and json.fast MT at -0.12 to -0.14. The sweep's per-cell rows diff byte for byte against the R133 record's fresh-corpus run, so the geo-mean quote is now reproducible from the tracked corpus.

## Real-corpus ratio sweep

The same sweep over the two real shapes runs 48 cells and took 39.4 s. The geo-mean is **+1.67%**, from the 2026-12-07 pass's +1.90%, reading jsonreal **+3.49%** and textreal **-0.12%**. By mode it reads bulk-st +2.05%, bulk-mt +1.79%, stream-st +2.13% and stream-mt +0.71%. The best row stays the strongest tier at +6.51 to +6.91 percent by mode, +13.74 on jsonreal's bulk-mt cell, and jsonreal.best.stream-mt stays at 2,754,919 B. The four textreal.best cells are the domain class's trade, which turns the shape's geo-mean from +0.35 to -0.12, and textreal.balanced.stream-mt stays the worst recorded cell at -2.30 percent, the un-ported stream-side storage substitution tracked as todograph item 42.

## Full numeric ladder

The cell text reads ours/zstd throughput followed by the x ratio. Cells whose three minimum rounds already cover the 500 ms budget stop at n=3, which affects json levels 6-22 and skewed 4-22, so those absolutes carry the widest drift band. The asymmetric-cell cap stops random levels 17-22 at n of 3 to 5. x is our time divided by zstd's, so below 1 means we are faster. Every ladder size outside `text` reproduces the 2026-12-07 bytes, and the `text` column reads on the regenerated corpus.

### Ladder speed

| level | json | text | skewed | random | zeros |
|---|---|---|---|---|---|
| 1 | 661/807 x1.22 | 294/489 x1.66 | 2573/1197 x0.46 | 1968/1861 x0.94 | 44259/9904 x0.22 |
| 2 | 525/613 x1.16 | 289/408 x1.41 | 2500/767 x0.30 | 1978/1789 x0.90 | 43774/9936 x0.22 |
| 3 | 432/461 x1.07 | 325/340 x1.04 | 204/220 x1.07 | 1969/1820 x0.92 | 43359/8262 x0.19 |
| 4 | 403/425 x1.05 | 312/326 x1.03 | 147/161 x1.09 | 1966/1583 x0.80 | 44263/8103 x0.18 |
| 5 | 202/260 x1.28 | 174/195 x1.11 | 2171/126 x0.05 | 2167/1589 x0.73 | 44684/6254 x0.13 |
| 6 | 148/186 x1.25 | 118/141 x1.18 | 2046/106 x0.05 | 2149/1538 x0.71 | 43650/2762 x0.06 |
| 7 | 125/162 x1.29 | 101/122 x1.20 | 1815/98 x0.05 | 2143/1395 x0.65 | 41933/2726 x0.06 |
| 8 | 100/124 x1.23 | 77/95 x1.22 | 1714/80 x0.04 | 2147/1410 x0.65 | 43974/1759 x0.04 |
| 9 | 149/115 x0.77 | 852/756 x0.88 | 1745/71 x0.04 | 2126/1314 x0.61 | 31422/1737 x0.05 |
| 10 | 69/83 x1.21 | 577/618 x1.07 | 1560/55 x0.03 | 2128/1063 x0.50 | 39325/1665 x0.04 |
| 11 | 52/59 x1.13 | 449/481 x1.07 | 1689/32 x0.01 | 2108/1024 x0.48 | 44191/1691 x0.03 |
| 12 | 45/49 x1.09 | 417/362 x0.86 | 1353/20 x0.01 | 1845/514 x0.26 | 42397/901 x0.02 |
| 13 | 74/29 x0.40 | 177/204 x1.15 | 511/8 x0.01 | 2143/174 x0.08 | 29509/622 x0.02 |
| 14 | 66/22 x0.34 | 139/160 x1.15 | 172/8 x0.04 | 2059/79 x0.03 | 32305/550 x0.01 |
| 15 | 62/12 x0.20 | 123/133 x1.08 | 176/6 x0.03 | 2069/83 x0.04 | 32157/498 x0.01 |
| 16 | 8/8 x0.96 | 118/101 x0.85 | 3/4 x1.50 | 2135/12 x0.00 | 43835/996 x0.02 |
| 17 | 7/6 x0.81 | 115/89 x0.78 | 3/2 x0.68 | 2135/9 x0.00 | 35157/826 x0.02 |
| 18 | 3/4 x1.05 | 75/69 x0.91 | 2/2 x1.09 | 3424/8 x0.00 | 33707/795 x0.02 |
| 19 | 3/2 x0.89 | 61/50 x0.83 | 2/1 x0.82 | 3470/7 x0.00 | 33859/606 x0.01 |
| 20 | 3/2 x0.76 | 62/51 x0.81 | 2/1 x0.75 | 1869/5 x0.00 | 32912/364 x0.01 |
| 21 | 2/2 x0.83 | 60/46 x0.78 | 1/1 x0.83 | 2175/7 x0.00 | 27190/210 x0.00 |
| 22 | 2/1 x0.50 | 63/45 x0.72 | 1/1 x0.87 | 2192/9 x0.00 | 33599/182 x0.00 |

Json 13-15 read x0.20 to 0.41 at the store gate's bytes and skewed 13-15 x0.01 to 0.04 against zstd's 6 to 8 MiB/s. Text's chain rows 13-15 read 1.08 to 1.15 on the regenerated corpus's long-distance repeat class and its levels 16-22 read 0.72 to 0.91. Skewed reads behind at levels 3 and 4, 1.07 and 1.09, and at level 16, 1.50. Random levels 17-19 read 2135 to 3470 MiB/s at byte-exact ratio 1.00, and zeros 27190 to 48657 MiB/s at x0.00 to 0.22. Cross-pass absolute moves on the n=2 and n=3 class stay inside the wander the methodology records.

### Ladder ratio

The ratio table reads ours over zstd at the same numeric level, where a higher number means we are denser. Every row outside `text` reproduces the 2026-12-07 bytes, and the `text` column reads on the regenerated corpus, whose balanced-through-ultra rows carry the long-distance repeat class at ratios 52 to 59.

| level | json | text | skewed | random | zeros |
|---|---:|---:|---:|---:|---:|
| 1 | 6.41/6.11 | 3.60/3.51 | 2.00/2.00 | 1.00/1.00 | 32577.12/32171.08 |
| 2 | 6.39/5.73 | 3.71/3.73 | 2.00/2.00 | 1.00/1.00 | 32577.12/32171.08 |
| 3 | 5.30/5.29 | 4.00/4.00 | 1.92/1.92 | 1.00/1.00 | 32577.12/32171.08 |
| 4 | 5.29/5.28 | 4.05/4.04 | 1.81/1.81 | 1.00/1.00 | 32577.12/32171.08 |
| 5 | 5.86/5.57 | 4.29/4.32 | 2.00/1.86 | 1.00/1.00 | 32577.12/32171.08 |
| 6 | 6.63/5.76 | 4.50/4.51 | 2.00/1.86 | 1.00/1.00 | 32577.12/32201.95 |
| 7 | 6.75/5.84 | 4.61/4.63 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 8 | 7.16/5.99 | 4.68/4.70 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 9 | 7.20/5.95 | 52.23/52.40 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 10 | 7.18/6.03 | 52.91/53.05 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 11 | 7.25/6.08 | 53.31/53.49 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 12 | 7.25/6.08 | 53.33/53.51 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 13 | 7.24/6.10 | 54.08/54.17 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 14 | 7.24/6.13 | 54.59/54.71 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 15 | 7.24/6.16 | 54.80/55.00 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 16 | 7.30/7.10 | 58.19/58.25 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 17 | 7.48/7.49 | 58.28/58.68 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 18 | 7.42/7.42 | 59.13/59.11 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 19 | 7.42/7.42 | 59.23/59.21 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 20 | 7.42/7.41 | 59.23/59.21 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |
| 21 | 7.41/7.41 | 59.23/59.21 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |
| 22 | 7.41/7.41 | 59.23/59.21 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |

## Small-payload encode

Each cell is a per-call encode of the given size with checksums off, and x is our time divided by zstd's, so below 1 means we are faster. Sizes run 1 KiB, 4 KiB, 64 KiB and 1024 KiB for json and text at levels 1, 3 and 9. The `text` cells read on the regenerated corpus. The json level-9 row matches todograph item 4's closed floor to 0.01 on every size, and the round's landings do not reach this band: the head cut needs a declared length of at least 4 MiB and the tree rows' domain class arms only above it.

| cell | x | ±MAD | range | n |
|---|---:|---:|---|---:|
| json-1K l1 | 1.219 | 0.001 | 1.210..1.226 | 35 |
| json-4K l1 | 1.332 | 0.001 | 1.320..1.341 | 62 |
| json-64K l1 | 1.350 | 0.025 | 1.278..1.455 | 93 |
| json-1024K l1 | 1.216 | 0.001 | 1.100..1.311 | 87 |
| text-1K l1 | 1.607 | 0.001 | 1.605..1.608 | 22 |
| text-4K l1 | 1.505 | 0.001 | 1.500..1.508 | 36 |
| text-64K l1 | 1.875 | 0.059 | 1.791..1.981 | 47 |
| text-1024K l1 | 1.565 | 0.002 | 1.554..1.574 | 42 |
| json-1K l3 | 1.295 | 0.002 | 1.289..1.299 | 30 |
| json-4K l3 | 1.132 | 0.001 | 1.121..1.142 | 64 |
| json-64K l3 | 1.000 | 0.017 | 0.975..1.085 | 98 |
| json-1024K l3 | 1.165 | 0.002 | 1.149..1.172 | 61 |
| text-1K l3 | 1.301 | 0.001 | 1.298..1.304 | 24 |
| text-4K l3 | 1.111 | 0.001 | 1.108..1.119 | 40 |
| text-64K l3 | 1.086 | 0.014 | 1.052..1.178 | 58 |
| text-1024K l3 | 1.063 | 0.001 | 1.054..1.070 | 45 |
| json-1K l9 | 1.089 | 0.000 | 1.087..1.092 | 17 |
| json-4K l9 | 0.945 | 0.001 | 0.941..0.950 | 22 |
| json-64K l9 | 0.674 | 0.001 | 0.671..0.676 | 14 |
| json-1024K l9 | 1.012 | 0.006 | 1.002..1.052 | 17 |
| text-1K l9 | 1.786 | 0.000 | 1.783..1.787 | 8 |
| text-4K l9 | 1.654 | 0.012 | 1.611..1.680 | 9 |
| text-64K l9 | 2.479 | 0.008 | 2.471..2.530 | 5 |
| text-1024K l9 | 1.143 | 0.006 | 1.135..1.158 | 11 |


## R140 harness coverage (2026-12-12)

This section records the two coverage gaps the R139 target list had to leave open, measured once with the new flags on the tree at `a5510741` plus their landing. The corpus is generated fresh in that worktree, so the fingerprint is `45f1234366c3844d` and the `text` cells read on that corpus rather than the release pass's snapshot. The machine is the same AMD Eng Sample 100-000000870-32_Y with 32 visible threads, AVX-512 and BMI2, rustc 1.102.0-nightly (3839a756d 2026-12-08), release profile, one `target/release/zstdx-bench` at a time under `flock -x /tmp/myflock.lock`. `x` is our time divided by the reference time, `Δ%` is `zstdx_bytes / zstd_bytes - 1`, and the reference is libzstd 1.6.0 through the zstd crate binding 10600 at the same numeric level.

### Off-tier size rows

`ratio --ladder` walks 220 cells, the 120 tier cells plus the off-tier rows 16, 18 and 20-22 across five shapes and four modes. The tier block keeps its recorded form and reads `+4.04%` at this corpus, and the appended block reports apart from it. The flag costs 162 s on top of the 61 s tier sweep. The appended rows carry almost no movement: rows 18 to 22 sit at `+0.22` to `+0.23` percent, and only row 16 moves, at `+3.17` overall and `+5.75` in bulk-mt. Row 16's total comes from the `text` shape, at `+12.78` over its four cells. No appended cell reads sparser than parity: the widest is `text.l16.stream-st` at `-0.00`.

| level | bulk-st | bulk-mt | stream-st | stream-mt | all |
|---|---:|---:|---:|---:|---:|
| l16 | +0.81 | +5.75 | +0.45 | +5.81 | +3.17 |
| l18 | +0.29 | +0.19 | +0.21 | +0.19 | +0.22 |
| l20 | +0.29 | +0.20 | +0.23 | +0.22 | +0.23 |
| l21 | +0.28 | +0.20 | +0.22 | +0.21 | +0.23 |
| l22 | +0.27 | +0.20 | +0.21 | +0.20 | +0.22 |
| off-tier total | +0.39 | +1.28 | +0.26 | +1.30 | +0.81 |

| shape | bulk-st | bulk-mt | stream-st | stream-mt |
|---|---:|---:|---:|---:|
| json | +0.64 | +0.48 | +0.37 | +0.46 |
| text | +0.03 | +5.01 | +0.03 | +5.00 |
| skewed | +0.15 | +0.15 | +0.15 | +0.15 |
| random | +0.00 | +0.00 | +0.00 | +0.00 |
| zeros | +1.11 | +0.85 | +0.77 | +0.97 |

The `text` row-16 cells are the only class above one percent: `text.l16.bulk-st +0.03`, `text.l16.bulk-mt +27.28`, `text.l16.stream-st +0.03`, `text.l16.stream-mt +27.28`. The bulk-mt pair carries the whole row-16 total. Json row 16 reads `+2.85` bulk-st, `+2.27` bulk-mt, `+1.45` stream-st and `+2.28` stream-mt, and every other shape's row 16 stays inside 1.3. Rows 18 to 22 reproduce the ultra band's near-tie at `+0.20` to `+0.29`.

### Bulk-MT full tier grid

`matrix --mode enc-mt --mt-grid` ran the selected nine payloads, the five corpus shapes plus jsonreal, textreal, `--file bench/big/dll32.raw` and `--file bench/big/dll100.raw`, over all six tiers at one worker count per run. The grid is 54 cells per run and costs 523 s at `--mt-workers 4` and 773 s at 8, where the nine-cell default part takes 14 and 13 s. Byte geo-mean Δ reads `-10.29` at w4 and `-10.27` at w8. Per payload w4/w8: json -6.52/-6.48, text -14.89/-14.86, skewed -2.76/-2.75, random +0.00/+0.00, zeros -2.93/-2.93, jsonreal -3.05/-2.97, textreal +0.23/+0.25, dll32 -32.14/-32.14, dll100 -24.04/-23.98. Per tier w4/w8: fastest -19.72/-19.63, fast -9.56/-9.56, balanced -12.68/-12.68, best -12.28/-12.28, opt -3.01/-2.97, ultra -3.39/-3.38.

| payload | tier | zstd B | zstdx B w4 | Δ% w4 | x w4 | zstdx B w8 | Δ% w8 | x w8 | n w4 | n w8 |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| json | fastest | 5,488,123 | 5,243,285 | -4.46 | 1.223 | 5,256,354 | -4.22 | 0.976 | 36 | 58 |
| json | fast | 6,324,938 | 6,333,599 | +0.14 | 0.619 | 6,331,119 | +0.10 | 0.436 | 15 | 16 |
| json | balanced | 5,636,753 | 4,662,684 | -17.28 | 0.602 | 4,664,200 | -17.25 | 0.488 | 3 | 4 |
| json | best | 5,498,843 | 4,635,401 | -15.70 | 0.608 | 4,635,401 | -15.70 | 0.627 | 3 | 3 |
| json | opt | 4,481,379 | 4,481,531 | +0.00 | 0.322 | 4,481,531 | +0.00 | 0.322 | 2 | 2 |
| json | ultra | 4,522,546 | 4,524,057 | +0.03 | 0.376 | 4,524,057 | +0.03 | 0.383 | 2 | 2 |
| text | fastest | 9,559,590 | 9,336,517 | -2.33 | 1.427 | 9,349,360 | -2.20 | 1.218 | 19 | 33 |
| text | fast | 8,397,822 | 8,385,599 | -0.15 | 0.712 | 8,389,405 | -0.10 | 0.444 | 13 | 13 |
| text | balanced | 1,052,598 | 654,652 | -37.81 | 1.025 | 654,652 | -37.81 | 1.083 | 11 | 10 |
| text | best | 1,015,098 | 632,231 | -37.72 | 0.815 | 632,231 | -37.72 | 0.888 | 3 | 3 |
| text | opt | 582,597 | 586,675 | +0.70 | 0.886 | 586,675 | +0.70 | 0.890 | 3 | 3 |
| text | ultra | 577,386 | 576,951 | -0.08 | 1.008 | 576,951 | -0.08 | 1.002 | 3 | 3 |
| skewed | fastest | 16,782,365 | 16,782,609 | +0.00 | 0.824 | 16,783,041 | +0.00 | 0.784 | 50 | 49 |
| skewed | fast | 17,470,648 | 17,472,897 | +0.01 | 0.877 | 17,479,079 | +0.05 | 0.521 | 10 | 10 |
| skewed | balanced | 18,258,359 | 16,785,658 | -8.07 | 0.180 | 16,785,658 | -8.07 | 0.158 | 3 | 3 |
| skewed | best | 18,207,355 | 16,786,739 | -7.80 | 0.037 | 16,786,739 | -7.80 | 0.038 | 3 | 3 |
| skewed | opt | 16,802,359 | 16,782,236 | -0.12 | 0.001 | 16,782,236 | -0.12 | 0.001 | 3 | 4 |
| skewed | ultra | 16,807,639 | 16,782,236 | -0.15 | 0.001 | 16,782,236 | -0.15 | 0.001 | 3 | 4 |
| random | fastest | 33,555,210 | 33,555,210 | +0.00 | 0.954 | 33,555,210 | +0.00 | 0.948 | 31 | 31 |
| random | fast | 33,555,210 | 33,555,210 | +0.00 | 0.574 | 33,555,210 | +0.00 | 0.638 | 18 | 18 |
| random | balanced | 33,555,210 | 33,555,210 | +0.00 | 1.675 | 33,555,210 | +0.00 | 1.968 | 11 | 9 |
| random | best | 33,555,210 | 33,555,210 | +0.00 | 0.091 | 33,555,210 | +0.00 | 0.087 | 3 | 3 |
| random | opt | 33,555,210 | 33,555,210 | +0.00 | 0.006 | 33,555,210 | +0.00 | 0.003 | 3 | 4 |
| random | ultra | 33,555,210 | 33,555,210 | +0.00 | 0.004 | 33,555,210 | +0.00 | 0.002 | 2 | 4 |
| zeros | fastest | 1,148 | 1,034 | -9.93 | 0.199 | 1,034 | -9.93 | 0.246 | 174 | 164 |
| zeros | fast | 1,064 | 1,034 | -2.82 | 0.127 | 1,034 | -2.82 | 0.157 | 33 | 33 |
| zeros | balanced | 1,049 | 1,034 | -1.43 | 0.165 | 1,034 | -1.43 | 0.137 | 20 | 20 |
| zeros | best | 1,050 | 1,034 | -1.52 | 0.024 | 1,034 | -1.52 | 0.024 | 26 | 26 |
| zeros | opt | 1,042 | 1,034 | -0.77 | 0.046 | 1,034 | -0.77 | 0.044 | 13 | 13 |
| zeros | ultra | 1,042 | 1,034 | -0.77 | 0.037 | 1,034 | -0.77 | 0.038 | 13 | 12 |
| jsonreal | fastest | 4,276,813 | 4,245,037 | -0.74 | 1.233 | 4,268,437 | -0.20 | 1.047 | 46 | 76 |
| jsonreal | fast | 3,711,854 | 3,668,122 | -1.18 | 0.595 | 3,666,075 | -1.23 | 0.413 | 21 | 21 |
| jsonreal | balanced | 3,163,414 | 2,853,955 | -9.78 | 0.898 | 2,853,955 | -9.78 | 0.709 | 6 | 6 |
| jsonreal | best | 3,127,130 | 2,865,178 | -8.38 | 1.684 | 2,865,178 | -8.38 | 1.641 | 3 | 3 |
| jsonreal | opt | 2,752,563 | 2,803,166 | +1.84 | 0.316 | 2,803,166 | +1.84 | 0.307 | 3 | 3 |
| jsonreal | ultra | 2,630,971 | 2,646,722 | +0.60 | 0.341 | 2,646,722 | +0.60 | 0.335 | 2 | 2 |
| textreal | fastest | 13,691,621 | 13,567,681 | -0.91 | 1.512 | 13,575,237 | -0.85 | 1.411 | 16 | 25 |
| textreal | fast | 11,903,905 | 11,901,712 | -0.02 | 0.856 | 11,908,171 | +0.04 | 0.550 | 11 | 11 |
| textreal | balanced | 10,452,954 | 10,442,320 | -0.10 | 0.903 | 10,442,320 | -0.10 | 0.703 | 3 | 3 |
| textreal | best | 10,089,034 | 10,039,746 | -0.49 | 1.299 | 10,039,746 | -0.49 | 1.223 | 3 | 3 |
| textreal | opt | 9,342,974 | 9,500,247 | +1.68 | 0.379 | 9,500,247 | +1.68 | 0.374 | 2 | 2 |
| textreal | ultra | 9,112,396 | 9,226,091 | +1.25 | 0.416 | 9,226,091 | +1.25 | 0.432 | 2 | 2 |
| dll32 | fastest | 16,657,127 | 5,503,857 | -66.96 | 1.602 | 5,503,857 | -66.96 | 1.809 | 17 | 21 |
| dll32 | fast | 7,606,251 | 4,712,703 | -38.04 | 1.212 | 4,712,703 | -38.04 | 1.060 | 13 | 16 |
| dll32 | balanced | 5,338,680 | 4,337,214 | -18.76 | 1.530 | 4,337,214 | -18.76 | 1.453 | 3 | 4 |
| dll32 | best | 5,297,349 | 4,307,093 | -18.69 | 5.493 | 4,307,093 | -18.69 | 5.426 | 3 | 3 |
| dll32 | opt | 4,671,466 | 3,977,372 | -14.86 | 0.442 | 3,977,372 | -14.86 | 0.427 | 3 | 3 |
| dll32 | ultra | 4,499,686 | 3,815,466 | -15.21 | 0.543 | 3,815,466 | -15.21 | 0.544 | 3 | 3 |
| dll100 | fastest | 47,774,210 | 24,234,517 | -49.27 | 1.735 | 24,234,517 | -49.27 | 2.578 | 6 | 6 |
| dll100 | fast | 31,453,297 | 21,396,945 | -31.97 | 1.342 | 21,396,945 | -31.97 | 1.382 | 5 | 6 |
| dll100 | balanced | 22,844,034 | 19,751,605 | -13.54 | 1.794 | 19,751,605 | -13.54 | 1.693 | 3 | 3 |
| dll100 | best | 22,616,439 | 19,686,626 | -12.95 | 2.371 | 19,686,626 | -12.95 | 2.388 | 2 | 2 |
| dll100 | opt | 20,578,624 | 17,754,992 | -13.72 | 0.590 | 17,825,039 | -13.38 | 0.413 | 2 | 2 |
| dll100 | ultra | 19,718,766 | 16,897,817 | -14.31 | 0.589 | 16,918,468 | -14.20 | 0.433 | 2 | 2 |

The grid puts the worst bulk-MT cells on payloads the default never walked. `dll32.best` reads x5.49 at w4 and 5.43 at w8, `dll100.best` 2.37 and 2.39, `dll32.balanced` 1.53 and 1.45, `dll100.balanced` 1.79 and 1.69, and `jsonreal.best` 1.68 and 1.64. `dll32.best` runs at 11 MiB/s against the reference's 61, and the deep rows keep two or three round pairs, so read them as one-pair readings. The other end holds the byte win, `dll32.fastest` at -66.96 percent of the reference's size and `dll32.fast` at -38.04, at x1.60 and 1.21. The real JSON tier rows keep the bulk-st grid's shape: `jsonreal.fastest` x1.23 at -0.74 percent and `jsonreal.fast` x0.59 at -1.18.
