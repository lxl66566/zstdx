# Bench Matrix (2026-12-20)

This page holds the raw measurement tables for the 2026-12-20 v0.9.0 release pass. Each section states what its table measures and how to read the columns. Throughout, `x = ours_time / zstd_time` (below 1 means we are faster), throughput is MiB/s of raw input, and ratio is input bytes divided by output bytes. The comparison target is libzstd 1.6.0 with `zstdmt` enabled, reached through the zstd crate's zstd-sys 2.2.0 binding. Conclusions are in [snapshot.md](snapshot.md); earlier archives (2026-12-09, 2026-12-07, 2026-11-30, 2026-11-25 R130, 2026-11-23 R111, 2026-11-21 R110, 2026-11-16 R109, 2026-11-07 R104, 2026-11-03 R94, 2026-11-02 R89, 2026-11-01 R86 and the 2026-10-31, 10-30, 10-25, 10-18, 10-01, 09-28, 09-27 and 09-19 passes) live in this file's git history.

## Run provenance

The pass ran on tree be90fb75 (release-prep tree; the engine is 181e0ace's) as one `bash bench/pass.sh all` invocation under the shared machine lock with no other bench or compile session, plus manual `dec-st` and `small` runs and two `--parallel 1` runs of `enc-st` and `enc-st-real` each, because every encode single-thread verdict stays serial. The dll payload was then switched from the legacy live concatenation to the pinned generator (`bash bench/gen_big.sh pinned`, dll100 SHA-256 `ee6483c7...2207b`, FNV fingerprint `bc104fe407703e3a`), and the dll-bearing sections `dec-st-real`, `files-dll`, `lanes` (controls), `enc-st-real` (both serial runs), `enc-stream-mt8-real` and `stream-ladder` were rerun on the pinned bytes. The machine is an AMD Eng Sample 100-000000870-32_Y (Zen4-class, 32 visible cores, AVX-512, BMI2, max clock 5386 MHz), the same machine as every pass since 09-12. The toolchain is rustc 1.102.0-nightly (3839a756d 2026-12-08), release profile with codegen-units 1. The reference header reads `libzstd 1.6.0, binding 10600`.

The base pass took 2,854 s across its sections (ratio 60 s, micro 157 s, dec-mt 13 s, files-dll 3 s, files-multi 10 s, enc-mt8 13 s, enc-mt16 12 s, lanes 100 s, ladders 517 s total, stream-ladder 1,206 s, dec-st-real 70 s, dec-mt-real 7 s, ratio-real 45 s, enc-st-real 132 s, enc-stream-mt8-real 493 s). The manual serial `dec-st`, `small`, `enc-st` and `enc-st-real` runs, plus the pinned-payload reruns of the dll-bearing sections, followed separately. The corpus fingerprint is `5707501d12bb9ec7`, the same regenerated `text.raw` as the 2026-12-09 pass; the other synthetic shapes and the real payloads are unchanged. Correctness gates on the release tree: workspace nextest 1,016 passed (1 skipped), doctests 25, no-default-features 401, paranoid zstdx 809 across its targets, paranoid zstdx-cli 132, the ffi C harness against the pinned zstd ref, clippy clean on both feature sets, the fuzz-target check, and the gungraun bench builds on stable 1.100.1 and nightly 1.102.0.

The README figures read this pass's logs through `bench/plot_readme.py`: the decode figure from `pass-084/dec-st-real.log`, `pass-084/dec-mt-real.log` and `pass-084/files-dll.log`, the encode pareto from the stream ladder under `bench/data/stream-ladder-20261219/`, and the stream-mt8 figure from `pass-084/enc-stream-mt8-real.log`.

## Deltas against the 2026-12-09 pass

The window since 2026-12-09 carries R135 through R158: the Best and Opt rows' domain classes and body probes, the narrow-alphabet deep verdict, the opt and ultra MT strip fills with open dense-binary feeds, the decode table cache and uniform literal AVX2 lane, the shared sequence, literal and entropy writers, the dictionary seed tail cache and small-payload screens, and the LDM split cache. The 120-cell ratio sweep reads **+4.04%** against +4.02, and the real-axis sweep reads **+1.46%** (jsonreal +2.81, textreal +0.13) against +1.67 (jsonreal +3.49, textreal -0.12). Every dll100 cell now reads on the pinned payload, whose SHA-256 and FNV fingerprint are above; the 2026-12-09 pass ran the legacy live concatenation, so dll columns are not cross-comparable.

Non-dll size changes follow the landings: jsonreal levels 13-15 grow 5.00 to 5.37 percent through the far-repeat tree domain knee, jsonreal opt and ultra move +1.83 and +0.53, json levels 5-8 shrink 0.60 to 0.62 percent and opt -0.15, skewed levels 16-22 land 0.17 to 0.20 percent denser, and text moves within 0.32 percent. Dll100 on the pinned payload reads 31,688,820 B at fastest (33.8 percent under libzstd's 47,884,851 B) and 19,610,037 B at best (9.1 percent under libzstd's 21,583,033 B).

Timing moves are broad and positive on non-dll cells: 272 of 354 comparable cells improve x by more than 5 percent and none regresses by more than 5 percent outside the deep opt/ultra stream-MT class, whose 25-40 percent wall price R140 lane C recorded as the cost of its byte win, the deep zeros rows, which read within 0.4 ms absolute, and the one-round json.l22 cell. Decode improves 5 to 17 percent across the corpus and real axes. The stream ladder has no non-dll cell slower than its 2026-12-09 reading, with jsonreal levels 13-17 and text levels 13-15 the largest wins at 35 to 47 percent.

## Decode single-thread

Throughput is MiB/s of raw data for bulk and streaming decode with 64 KiB pulls. x is our time divided by zstd's time, harness spread at most ±0.01 on every cell. The `text` rows read on the regenerated corpus; the dll100 rows read on the pinned frames.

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

Every cell improves or holds inside the pass bands against the 2026-12-09 pass. Skewed.zst1 is the widest win at 0.36 bulk and 0.25 stream, skewed.zst19 0.47 and 0.35, and random.zst3.stream the widest stream win among the structured rows at 0.78. Json reads 0.85 to 0.95 bulk and 0.80 to 0.95 stream, text 0.82 to 0.97, and the corpus FSE and copy-loop residues stay in [dec-gap](dec-gap.md).

## Decode single-thread, real corpus

The real payloads run the same interleaved bulk and streaming cells, streaming rows at five pull sizes. The table carries the 64 KiB pull. This section is the README decode figure's data source.

| file | bulk ours | bulk zstd | bulk x | stream ours | stream zstd | stream x |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst1 | 3300 | 2956 | 0.90 | 3057 | 2911 | 0.95 |
| jsonreal.zst3 | 3262 | 2892 | 0.89 | 3174 | 2866 | 0.90 |
| jsonreal.zst9 | 3213 | 2899 | 0.91 | 3470 | 3148 | 0.91 |
| textreal.zst1 | 1942 | 1706 | 0.88 | 1837 | 1647 | 0.90 |
| textreal.zst3 | 1624 | 1349 | 0.83 | 1685 | 1318 | 0.78 |
| textreal.zst9 | 1794 | 1452 | 0.81 | 1701 | 1319 | 0.78 |
| dll100.zst1 | 1757 | 1722 | 0.98 | 1666 | 1655 | 0.99 |
| dll100.zst3 | 2091 | 1940 | 0.93 | 2005 | 1875 | 0.94 |
| dll100.zst9 | 2469 | 2240 | 0.91 | 2427 | 2147 | 0.89 |
| dll100.zst19 | 2196 | 1974 | 0.90 | 2089 | 1945 | 0.93 |
| multi.zst3 | 3716 | 3003 | 0.81 | 3987 | 3093 | 0.78 |

Jsonreal reads x0.89 to 0.95 on every bulk row and 0.90 to 0.95 stream, textreal 0.81 to 0.90 bulk and 0.78 to 0.90 stream, the pinned dll100 rows 0.90 to 0.99, and the multi payload 0.81 bulk and 0.78 stream. The real decode axes moved ahead of the 2026-12-09 pass across the board; the remaining attribution is in [dec-gap](dec-gap.md).

## Decode multi-thread scaling

Throughput is MiB/s at 1, 2, 4, 8 and 16 workers. libzstd has no MT decode, so the reference is its single-thread streaming cell. The dll row comes from `files --threads` at the same budget, reference taken from this pass's `dll100.zst3` streaming cell. The `text` row reads on the regenerated corpus.

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| json.zst3 | 2118 | 1746 | 2656 | 3108 | 3288 | 3280 |
| text.zst3 | 1985 | 1517 | 2115 | 2846 | 2983 | 3088 |
| skewed.zst9 | 950 | 716 | 1078 | 1559 | 1705 | 1436 |
| random.zst3 | 9703 | 8835 | 9542 | 9547 | 9656 | 9142 |
| dll100.zst3 | 2092 | 1875 | 2855 | 3214 | 3325 | 3432 |

Json mt16 reads 1.88 times the reference and 1.55 times its own single-thread, text 2.04 and 1.56, skewed 2.38 times the reference at mt8 and 1.80 times single-thread, dll100 1.83 times the reference and 1.64 times single-thread, and random holds 0.94 to 1.00 of single-thread. The walls are sequence-read and aggregate-bandwidth bound (todograph item 1).

| file | ours ST | zstd stream ST ref | mt2 | mt4 | mt8 | mt16 |
|---|---:|---:|---:|---:|---:|---:|
| jsonreal.zst3 | 3462 | 2876 | 4031 | 4462 | 4592 | 4435 |
| textreal.zst3 | 1737 | 1311 | 1919 | 2146 | 2713 | 2676 |

Jsonreal mt16 reads 1.54 times the reference and 1.28 times its own single-thread, textreal 2.04 times the reference and 1.54 times its own single-thread.

```
# payload: multi.zst3 5432935, fingerprint d344db07ea49d790
bench/big/multi.zst3: 32.00 MiB raw, 4073 MiB/s (med; min 3893)
  mt2: 4595 MiB/s (med; min 3071)
  mt4: 6520 MiB/s (med; min 4783)
  mt8: 9469 MiB/s (med; min 5492)
  mt16: 9862 MiB/s (med; min 7224)
# payload: multi_small.zst3 3298993, fingerprint 5b78840d356017ff
bench/big/multi_small.zst3: 6.23 MiB raw, 3112 MiB/s (med; min 2981)
  mt2: 3446 MiB/s (med; min 1703)
  mt4: 4909 MiB/s (med; min 3371)
  mt8: 6777 MiB/s (med; min 5444)
  mt16: 7741 MiB/s (med; min 4716)
# payload: multi_balanced.zst3 8372955, fingerprint 56bfb8bfdc1e7775
bench/big/multi_balanced.zst3: 33.00 MiB raw, 2991 MiB/s (med; min 2843)
  mt2: 3207 MiB/s (med; min 2137)
  mt4: 4162 MiB/s (med; min 2998)
  mt8: 6086 MiB/s (med; min 5158)
  mt16: 7996 MiB/s (med; min 6178)
# payload: multi_twodom.zst3 3171546, fingerprint 130bfce0534851e7
bench/big/multi_twodom.zst3: 25.41 MiB raw, 3628 MiB/s (med; min 2348)
  mt2: 4431 MiB/s (med; min 2595)
  mt4: 4945 MiB/s (med; min 3356)
  mt8: 4444 MiB/s (med; min 2550)
  mt16: 5443 MiB/s (med; min 3494)
```

The multi-frame payloads scale at 2.42 to 2.67 times single-thread at mt16 (multi_balanced 2.67, multi_small 2.49, multi 2.42), and the two-domain payload reads 1.50, its second frame's restart-poor half setting the pace.

## Encode single-thread bulk

Throughput and ratio are per shape with checksums off on both sides; the tier column names the ladder tier. The pairing is libzstd levels 1, 3, 9, 13, 17 and 19, and x is our time divided by zstd's. These cells ran at `--parallel 1`, so their absolutes are serial readings. The `text` rows read on the regenerated corpus; dll100 rows read on the pinned payload.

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

The two serial runs agree inside their spreads on every cell, with the largest run-to-run move inside 10 percent. Against the 2026-12-09 pass json reads fastest 1.11, fast 0.93, balanced 0.60, best 0.38, opt 0.76 and ultra 0.89, and text reads 1.31, 0.93, 0.67, 0.73, 0.63 and 0.77. Skewed balanced through ultra read 0.00 to 0.04, random 0.00 to 0.90 and zeros 0.02 to 0.15. Dll100 on the pinned payload reads 0.79, 0.91, 0.96, 0.98, 0.72 and 0.96, with 33.8 and 23.6 percent fewer bytes than libzstd at fastest and fast and 7.6 to 9.1 percent fewer from balanced up.

## Encode single-thread bulk, real corpus

The real payloads run the same six-tier cells at `--parallel 1`. Dll100's rows sit in the table above.

| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | jsonreal | 986 | 7.94 | 1118 | 7.89 | 1.13 |
| fastest | textreal | 325 | 2.47 | 449 | 2.45 | 1.39 |
| fast | jsonreal | 890 | 9.11 | 852 | 9.09 | 0.96 |
| fast | textreal | 271 | 2.82 | 261 | 2.82 | 0.96 |
| balanced | jsonreal | 241 | 11.86 | 220 | 10.69 | 0.92 |
| balanced | textreal | 71 | 3.23 | 75 | 3.21 | 1.06 |
| best | jsonreal | 61 | 11.62 | 44 | 10.81 | 0.71 |
| best | textreal | 15 | 3.33 | 15 | 3.33 | 0.99 |
| opt | jsonreal | 29 | 11.94 | 14 | 12.19 | 0.47 |
| opt | textreal | 7 | 3.58 | 5 | 3.59 | 0.72 |
| ultra | jsonreal | 10 | 12.69 | 7 | 12.76 | 0.64 |
| ultra | textreal | 4 | 3.68 | 3 | 3.68 | 0.90 |

Jsonreal.best reads 0.71 at +5.00 percent size against libzstd, down from 1.16 in the 2026-12-09 pass, and jsonreal.opt 0.47 at +1.83 percent size; the far-repeat domain knee and body-probe promotions carry those cells. Textreal.best reads 0.99 at +0.35 percent, and the fastest and fast rows read 1.13 and 0.96 on jsonreal and 1.39 and 0.96 on textreal. The two serial runs differ by more than 10 percent only on jsonreal.balanced and textreal.balanced, which read 0.92 and 0.81 on jsonreal and 1.06 and 0.93 on textreal across the pair.

## Encode multi-thread bulk

Throughput is MiB/s with a cold pool per call on both sides, at 8 workers in the first table and 16 in the second; the ratio columns sit at the table's worker count, and x is our time divided by zstd's at the same worker count. The `text` rows read on the regenerated corpus.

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


| level | shape | ours MiB/s | ours ratio | zstd MiB/s | zstd ratio | x |
|---|---|---:|---:|---:|---:|---:|
| fastest | json | 5740 | 6.35 | 1737 | 6.11 | 0.30 |
| fastest | text | 3603 | 3.58 | 1581 | 3.51 | 0.44 |
| fastest | skewed | 3529 | 2.00 | 1586 | 2.00 | 0.45 |
| fast | json | 3408 | 5.30 | 985 | 5.31 | 0.29 |
| fast | text | 2572 | 4.00 | 853 | 4.00 | 0.33 |
| fast | skewed | 1648 | 1.92 | 619 | 1.92 | 0.38 |
| balanced | json | 568 | 7.19 | 200 | 5.95 | 0.35 |
| balanced | text | 966 | 52.23 | 674 | 32.63 | 0.69 |
| balanced | skewed | 743 | 2.00 | 116 | 1.84 | 0.16 |

Against the 2026-12-09 pass the corpus MT cells improve widely: json.balanced.mt8 reads 0.40 against 0.49, mt16 0.35 against 0.37, json.fastest 0.97 against 1.04 and 0.30 against 0.31, text.balanced 0.68 at mt8 and 0.69 at mt16 against 1.09 and 1.06. Skewed.balanced reads 0.18 and 0.16 against 0.19 and 0.18, and mt16 json.fast 0.29 against 0.32. The warm-pool reference reads zstd json.fast at 1621 MiB/s on the 16-worker shape and 1539 at 8.

## Encode streaming

Throughput uses 64 KiB pulls and interleaved medians, with single-thread and MT8 columns from one `--shape json,text,jsonreal,textreal --file bench/big/dll100.raw` run on the pinned dll payload. x is our time divided by zstd's at the same mode. This run is the README stream-mt8 figure's data source. The `text` cells read on the regenerated corpus.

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

Single-thread streaming wins most cells: json.fastest 1.05, json.fast 0.86, json.balanced 0.50, json.best 0.34, json.opt 0.70 and json.ultra 0.81; text.fastest 1.23 and text.fast through ultra 0.60 to 0.89; jsonreal.fast 0.85 and deep rows 0.44 to 0.65; dll100 fastest through best 0.76 to 0.94, opt 0.62, and ultra 1.13. At mt8 the table carries the README figure cells; text.balanced reads 0.48 against 1.85 on the 2026-12-09 pass and json.best 0.13 against 0.15, while the far-domain jsonreal best row reads 0.53 against 0.81 and the jsonreal fastest row 0.41 against 1.58.

The same run prints these bulk-MT ceilings, MiB/s at 8 workers: json fastest -, fast -, balanced -, best -, opt -, ultra -; text fastest -, fast -, balanced -, best -, opt -, ultra -; jsonreal fastest -, fast -, balanced -, best -, opt -, ultra -; textreal fastest -, fast -, balanced -, best -, opt -, ultra -; dll100 fastest -, fast -, balanced -, best -, opt -, ultra -.

## Stream ladder

`matrix --mode enc-stream --full-ladder --no-mt --parallel 1` over json, text, jsonreal, textreal and dll100 on the pinned payload, levels 1-22 on both sides at 64 KiB pulls, feeds the README encode figure cell by cell. Every non-dll frame holds or improves its 2026-12-09 x; the size moves are the far-domain knee on jsonreal levels 13-18 (+1.21 to +5.37 percent), json levels 5-8 (-0.60 to -0.62 percent), textreal levels 10-15 (+0.26 to +0.68 percent) and skewed deep rows (0.17 to 0.20 percent denser). The largest speed wins are jsonreal levels 13-17 (-41 to -47 percent x) and text levels 13-15 (-33 to -35 percent x).

## Compression-ratio sweep

`zstdx-bench ratio` on the 5 synthetic shapes, 6 tiers, bulk and stream modes, single-thread and 4-worker MT, one deterministic pass per cell with checksums off. The delta is ours over zstd's ratio minus 1, aggregated as a geo-mean; every cell is roundtrip-gated. The wall time is 59.9 s at the stock parallel 16, and the header carries corpus fingerprint `5707501d12bb9ec7`.

The geo-mean over 120 cells is **+4.04%**, up from +4.02 on the same corpus. By mode: bulk single-thread **+2.25%**, bulk MT **+5.86%**, stream single-thread **+2.22%**, stream MT **+5.88%**. By shape: json +7.07%, text +8.45%, skewed +2.85%, random plus or minus zero, zeros +2.05%. Worst cell text.opt.stream-mt at -0.61 percent, best text.balanced.stream-mt at +60.05, the regenerated text row's long-distance repeat class.

The losing set at unchanged bytes stays inside one percent: text.opt -0.60 to -0.61, text.balanced -0.33, text.best -0.21 to -0.22, json.fast MT -0.12 to -0.14 and skewed MT -0.01 to -0.03. The opt and ultra rows move slightly denser on json and skewed through the R158 opt and entropy folds.

## Real-corpus ratio sweep

The same sweep over the two real shapes runs 48 cells in 44.7 s. Geo-mean **+1.46%** (2026-12-09: +1.67%), reading jsonreal **+2.81%** and textreal **+0.13%**. By mode: bulk-st +1.44%, bulk-mt +1.60%, stream-st +1.36%, stream-mt +1.45%. The best row is +3.76 to +4.12 percent by mode and +11.62 on jsonreal.balanced.stream-mt; the opt row reads -1.15 to -1.22 percent, with textreal.opt -0.31 to -0.86 percent and jsonreal.opt -1.58 to -2.05 percent. Jsonreal.best reads +7.56 to +8.42 percent over zstd-13 at +5.00 percent larger than the 2026-12-09 frame. Textreal.balanced.stream-mt flips to +0.35 percent, and jsonreal.opt.bulk-st reads the worst cell at -2.05 percent.

## Full numeric ladder

Cells read ours/zstd throughput followed by x. Cells whose three minimum rounds already cover the 500 ms budget stop at n=3 (json levels 6-22, skewed 4-22), so those absolutes carry the widest drift band; the asymmetric-cell cap stops random levels 17-22 at n=3 to 5. x is our time over zstd's. The `text` column reads on the regenerated corpus; the other shapes are byte-flat outside the rows listed in the stream ladder section.

### Ladder speed

| level | json | text | skewed | random | zeros |
|---|---|---|---|---|---|
| 1 | 748/799 x1.07 | 373/493 x1.32 | 2706/1195 x0.44 | 2084/1862 x0.90 | 54584/9913 x0.18 |
| 2 | 633/613 x0.97 | 350/408 x1.17 | 2659/768 x0.29 | 2080/1779 x0.84 | 57240/9901 x0.17 |
| 3 | 493/460 x0.93 | 369/341 x0.92 | 226/215 x0.95 | 2030/1649 x0.81 | 55572/8348 x0.15 |
| 4 | 448/429 x0.95 | 350/330 x0.94 | 166/160 x0.97 | 2039/1583 x0.77 | 63799/8502 x0.13 |
| 5 | 265/257 x0.97 | 197/195 x0.99 | 2544/125 x0.05 | 2260/1595 x0.71 | 49443/6311 x0.13 |
| 6 | 197/185 x0.94 | 144/141 x0.97 | 2560/105 x0.04 | 2213/1559 x0.70 | 43762/2779 x0.06 |
| 7 | 165/161 x0.96 | 137/123 x0.90 | 2511/98 x0.04 | 2203/1377 x0.62 | 36877/2742 x0.07 |
| 8 | 133/121 x0.91 | 108/96 x0.89 | 2446/80 x0.03 | 2189/1409 x0.64 | 36649/1763 x0.05 |
| 9 | 185/112 x0.61 | 1108/757 x0.68 | 1929/70 x0.04 | 2202/1162 x0.52 | 33414/1736 x0.05 |
| 10 | 92/83 x0.91 | 675/614 x0.91 | 1954/54 x0.03 | 2215/1061 x0.47 | 51035/1684 x0.03 |
| 11 | 68/59 x0.84 | 565/483 x0.86 | 2234/34 x0.01 | 2219/1061 x0.47 | 46327/1667 x0.04 |
| 12 | 59/49 x0.84 | 507/367 x0.72 | 1979/20 x0.01 | 2149/530 x0.25 | 47611/916 x0.02 |
| 13 | 81/29 x0.36 | 279/205 x0.73 | 561/8 x0.02 | 2043/175 x0.08 | 37514/628 x0.02 |
| 14 | 77/21 x0.29 | 212/168 x0.78 | 201/8 x0.04 | 2173/84 x0.04 | 26265/543 x0.02 |
| 15 | 69/11 x0.18 | 204/143 x0.70 | 181/6 x0.03 | 2189/78 x0.04 | 35692/484 x0.01 |
| 16 | 10/8 x0.79 | 149/100 x0.67 | 2046/4 x0.00 | 2207/12 x0.01 | 27707/997 x0.04 |
| 17 | 8/5 x0.67 | 144/92 x0.63 | 1990/2 x0.00 | 2203/9 x0.00 | 26094/810 x0.03 |
| 18 | 4/4 x0.99 | 87/69 x0.80 | 1992/2 x0.00 | 2238/8 x0.00 | 24309/800 x0.03 |
| 19 | 3/3 x0.89 | 71/52 x0.74 | 1980/1 x0.00 | 3538/6 x0.00 | 23957/595 x0.03 |
| 20 | 3/2 x0.73 | 72/52 x0.70 | 1919/1 x0.00 | 2236/5 x0.00 | 16284/355 x0.02 |
| 21 | 2/2 x0.84 | 73/45 x0.65 | 1998/1 x0.00 | 2234/7 x0.00 | 20707/206 x0.01 |
| 22 | 2/1 x0.54 | 69/46 x0.67 | 1973/1 x0.00 | 2276/9 x0.00 | 18432/178 x0.01 |

Json 13-15 read x0.18 to 0.36 at the domain rows' bytes and levels 16-22 read 0.54 to 0.99. Skewed 13-15 read x0.02 to 0.04 against zstd's 6 to 8 MiB/s and holds at or below parity on every level. Text's chain rows 13-15 read 0.70 to 0.78 on the regenerated corpus and its levels 16-22 read 0.63 to 0.80. Random levels 17-19 read 2,203 to 3,538 MiB/s at byte-exact ratio 1.00, and zeros 16,284 to 63,799 MiB/s at x0.01 to 0.18.

### Ladder ratio

The ratio table reads ours over zstd at the same numeric level (higher is denser).

| level | json | text | skewed | random | zeros |
|---|---:|---:|---:|---:|---:|
| 1 | 6.41/6.11 | 3.60/3.51 | 2.00/2.00 | 1.00/1.00 | 32577.12/32171.08 |
| 2 | 6.39/5.73 | 3.71/3.73 | 2.00/2.00 | 1.00/1.00 | 32577.12/32171.08 |
| 3 | 5.30/5.29 | 4.00/4.00 | 1.92/1.92 | 1.00/1.00 | 32577.12/32171.08 |
| 4 | 5.29/5.28 | 4.05/4.04 | 1.81/1.81 | 1.00/1.00 | 32577.12/32171.08 |
| 5 | 5.89/5.57 | 4.29/4.32 | 2.00/1.86 | 1.00/1.00 | 32577.12/32171.08 |
| 6 | 6.67/5.76 | 4.50/4.51 | 2.00/1.86 | 1.00/1.00 | 32577.12/32201.95 |
| 7 | 6.75/5.84 | 4.61/4.63 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 8 | 7.17/5.99 | 4.68/4.70 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 9 | 7.20/5.95 | 52.23/52.40 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 10 | 7.18/6.03 | 52.84/53.05 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 11 | 7.25/6.08 | 53.23/53.49 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 12 | 7.25/6.08 | 53.31/53.51 | 2.00/1.84 | 1.00/1.00 | 32577.12/32201.95 |
| 13 | 7.24/6.10 | 54.06/54.17 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 14 | 7.24/6.13 | 54.58/54.71 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 15 | 7.24/6.16 | 54.78/55.00 | 2.00/1.84 | 1.00/1.00 | 32577.12/32171.08 |
| 16 | 7.30/7.10 | 58.03/58.25 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 17 | 7.49/7.49 | 58.32/58.68 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 18 | 7.42/7.42 | 58.95/59.11 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 19 | 7.42/7.42 | 59.22/59.21 | 2.00/2.00 | 1.00/1.00 | 32577.12/32201.95 |
| 20 | 7.42/7.41 | 59.22/59.21 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |
| 21 | 7.41/7.41 | 59.23/59.21 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |
| 22 | 7.41/7.41 | 59.23/59.21 | 2.00/2.00 | 1.00/1.00 | 32577.12/32232.88 |

## Small-payload encode

Each cell is a per-call encode of the given size with checksums off; x is our time over zstd's. Sizes are 1 KiB, 4 KiB, 64 KiB and 1024 KiB for json and text at levels 1, 3 and 9, run with `small --shape json,text --level 1,3,9`. The `text` cells read on the regenerated corpus. Every cell improves against the 2026-12-09 pass, the largest moves at level 9 text 1K and 4K (-24 and -29 percent x).

| cell | x | ±MAD | range | n |
|---|---:|---:|---|---:|
| json-1K l1 | 0.967 | 0.002 | 0.846..0.979 | 43 |
| json-4K l1 | 1.196 | 0.002 | 1.138..1.348 | 68 |
| json-64K l1 | 1.303 | 0.017 | 1.198..1.373 | 100 |
| json-1024K l1 | 1.109 | 0.001 | 1.097..1.119 | 95 |
| text-1K l1 | 1.444 | 0.002 | 1.415..1.457 | 25 |
| text-4K l1 | 1.391 | 0.001 | 1.366..1.403 | 39 |
| text-64K l1 | 1.703 | 0.015 | 1.621..1.749 | 52 |
| text-1024K l1 | 1.263 | 0.001 | 1.233..1.369 | 52 |
| json-1K l3 | 1.065 | 0.001 | 1.057..1.071 | 36 |
| json-4K l3 | 0.987 | 0.001 | 0.968..0.994 | 71 |
| json-64K l3 | 0.985 | 0.014 | 0.959..1.045 | 99 |
| json-1024K l3 | 0.895 | 0.005 | 0.751..0.909 | 71 |
| text-1K l3 | 1.147 | 0.001 | 1.137..1.152 | 27 |
| text-4K l3 | 0.969 | 0.001 | 0.936..1.006 | 43 |
| text-64K l3 | 1.010 | 0.010 | 0.951..1.071 | 63 |
| text-1024K l3 | 0.902 | 0.002 | 0.868..0.946 | 49 |
| json-1K l9 | 0.955 | 0.001 | 0.950..0.961 | 18 |
| json-4K l9 | 0.852 | 0.001 | 0.850..0.854 | 21 |
| json-64K l9 | 0.618 | 0.001 | 0.615..0.620 | 14 |
| json-1024K l9 | 0.952 | 0.009 | 0.940..1.022 | 17 |
| text-1K l9 | 1.352 | 0.001 | 1.350..1.353 | 10 |
| text-4K l9 | 1.181 | 0.019 | 1.111..1.209 | 13 |
| text-64K l9 | 2.108 | 0.006 | 2.099..2.118 | 5 |
| text-1024K l9 | 1.072 | 0.009 | 1.041..1.110 | 12 |


## R140 harness coverage (2026-12-12)

This section records the two coverage gaps the R139 target list left open, measured once with the new flags on the tree at `a5510741` plus their landing. The corpus is generated fresh in that worktree, so the fingerprint is `45f1234366c3844d` and the `text` cells read on that corpus. Machine: same AMD Eng Sample 100-000000870-32_Y (32 visible threads, AVX-512, BMI2), rustc 1.102.0-nightly (3839a756d 2026-12-08), release profile, one `target/release/zstdx-bench` at a time under `flock -x /tmp/myflock.lock`. `x` is our time over the reference, `Δ%` is `zstdx_bytes / zstd_bytes - 1`, reference libzstd 1.6.0 through zstd crate binding 10600 at the same numeric level.

### Off-tier size rows

`ratio --ladder` walks 220 cells, the 120 tier cells plus off-tier rows 16, 18 and 20-22 across five shapes and four modes. The tier block keeps its recorded form and reads `+4.04%` at this corpus; the appended block reports apart from it. The flag costs 162 s on top of the 61 s tier sweep. The appended rows carry almost no movement: rows 18 to 22 sit at `+0.22` to `+0.23` percent, and only row 16 moves, at `+3.17` overall and `+5.75` in bulk-mt. Row 16's total comes from `text` at `+12.78` over its four cells. No appended cell reads sparser than parity: the widest is `text.l16.stream-st` at `-0.00`.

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

`matrix --mode enc-mt --mt-grid` ran the nine selected payloads (five corpus shapes plus jsonreal, textreal, `--file bench/big/dll32.raw` and `--file bench/big/dll100.raw`) over all six tiers at one worker count per run. The grid is 54 cells per run and costs 523 s at `--mt-workers 4` and 773 s at 8, where the nine-cell default part takes 14 and 13 s. Byte geo-mean Δ reads `-10.29` at w4 and `-10.27` at w8. Per payload w4/w8: json -6.52/-6.48, text -14.89/-14.86, skewed -2.76/-2.75, random +0.00/+0.00, zeros -2.93/-2.93, jsonreal -3.05/-2.97, textreal +0.23/+0.25, dll32 -32.14/-32.14, dll100 -24.04/-23.98. Per tier w4/w8: fastest -19.72/-19.63, fast -9.56/-9.56, balanced -12.68/-12.68, best -12.28/-12.28, opt -3.01/-2.97, ultra -3.39/-3.38.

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
| jsonreal | balanced | 3,163,414 | 2,853,955 | -9.78 | 0.898 | 2,853,955 | -9.78 | 0.709 | 6 | 3 |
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

The grid puts the worst bulk-MT cells on payloads the default never walked: `dll32.best` x5.49 at w4 and 5.43 at w8, `dll100.best` 2.37 and 2.39, `dll32.balanced` 1.53 and 1.45, `dll100.balanced` 1.79 and 1.69, and `jsonreal.best` 1.68 and 1.64. `dll32.best` runs at 11 MiB/s against the reference's 61, and the deep rows keep two or three round pairs, so read them as one-pair readings. The other end holds the byte win, `dll32.fastest` at -66.96 percent of the reference's size and `dll32.fast` at -38.04, at x1.60 and 1.21. The real JSON tier rows keep the bulk-st grid's shape: `jsonreal.fastest` x1.23 at -0.74 percent and `jsonreal.fast` x0.59 at -1.18.
