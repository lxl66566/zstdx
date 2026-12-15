# R139 Encode Targets (2026-12-11)

This page holds the fresh encode grid measured at R138's close, on `main` at e390658f, and turns it into R139's target list. The four R138 landings moved the far screen, the open frame grid and the strip caps, so the grid is re-measured instead of inherited from the R137 gate.

The comparison target is libzstd 1.6.0 with `zstdmt` through the zstd crate's binding 10600. Every cell pairs both sides at the same numeric level: fastest/fast/balanced/best/opt/ultra against libzstd 1, 3, 9, 13, 17 and 19. The machine is the AMD Eng Sample 100-000000870-32_Y (16 cores, 32 visible threads, AVX-512, BMI2) with rustc 1.102.0-nightly (3839a756d 2026-12-08), release profile, one heavy process at a time under `/tmp/myflock.lock`. The corpus fingerprint is `5707501d12bb9ec7`, the same as the R137 gate's.

## Grid and how to read it

Six modes cover the two axes the round's targets live on:

| mode | harness invocation | jobs |
|---|---|---|
| `bulk-st` | `matrix --mode enc-st --parallel 1` | single-threaded one-shot |
| `bulk-mt4`, `bulk-mt8` | `matrix --mode enc-mt --workers {4,8} --mt-workers {4,8}` | per-call pool at the given count |
| `stream-st` | `matrix --mode enc-stream --no-mt --parallel 1` | single-threaded Read pump |
| `stream-mt4`, `stream-mt8` | `matrix --mode enc-stream --mt-workers {4,8}` | streaming MT at the given count |

Shapes are the seven corpus shapes plus `dll32` and `dll100` through `--file`. `x` is our time divided by the reference time, so `x > 1` means zstdx is slower. `Δ%` is `zstdx_bytes / zstd_bytes - 1`, so positive means zstdx is larger. The `drop` column marks `S` (slower than libzstd), `B` (more than 2 percent larger) and `~` (per-round ratio range wider than 10 percent of x).

The harness's `matrix --mode enc-mt` fixed section walks `json`, `text` and `skewed` at fastest/fast/balanced only, and it has no per-shape full-tier A/B, so nine `bulk-mt` cells are the harness's own coverage. `ratio --mt-workers 4` supplies the deterministic four-mode byte grid for all seven corpus shapes (120 cells), and its summary is the one recorded gate-comparable number: **+4.03 percent geo-mean, bulk-st +2.24, bulk-mt +5.86, stream-st +2.21, stream-mt +5.87, worst `text.opt.bulk-st` -0.68, best `text.balanced.stream-mt` +60.05**. The real axis reads +1.52 percent over 48 cells, jsonreal +3.07 and textreal -0.01.

Mode geo-mean byte deltas over the measured grid: bulk-st -8.66, bulk-mt4 -8.64, bulk-mt8 -8.60, stream-st -8.69, stream-mt4 -10.28, stream-mt8 -9.77. Per shape: json -6.75, text -9.31, skewed -2.76, random 0.00, zeros -2.08, jsonreal -2.84, textreal +0.11, dll32 -31.95, dll100 -23.90.

#### bulk-st

| shape | tier | zstdx B | zstd B | Δ% | zstdx MiB/s | zstd MiB/s | x | ±mad | [min..max] | n | drop |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|---:|---|
| json | fastest | 5,232,221 | 5,495,185 | -4.79 | 677 | 827 | 1.221 | 0.001 | 1.208..1.225 | 11 | S |
| json | fast | 6,336,103 | 6,339,220 | -0.05 | 438 | 464 | 1.059 | 0.002 | 1.050..1.072 | 7 | S |
| json | balanced | 4,661,008 | 5,639,335 | -17.35 | 153 | 119 | 0.779 | 0.005 | 0.774..0.792 | 3 |  |
| json | best | 4,635,395 | 5,500,580 | -15.73 | 81 | 36 | 0.442 | 0.005 | 0.429..0.447 | 3 |  |
| json | opt | 4,487,001 | 4,481,382 | +0.13 | 8 | 7 | 0.818 | 0.000 | 0.818..0.818 | 2 |  |
| json | ultra | 4,519,442 | 4,522,548 | -0.07 | 3 | 3 | 0.938 | 0.008 | 0.930..0.946 | 2 |  |
| text | fastest | 9,329,932 | 9,549,366 | -2.30 | 341 | 493 | 1.448 | 0.002 | 1.444..1.453 | 6 | S |
| text | fast | 8,379,687 | 8,389,670 | -0.12 | 331 | 347 | 1.044 | 0.007 | 1.036..1.056 | 6 | S |
| text | balanced | 642,448 | 640,329 | +0.33 | 814 | 742 | 0.915 | 0.017 | 0.851..0.955 | 12 | ~ |
| text | best | 620,501 | 619,408 | +0.18 | 186 | 207 | 1.123 | 0.009 | 1.113..1.142 | 3 | S |
| text | opt | 575,765 | 571,863 | +0.68 | 119 | 95 | 0.804 | 0.001 | 0.786..0.805 | 3 |  |
| text | ultra | 566,477 | 566,688 | -0.04 | 74 | 61 | 0.826 | 0.002 | 0.825..0.844 | 3 |  |
| skewed | fastest | 16,782,185 | 16,782,141 | +0.00 | 2693 | 1230 | 0.456 | 0.001 | 0.453..0.462 | 20 |  |
| skewed | fast | 17,467,510 | 17,471,754 | -0.02 | 198 | 217 | 1.093 | 0.001 | 1.092..1.098 | 4 | S |
| skewed | balanced | 16,782,193 | 18,263,376 | -8.11 | 1710 | 73 | 0.043 | 0.002 | 0.039..0.044 | 3 | ~ |
| skewed | best | 16,786,735 | 18,210,558 | -7.82 | 544 | 14 | 0.025 | 0.001 | 0.025..0.026 | 3 |  |
| skewed | opt | 16,782,193 | 16,802,359 | -0.12 | 1839 | 3 | 0.002 | 0.000 | 0.002..0.002 | 2 |  |
| skewed | ultra | 16,782,193 | 16,807,639 | -0.15 | 1856 | 2 | 0.001 | 0.000 | 0.001..0.001 | 2 |  |
| random | fastest | 33,555,206 | 33,555,210 | -0.00 | 2185 | 2056 | 0.941 | 0.006 | 0.914..0.967 | 33 |  |
| random | fast | 33,555,206 | 33,555,210 | -0.00 | 2263 | 1998 | 0.883 | 0.017 | 0.817..0.910 | 32 | ~ |
| random | balanced | 33,555,206 | 33,555,210 | -0.00 | 2265 | 1541 | 0.672 | 0.011 | 0.607..0.717 | 24 | ~ |
| random | best | 33,555,206 | 33,555,210 | -0.00 | 2234 | 240 | 0.107 | 0.006 | 0.099..0.114 | 4 | ~ |
| random | opt | 33,555,206 | 33,555,210 | -0.00 | 2286 | 12 | 0.005 | 0.000 | 0.004..0.005 | 3 | ~ |
| random | ultra | 33,555,206 | 33,555,210 | -0.00 | 2269 | 7 | 0.003 | 0.000 | 0.003..0.003 | 3 |  |
| zeros | fastest | 1,030 | 1,043 | -1.25 | 48355 | 10005 | 0.207 | 0.002 | 0.201..0.247 | 157 | ~ |
| zeros | fast | 1,030 | 1,043 | -1.25 | 48294 | 8569 | 0.178 | 0.001 | 0.173..0.231 | 134 | ~ |
| zeros | balanced | 1,030 | 1,042 | -1.15 | 31694 | 1749 | 0.055 | 0.001 | 0.053..0.073 | 30 | ~ |
| zeros | best | 1,030 | 1,043 | -1.25 | 34385 | 643 | 0.019 | 0.000 | 0.018..0.021 | 34 | ~ |
| zeros | opt | 1,030 | 1,042 | -1.15 | 26079 | 838 | 0.032 | 0.000 | 0.029..0.037 | 26 | ~ |
| zeros | ultra | 1,030 | 1,042 | -1.15 | 26956 | 605 | 0.022 | 0.001 | 0.022..0.024 | 26 |  |
| jsonreal | fastest | 4,224,162 | 4,253,671 | -0.69 | 909 | 1121 | 1.233 | 0.002 | 1.229..1.238 | 15 | S |
| jsonreal | fast | 3,684,504 | 3,691,265 | -0.18 | 727 | 853 | 1.169 | 0.002 | 1.155..1.192 | 12 | S |
| jsonreal | balanced | 2,829,985 | 3,139,622 | -9.86 | 219 | 221 | 1.009 | 0.012 | 0.994..1.021 | 4 | S |
| jsonreal | best | 2,865,174 | 3,105,113 | -7.73 | 46 | 45 | 0.978 | 0.002 | 0.976..1.002 | 3 |  |
| jsonreal | opt | 2,758,683 | 2,751,723 | +0.25 | 17 | 14 | 0.851 | 0.001 | 0.850..0.853 | 2 |  |
| jsonreal | ultra | 2,631,253 | 2,630,370 | +0.03 | 9 | 7 | 0.792 | 0.002 | 0.790..0.793 | 2 |  |
| textreal | fastest | 13,561,072 | 13,687,841 | -0.93 | 293 | 447 | 1.525 | 0.001 | 1.524..1.533 | 5 | S |
| textreal | fast | 11,896,929 | 11,895,743 | +0.01 | 242 | 260 | 1.074 | 0.001 | 1.072..1.075 | 4 | S |
| textreal | balanced | 10,388,175 | 10,442,826 | -0.52 | 62 | 75 | 1.213 | 0.000 | 1.212..1.226 | 3 | S |
| textreal | best | 10,031,681 | 10,076,215 | -0.44 | 12 | 15 | 1.291 | 0.003 | 1.287..1.294 | 2 | S |
| textreal | opt | 9,410,389 | 9,341,776 | +0.73 | 6 | 5 | 0.845 | 0.004 | 0.841..0.850 | 2 |  |
| textreal | ultra | 9,111,221 | 9,111,253 | -0.00 | 4 | 3 | 0.974 | 0.006 | 0.968..0.981 | 2 |  |
| dll32 | fastest | 5,433,937 | 16,658,801 | -67.38 | 800 | 499 | 0.623 | 0.006 | 0.608..0.637 | 8 |  |
| dll32 | fast | 4,628,137 | 7,007,316 | -33.95 | 600 | 579 | 0.964 | 0.002 | 0.958..0.971 | 10 |  |
| dll32 | balanced | 4,215,557 | 5,272,749 | -20.05 | 223 | 203 | 0.909 | 0.001 | 0.908..0.914 | 4 |  |
| dll32 | best | 4,229,955 | 5,225,897 | -19.06 | 63 | 52 | 0.820 | 0.008 | 0.812..0.846 | 3 |  |
| dll32 | opt | 3,888,298 | 4,606,810 | -15.60 | 29 | 23 | 0.783 | 0.004 | 0.777..0.787 | 3 |  |
| dll32 | ultra | 3,740,023 | 4,436,214 | -15.69 | 18 | 15 | 0.852 | 0.007 | 0.843..0.859 | 3 |  |
| dll100 | fastest | 24,066,444 | 47,922,691 | -49.78 | 565 | 519 | 0.923 | 0.005 | 0.917..0.948 | 3 |  |
| dll100 | fast | 21,047,602 | 30,874,173 | -31.83 | 446 | 424 | 0.950 | 0.001 | 0.939..0.950 | 3 |  |
| dll100 | balanced | 19,570,844 | 22,701,602 | -13.79 | 153 | 149 | 0.968 | 0.000 | 0.968..0.969 | 3 |  |
| dll100 | best | 19,565,854 | 22,456,971 | -12.87 | 35 | 38 | 1.076 | 0.011 | 1.065..1.086 | 2 | S |
| dll100 | opt | 17,398,450 | 20,729,963 | -16.07 | 16 | 14 | 0.870 | 0.010 | 0.860..0.881 | 2 |  |
| dll100 | ultra | 16,584,145 | 19,875,939 | -16.56 | 10 | 9 | 0.937 | 0.003 | 0.934..0.940 | 2 |  |

#### bulk-mt4

| shape | tier | zstdx B | zstd B | Δ% | zstdx MiB/s | zstd MiB/s | x | ±mad | [min..max] | n | drop |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|---:|---|
| json | fastest | 5,243,285 | 5,488,123 | -4.46 | 2274 | 2744 | 1.207 | 0.037 | 1.107..1.343 | 36 | S~ |
| json | fast | 6,333,599 | 6,324,938 | +0.14 | 1469 | 947 | 0.653 | 0.013 | 0.612..0.693 | 15 | ~ |
| json | balanced | 4,662,684 | 5,636,753 | -17.28 | 332 | 202 | 0.611 | 0.005 | 0.599..0.617 | 4 |  |
| text | fastest | 9,339,833 | 9,559,632 | -2.30 | 1238 | 1737 | 1.411 | 0.029 | 1.308..1.483 | 20 | S~ |
| text | fast | 8,382,447 | 8,398,972 | -0.20 | 1110 | 814 | 0.729 | 0.010 | 0.693..0.773 | 13 | ~ |
| text | balanced | 642,473 | 1,028,240 | -37.52 | 646 | 659 | 1.014 | 0.024 | 0.947..1.080 | 11 | S~ |
| skewed | fastest | 16,782,609 | 16,782,365 | +0.00 | 3779 | 3118 | 0.826 | 0.030 | 0.755..0.948 | 49 | ~ |
| skewed | fast | 17,472,897 | 17,470,648 | +0.01 | 686 | 603 | 0.881 | 0.012 | 0.852..0.894 | 10 |  |
| skewed | balanced | 16,785,658 | 18,258,359 | -8.07 | 713 | 119 | 0.167 | 0.023 | 0.132..0.190 | 3 | ~ |

#### bulk-mt8

| shape | tier | zstdx B | zstd B | Δ% | zstdx MiB/s | zstd MiB/s | x | ±mad | [min..max] | n | drop |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|---:|---|
| json | fastest | 5,256,354 | 5,488,123 | -4.22 | 3750 | 3906 | 1.067 | 0.071 | 0.861..1.379 | 58 | S~ |
| json | fast | 6,331,119 | 6,324,938 | +0.10 | 2309 | 971 | 0.420 | 0.017 | 0.395..0.466 | 16 | ~ |
| json | balanced | 4,664,200 | 5,636,753 | -17.25 | 415 | 195 | 0.474 | 0.004 | 0.448..0.481 | 4 |  |
| text | fastest | 9,350,877 | 9,559,632 | -2.18 | 2108 | 2565 | 1.214 | 0.050 | 0.987..1.404 | 33 | S~ |
| text | fast | 8,387,042 | 8,398,972 | -0.14 | 1871 | 821 | 0.437 | 0.015 | 0.415..0.465 | 13 | ~ |
| text | balanced | 642,473 | 1,028,240 | -37.52 | 631 | 664 | 1.056 | 0.014 | 1.006..1.121 | 10 | S~ |
| skewed | fastest | 16,783,041 | 16,782,365 | +0.00 | 3851 | 3084 | 0.799 | 0.025 | 0.739..0.898 | 48 | ~ |
| skewed | fast | 17,479,079 | 17,470,648 | +0.05 | 1141 | 602 | 0.523 | 0.018 | 0.495..0.644 | 10 | ~ |
| skewed | balanced | 16,785,658 | 18,258,359 | -8.07 | 750 | 116 | 0.155 | 0.004 | 0.151..0.187 | 3 | ~ |

#### stream-st

| shape | tier | zstdx B | zstd B | Δ% | zstdx MiB/s | zstd MiB/s | x | ±mad | [min..max] | n | drop |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|---:|---|
| json | fastest | 5,232,182 | 5,495,184 | -4.79 | 662 | 710 | 1.074 | 0.002 | 1.041..1.081 | 11 | S |
| json | fast | 6,336,103 | 6,389,264 | -0.83 | 459 | 438 | 0.955 | 0.002 | 0.939..0.958 | 7 |  |
| json | balanced | 4,661,008 | 5,639,351 | -17.35 | 156 | 102 | 0.651 | 0.005 | 0.616..0.656 | 3 |  |
| json | best | 4,635,395 | 5,500,578 | -15.73 | 81 | 35 | 0.430 | 0.007 | 0.420..0.438 | 3 |  |
| json | opt | 4,487,001 | 4,482,274 | +0.11 | 8 | 7 | 0.838 | 0.053 | 0.785..0.891 | 2 | ~ |
| json | ultra | 4,519,442 | 4,524,530 | -0.11 | 3 | 3 | 0.913 | 0.028 | 0.885..0.941 | 2 |  |
| text | fastest | 9,338,731 | 9,549,492 | -2.21 | 343 | 469 | 1.367 | 0.002 | 1.365..1.382 | 6 | S |
| text | fast | 8,379,690 | 8,457,129 | -0.92 | 339 | 331 | 0.977 | 0.002 | 0.975..1.004 | 6 |  |
| text | balanced | 642,451 | 640,352 | +0.33 | 805 | 772 | 0.959 | 0.003 | 0.951..1.024 | 13 |  |
| text | best | 620,504 | 619,322 | +0.19 | 183 | 210 | 1.163 | 0.003 | 0.967..1.166 | 3 | S~ |
| text | opt | 575,768 | 571,868 | +0.68 | 120 | 94 | 0.785 | 0.000 | 0.785..0.829 | 3 |  |
| text | ultra | 566,480 | 566,693 | -0.04 | 72 | 60 | 0.834 | 0.006 | 0.824..0.840 | 3 |  |
| skewed | fastest | 16,782,160 | 16,782,140 | +0.00 | 3500 | 1401 | 0.400 | 0.003 | 0.393..0.423 | 22 |  |
| skewed | fast | 17,467,513 | 17,471,753 | -0.02 | 203 | 188 | 0.917 | 0.008 | 0.909..0.928 | 3 |  |
| skewed | balanced | 16,782,196 | 18,263,380 | -8.11 | 1677 | 63 | 0.038 | 0.001 | 0.037..0.046 | 3 | ~ |
| skewed | best | 16,786,738 | 18,210,568 | -7.82 | 552 | 12 | 0.023 | 0.001 | 0.021..0.024 | 3 | ~ |
| skewed | opt | 16,782,196 | 16,802,357 | -0.12 | 1674 | 3 | 0.002 | 0.000 | 0.001..0.002 | 2 | ~ |
| skewed | ultra | 16,782,196 | 16,807,649 | -0.15 | 1646 | 2 | 0.001 | 0.000 | 0.001..0.001 | 2 |  |
| random | fastest | 33,555,209 | 33,555,209 | +0.00 | 4758 | 4194 | 0.884 | 0.008 | 0.867..1.055 | 66 | ~ |
| random | fast | 33,555,209 | 33,555,209 | +0.00 | 4541 | 3557 | 0.783 | 0.004 | 0.757..0.846 | 56 | ~ |
| random | balanced | 33,555,209 | 33,555,209 | +0.00 | 1285 | 1916 | 1.509 | 0.063 | 1.181..1.630 | 20 | S~ |
| random | best | 33,555,209 | 33,555,209 | +0.00 | 4499 | 266 | 0.059 | 0.000 | 0.057..0.061 | 5 |  |
| random | opt | 33,555,209 | 33,555,209 | +0.00 | 4374 | 11 | 0.002 | 0.000 | 0.002..0.006 | 3 | ~ |
| random | ultra | 33,555,209 | 33,555,209 | +0.00 | 4469 | 7 | 0.002 | 0.000 | 0.002..0.004 | 3 | ~ |
| zeros | fastest | 1,033 | 1,042 | -0.86 | 11476 | 6552 | 0.570 | 0.009 | 0.545..0.610 | 102 | ~ |
| zeros | fast | 1,033 | 1,042 | -0.86 | 10833 | 5921 | 0.546 | 0.006 | 0.508..0.676 | 92 | ~ |
| zeros | balanced | 1,033 | 1,041 | -0.77 | 6168 | 1697 | 0.275 | 0.002 | 0.263..0.284 | 27 |  |
| zeros | best | 1,033 | 1,042 | -0.86 | 8890 | 685 | 0.077 | 0.000 | 0.077..0.078 | 11 |  |
| zeros | opt | 1,033 | 1,041 | -0.77 | 7667 | 738 | 0.096 | 0.001 | 0.093..0.100 | 12 |  |
| zeros | ultra | 1,033 | 1,041 | -0.77 | 7758 | 556 | 0.072 | 0.001 | 0.070..0.074 | 9 |  |
| jsonreal | fastest | 4,303,648 | 4,254,361 | +1.16 | 887 | 1023 | 1.153 | 0.002 | 1.150..1.163 | 14 | S |
| jsonreal | fast | 3,684,507 | 3,698,550 | -0.38 | 740 | 743 | 1.003 | 0.002 | 0.993..1.031 | 12 | S |
| jsonreal | balanced | 2,829,988 | 3,141,701 | -9.92 | 223 | 201 | 0.896 | 0.004 | 0.892..0.919 | 4 |  |
| jsonreal | best | 2,865,177 | 3,106,348 | -7.76 | 43 | 48 | 1.109 | 0.013 | 1.086..1.122 | 3 | S |
| jsonreal | opt | 2,758,686 | 2,753,306 | +0.20 | 17 | 14 | 0.821 | 0.013 | 0.808..0.833 | 2 |  |
| jsonreal | ultra | 2,631,256 | 2,632,504 | -0.05 | 9 | 7 | 0.763 | 0.001 | 0.762..0.764 | 2 |  |
| textreal | fastest | 13,565,062 | 13,688,287 | -0.90 | 301 | 426 | 1.414 | 0.003 | 1.411..1.420 | 5 | S |
| textreal | fast | 11,896,932 | 11,945,274 | -0.40 | 248 | 249 | 1.005 | 0.002 | 0.989..1.008 | 4 | S |
| textreal | balanced | 10,388,178 | 10,445,453 | -0.55 | 62 | 65 | 1.048 | 0.010 | 1.038..1.065 | 3 | S |
| textreal | best | 10,031,684 | 10,078,955 | -0.47 | 12 | 14 | 1.212 | 0.010 | 1.202..1.222 | 2 | S |
| textreal | opt | 9,410,392 | 9,342,835 | +0.72 | 6 | 5 | 0.785 | 0.005 | 0.781..0.790 | 2 |  |
| textreal | ultra | 9,111,224 | 9,112,317 | -0.01 | 4 | 3 | 0.939 | 0.004 | 0.935..0.943 | 2 |  |
| dll32 | fastest | 5,433,940 | 16,658,498 | -67.38 | 806 | 480 | 0.595 | 0.004 | 0.591..0.604 | 8 |  |
| dll32 | fast | 4,628,140 | 7,094,600 | -34.77 | 627 | 534 | 0.851 | 0.006 | 0.844..0.873 | 9 |  |
| dll32 | balanced | 4,215,570 | 5,324,103 | -20.82 | 188 | 188 | 0.875 | 0.032 | 0.843..1.002 | 3 | ~ |
| dll32 | best | 4,229,878 | 5,268,385 | -19.71 | 59 | 52 | 0.853 | 0.010 | 0.843..0.895 | 3 |  |
| dll32 | opt | 3,888,249 | 4,612,639 | -15.70 | 29 | 22 | 0.747 | 0.001 | 0.746..0.768 | 3 |  |
| dll32 | ultra | 3,740,026 | 4,442,960 | -15.82 | 17 | 15 | 0.840 | 0.008 | 0.833..0.848 | 2 |  |
| dll100 | fastest | 24,066,447 | 47,915,177 | -49.77 | 547 | 497 | 0.891 | 0.010 | 0.881..0.908 | 3 |  |
| dll100 | fast | 21,047,605 | 30,594,727 | -31.21 | 444 | 388 | 0.875 | 0.000 | 0.875..0.908 | 3 |  |
| dll100 | balanced | 19,570,847 | 22,832,690 | -14.29 | 151 | 134 | 0.896 | 0.009 | 0.887..0.949 | 3 |  |
| dll100 | best | 19,565,857 | 22,575,243 | -13.33 | 35 | 37 | 1.064 | 0.006 | 1.058..1.070 | 2 | S |
| dll100 | opt | 17,398,453 | 20,746,472 | -16.14 | 16 | 13 | 0.820 | 0.005 | 0.815..0.824 | 2 |  |
| dll100 | ultra | 16,584,148 | 19,889,926 | -16.62 | 9 | 9 | 0.903 | 0.018 | 0.885..0.921 | 2 |  |

#### stream-mt4

| shape | tier | zstdx B | zstd B | Δ% | zstdx MiB/s | zstd MiB/s | x | ±mad | [min..max] | n | drop |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|---:|---|
| json | fastest | 5,256,793 | 5,488,119 | -4.22 | 2368 | 1961 | 0.830 | 0.043 | 0.702..0.921 | 31 | ~ |
| json | fast | 6,332,648 | 6,324,934 | +0.12 | 1513 | 401 | 0.263 | 0.004 | 0.259..0.274 | 7 |  |
| json | balanced | 4,664,649 | 5,636,749 | -17.25 | 309 | 113 | 0.359 | 0.004 | 0.356..0.370 | 3 |  |
| json | best | 4,635,560 | 5,498,839 | -15.70 | 233 | 50 | 0.217 | 0.008 | 0.206..0.225 | 3 |  |
| json | opt | 4,481,527 | 4,481,375 | +0.00 | 20 | 7 | 0.332 | 0.002 | 0.330..0.333 | 2 |  |
| json | ultra | 4,524,053 | 4,522,542 | +0.03 | 8 | 3 | 0.383 | 0.005 | 0.378..0.388 | 2 |  |
| text | fastest | 9,358,474 | 9,559,631 | -2.10 | 1335 | 1104 | 0.829 | 0.020 | 0.792..1.196 | 19 | ~ |
| text | fast | 8,384,808 | 8,398,971 | -0.17 | 1167 | 311 | 0.266 | 0.005 | 0.260..0.271 | 5 |  |
| text | balanced | 642,457 | 1,028,239 | -37.52 | 669 | 506 | 0.778 | 0.163 | 0.609..1.007 | 8 | ~ |
| text | best | 620,725 | 991,671 | -37.41 | 163 | 164 | 1.005 | 0.037 | 0.968..1.045 | 3 | S |
| text | opt | 575,806 | 571,904 | +0.68 | 102 | 91 | 0.883 | 0.041 | 0.842..0.928 | 3 |  |
| text | ultra | 566,502 | 566,729 | -0.04 | 59 | 59 | 1.019 | 0.003 | 0.944..1.023 | 3 | S |
| skewed | fastest | 16,782,887 | 16,782,364 | +0.00 | 4793 | 2053 | 0.422 | 0.039 | 0.352..0.483 | 32 | ~ |
| skewed | fast | 17,475,943 | 17,470,647 | +0.03 | 740 | 211 | 0.285 | 0.004 | 0.279..0.291 | 4 |  |
| skewed | balanced | 16,783,776 | 18,258,358 | -8.08 | 1238 | 116 | 0.095 | 0.035 | 0.056..0.131 | 3 | ~ |
| skewed | best | 16,786,783 | 18,207,354 | -7.80 | 270 | 16 | 0.062 | 0.001 | 0.059..0.064 | 3 |  |
| skewed | opt | 16,782,235 | 16,802,358 | -0.12 | 1740 | 3 | 0.002 | 0.001 | 0.001..0.002 | 2 | ~ |
| skewed | ultra | 16,782,235 | 16,807,638 | -0.15 | 1716 | 2 | 0.001 | 0.000 | 0.001..0.001 | 2 |  |
| random | fastest | 33,555,206 | 33,555,209 | -0.00 | 3314 | 2697 | 0.809 | 0.023 | 0.752..0.910 | 43 | ~ |
| random | fast | 33,555,206 | 33,555,209 | -0.00 | 3150 | 1360 | 0.430 | 0.015 | 0.403..0.481 | 22 | ~ |
| random | balanced | 33,555,206 | 33,555,209 | -0.00 | 1202 | 1054 | 0.881 | 0.021 | 0.717..0.960 | 17 | ~ |
| random | best | 33,555,206 | 33,555,209 | -0.00 | 2228 | 183 | 0.082 | 0.002 | 0.080..0.152 | 3 | ~ |
| random | opt | 33,555,209 | 33,555,209 | +0.00 | 2285 | 12 | 0.005 | 0.001 | 0.005..0.010 | 3 | ~ |
| random | ultra | 33,555,209 | 33,555,209 | +0.00 | 1560 | 7 | 0.005 | 0.001 | 0.003..0.006 | 2 | ~ |
| zeros | fastest | 1,030 | 1,147 | -10.20 | 9897 | 3788 | 0.385 | 0.023 | 0.315..0.557 | 60 | ~ |
| zeros | fast | 1,030 | 1,063 | -3.10 | 7450 | 1529 | 0.209 | 0.013 | 0.188..0.279 | 25 | ~ |
| zeros | balanced | 1,030 | 1,048 | -1.72 | 7218 | 881 | 0.121 | 0.008 | 0.109..0.156 | 14 | ~ |
| zeros | best | 1,033 | 1,049 | -1.53 | 7942 | 626 | 0.079 | 0.002 | 0.064..0.084 | 10 | ~ |
| zeros | opt | 1,033 | 1,041 | -0.77 | 6473 | 580 | 0.089 | 0.003 | 0.083..0.109 | 10 | ~ |
| zeros | ultra | 1,033 | 1,041 | -0.77 | 6013 | 474 | 0.078 | 0.001 | 0.078..0.088 | 8 | ~ |
| jsonreal | fastest | 4,321,179 | 4,276,812 | +1.04 | 3130 | 2227 | 0.715 | 0.057 | 0.579..0.911 | 35 | ~ |
| jsonreal | fast | 3,667,664 | 3,711,853 | -1.19 | 2130 | 637 | 0.299 | 0.005 | 0.281..0.320 | 10 | ~ |
| jsonreal | balanced | 2,834,051 | 3,163,413 | -10.41 | 330 | 194 | 0.589 | 0.013 | 0.563..0.614 | 4 |  |
| jsonreal | best | 2,868,257 | 3,127,129 | -8.28 | 100 | 72 | 0.720 | 0.004 | 0.713..0.724 | 3 |  |
| jsonreal | opt | 2,803,165 | 2,752,562 | +1.84 | 43 | 14 | 0.325 | 0.003 | 0.319..0.328 | 3 |  |
| jsonreal | ultra | 2,646,721 | 2,630,970 | +0.60 | 20 | 7 | 0.344 | 0.005 | 0.339..0.349 | 2 |  |
| textreal | fastest | 13,577,507 | 13,691,620 | -0.83 | 1086 | 1015 | 0.942 | 0.029 | 0.894..1.218 | 17 | ~ |
| textreal | fast | 11,905,321 | 11,903,904 | +0.01 | 849 | 244 | 0.289 | 0.001 | 0.286..0.291 | 4 |  |
| textreal | balanced | 10,403,981 | 10,452,953 | -0.47 | 150 | 130 | 0.867 | 0.013 | 0.848..0.880 | 3 |  |
| textreal | best | 10,091,109 | 10,089,033 | +0.02 | 24 | 21 | 0.879 | 0.002 | 0.857..0.881 | 3 |  |
| textreal | opt | 9,500,246 | 9,342,973 | +1.68 | 13 | 5 | 0.390 | 0.003 | 0.387..0.393 | 2 |  |
| textreal | ultra | 9,226,090 | 9,112,395 | +1.25 | 8 | 3 | 0.442 | 0.016 | 0.425..0.458 | 2 |  |
| dll32 | fastest | 5,433,772 | 16,659,870 | -67.38 | 1082 | 1243 | 1.156 | 0.108 | 0.976..1.578 | 17 | S~ |
| dll32 | fast | 4,609,903 | 8,371,646 | -44.93 | 977 | 439 | 0.452 | 0.001 | 0.435..0.462 | 7 |  |
| dll32 | balanced | 4,222,488 | 5,317,763 | -20.60 | 272 | 188 | 0.704 | 0.001 | 0.669..0.704 | 3 |  |
| dll32 | best | 4,230,104 | 5,267,683 | -19.70 | 82 | 69 | 0.819 | 0.023 | 0.780..0.842 | 3 |  |
| dll32 | opt | 4,055,136 | 4,607,475 | -11.99 | 51 | 22 | 0.426 | 0.017 | 0.402..0.444 | 3 |  |
| dll32 | ultra | 3,890,151 | 4,437,927 | -12.34 | 29 | 15 | 0.521 | 0.002 | 0.520..0.530 | 3 |  |
| dll100 | fastest | 24,088,252 | 47,941,003 | -49.75 | 951 | 1402 | 1.487 | 0.114 | 1.337..1.601 | 5 | S~ |
| dll100 | fast | 21,043,523 | 32,860,966 | -35.96 | 800 | 471 | 0.610 | 0.027 | 0.583..0.663 | 3 | ~ |
| dll100 | balanced | 19,577,377 | 23,781,496 | -17.68 | 231 | 181 | 0.773 | 0.069 | 0.704..1.037 | 3 | ~ |
| dll100 | best | 19,554,291 | 23,526,330 | -16.88 | 44 | 58 | 1.304 | 0.001 | 1.303..1.366 | 3 | S |
| dll100 | opt | 20,262,397 | 20,734,497 | -2.28 | 35 | 24 | 0.688 | 0.010 | 0.678..0.697 | 2 |  |
| dll100 | ultra | 19,349,968 | 19,875,808 | -2.65 | 20 | 17 | 0.862 | 0.012 | 0.850..0.874 | 2 |  |

#### stream-mt8

| shape | tier | zstdx B | zstd B | Δ% | zstdx MiB/s | zstd MiB/s | x | ±mad | [min..max] | n | drop |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|---:|---|
| json | fastest | 5,270,507 | 5,488,119 | -3.97 | 3490 | 1807 | 0.503 | 0.026 | 0.413..0.633 | 28 | ~ |
| json | fast | 6,331,355 | 6,324,934 | +0.10 | 2126 | 393 | 0.185 | 0.004 | 0.165..0.207 | 7 | ~ |
| json | balanced | 4,666,485 | 5,636,749 | -17.21 | 345 | 112 | 0.320 | 0.027 | 0.293..0.579 | 3 | ~ |
| json | best | 4,635,764 | 5,498,839 | -15.70 | 366 | 50 | 0.136 | 0.000 | 0.136..0.138 | 3 |  |
| json | opt | 4,473,206 | 4,481,375 | -0.18 | 32 | 7 | 0.210 | 0.004 | 0.206..0.214 | 2 |  |
| json | ultra | 4,526,397 | 4,522,542 | +0.09 | 11 | 3 | 0.274 | 0.009 | 0.264..0.283 | 2 |  |
| text | fastest | 9,367,909 | 9,559,631 | -2.01 | 2330 | 1548 | 0.667 | 0.018 | 0.590..0.889 | 25 | ~ |
| text | fast | 8,387,038 | 8,398,971 | -0.14 | 1934 | 307 | 0.157 | 0.002 | 0.155..0.198 | 5 | ~ |
| text | balanced | 642,469 | 1,028,239 | -37.52 | 562 | 418 | 0.748 | 0.029 | 0.717..1.263 | 8 | ~ |
| text | best | 620,728 | 991,671 | -37.41 | 160 | 168 | 1.064 | 0.079 | 0.985..1.210 | 3 | S~ |
| text | opt | 575,856 | 571,904 | +0.69 | 90 | 89 | 0.994 | 0.019 | 0.960..1.013 | 3 |  |
| text | ultra | 566,531 | 566,729 | -0.03 | 59 | 60 | 1.023 | 0.011 | 0.984..1.034 | 3 | S |
| skewed | fastest | 16,783,202 | 16,782,364 | +0.00 | 4636 | 1979 | 0.427 | 0.010 | 0.362..0.475 | 31 | ~ |
| skewed | fast | 17,479,075 | 17,470,647 | +0.05 | 961 | 209 | 0.217 | 0.008 | 0.169..0.233 | 4 | ~ |
| skewed | balanced | 16,785,654 | 18,258,358 | -8.07 | 670 | 72 | 0.106 | 0.000 | 0.106..0.218 | 3 | ~ |
| skewed | best | 16,786,840 | 18,207,354 | -7.80 | 278 | 16 | 0.060 | 0.002 | 0.058..0.063 | 3 |  |
| skewed | opt | 16,782,290 | 16,802,358 | -0.12 | 1495 | 3 | 0.002 | 0.001 | 0.001..0.003 | 2 | ~ |
| skewed | ultra | 16,782,290 | 16,807,638 | -0.15 | 1410 | 2 | 0.001 | 0.000 | 0.001..0.002 | 2 | ~ |
| random | fastest | 33,555,206 | 33,555,209 | -0.00 | 3346 | 2698 | 0.816 | 0.035 | 0.741..0.959 | 43 | ~ |
| random | fast | 33,555,206 | 33,555,209 | -0.00 | 2889 | 1287 | 0.446 | 0.013 | 0.409..0.531 | 20 | ~ |
| random | balanced | 33,555,206 | 33,555,209 | -0.00 | 481 | 984 | 2.036 | 0.112 | 1.847..2.343 | 8 | S~ |
| random | best | 33,555,209 | 33,555,209 | +0.00 | 1911 | 190 | 0.103 | 0.006 | 0.097..0.164 | 3 | ~ |
| random | opt | 33,555,206 | 33,555,209 | -0.00 | 1635 | 11 | 0.007 | 0.000 | 0.007..0.012 | 3 | ~ |
| random | ultra | 33,555,206 | 33,555,209 | -0.00 | 1164 | 7 | 0.006 | 0.002 | 0.004..0.008 | 2 | ~ |
| zeros | fastest | 1,030 | 1,147 | -10.20 | 9899 | 4247 | 0.429 | 0.028 | 0.372..0.636 | 67 | ~ |
| zeros | fast | 1,030 | 1,063 | -3.10 | 6262 | 1534 | 0.246 | 0.023 | 0.205..0.329 | 25 | ~ |
| zeros | balanced | 1,030 | 1,048 | -1.72 | 7059 | 914 | 0.127 | 0.011 | 0.111..0.158 | 15 | ~ |
| zeros | best | 1,030 | 1,049 | -1.81 | 8464 | 631 | 0.075 | 0.004 | 0.062..0.082 | 10 | ~ |
| zeros | opt | 1,030 | 1,041 | -1.06 | 4561 | 599 | 0.130 | 0.008 | 0.111..0.141 | 10 | ~ |
| zeros | ultra | 1,030 | 1,041 | -1.06 | 4646 | 472 | 0.103 | 0.004 | 0.099..0.118 | 8 | ~ |
| jsonreal | fastest | 4,332,623 | 4,276,812 | +1.30 | 4339 | 1998 | 0.471 | 0.021 | 0.375..0.635 | 31 | ~ |
| jsonreal | fast | 3,666,071 | 3,711,853 | -1.23 | 2893 | 618 | 0.210 | 0.013 | 0.188..0.256 | 10 | ~ |
| jsonreal | balanced | 2,835,726 | 3,163,413 | -10.36 | 526 | 192 | 0.365 | 0.006 | 0.351..0.374 | 4 |  |
| jsonreal | best | 2,871,525 | 3,127,129 | -8.17 | 129 | 75 | 0.582 | 0.003 | 0.565..0.585 | 3 |  |
| jsonreal | opt | 2,841,222 | 2,752,562 | +3.22 | 60 | 14 | 0.239 | 0.001 | 0.223..0.239 | 3 | B |
| jsonreal | ultra | 2,661,585 | 2,630,970 | +1.16 | 25 | 7 | 0.266 | 0.001 | 0.265..0.267 | 2 |  |
| textreal | fastest | 13,583,170 | 13,691,620 | -0.79 | 1778 | 1469 | 0.850 | 0.046 | 0.755..1.135 | 24 | ~ |
| textreal | fast | 11,908,167 | 11,903,904 | +0.04 | 1305 | 244 | 0.187 | 0.005 | 0.180..0.216 | 4 | ~ |
| textreal | balanced | 10,411,142 | 10,452,953 | -0.40 | 189 | 133 | 0.706 | 0.001 | 0.694..0.707 | 3 |  |
| textreal | best | 10,091,112 | 10,089,033 | +0.02 | 34 | 21 | 0.615 | 0.004 | 0.612..0.634 | 3 |  |
| textreal | opt | 9,601,091 | 9,342,973 | +2.76 | 19 | 5 | 0.279 | 0.007 | 0.273..0.286 | 2 | B |
| textreal | ultra | 9,319,545 | 9,112,395 | +2.27 | 10 | 3 | 0.343 | 0.002 | 0.341..0.345 | 2 | B |
| dll32 | fastest | 5,433,772 | 16,659,870 | -67.38 | 1107 | 1549 | 1.403 | 0.038 | 1.282..1.657 | 18 | S~ |
| dll32 | fast | 4,609,903 | 8,371,646 | -44.93 | 954 | 430 | 0.449 | 0.010 | 0.439..0.478 | 7 |  |
| dll32 | balanced | 4,228,586 | 5,317,763 | -20.48 | 240 | 233 | 1.029 | 0.254 | 0.768..1.328 | 4 | S~ |
| dll32 | best | 4,230,104 | 5,267,683 | -19.70 | 80 | 69 | 0.860 | 0.008 | 0.852..0.900 | 3 |  |
| dll32 | opt | 4,626,525 | 4,607,475 | +0.41 | 55 | 22 | 0.400 | 0.005 | 0.395..0.407 | 3 |  |
| dll32 | ultra | 4,448,139 | 4,437,927 | +0.23 | 30 | 15 | 0.495 | 0.001 | 0.494..0.505 | 3 |  |
| dll100 | fastest | 24,088,252 | 47,941,003 | -49.75 | 1022 | 1915 | 1.852 | 0.057 | 1.641..2.035 | 6 | S~ |
| dll100 | fast | 21,043,523 | 32,860,966 | -35.96 | 878 | 417 | 0.476 | 0.004 | 0.472..0.518 | 3 |  |
| dll100 | balanced | 19,596,403 | 23,781,496 | -17.60 | 266 | 230 | 0.847 | 0.037 | 0.737..0.884 | 3 | ~ |
| dll100 | best | 19,554,291 | 23,526,330 | -16.88 | 53 | 82 | 1.561 | 0.020 | 1.532..1.581 | 3 | S |
| dll100 | opt | 20,282,928 | 20,734,497 | -2.18 | 53 | 24 | 0.457 | 0.008 | 0.449..0.464 | 2 |  |
| dll100 | ultra | 19,371,298 | 19,875,808 | -2.54 | 29 | 17 | 0.587 | 0.028 | 0.559..0.615 | 2 |  |

## Largest byte deficits

The five cells where zstdx emits the most extra bytes against libzstd. All are stream-MT cells and three clear the 2 percent bar.

| cell | zstdx B | zstd B | Δ% | frame parameter |
|---|---:|---:|---:|---|
| jsonreal.opt.stream-mt8 | 2,841,222 | 2,752,562 | +3.22 | l17 opt tree, ring 22 (4 MiB), chain reach 8 MiB, W26 64 MiB, 4 jobs x 8 MiB at w8 |
| textreal.opt.stream-mt8 | 9,601,091 | 9,342,973 | +2.76 | same row, 4 jobs x 8 MiB at w8 |
| textreal.ultra.stream-mt8 | 9,319,545 | 9,112,395 | +2.27 | l19 opt tree, ring 23 (8 MiB), chain reach 8 MiB, W26, 4 jobs x 8 MiB at w8 |
| jsonreal.opt.stream-mt4 | 2,803,165 | 2,752,562 | +1.84 | l17 opt tree, W26, 4 jobs x 8 MiB at w4 |
| textreal.opt.stream-mt4 | 9,500,246 | 9,342,973 | +1.68 | same row, 4 jobs x 8 MiB at w4 |

The common parameter is the unpledged growing grid's job geometry: the opt and ultra rows' 8 MiB strip floor pins four jobs at both worker counts, so w8 runs four jobs on an eight-worker pool and pays twice the per-job reset and repcode-gate restarts for the same four job heads. The w8 cells are the larger half of every pair. The same cells single-threaded read -0.04 to +0.73 percent, so the deficit follows the MT schedule. Nothing outside this class clears 2 percent: the next cells are jsonreal.fastest.stream-mt8 +1.30 and textreal.ultra.stream-mt4 +1.25.

## Worst wall ratios

The five slowest cells against libzstd, with the second window where it was run. `x` is the first window, the bracket is the second.

| cell | x | window 2 | frame parameter |
|---|---:|---:|---|
| random.balanced.stream-mt8 | 2.036 [1.85..2.34] | 2.042 | l9 chain, plain-lattice store, chain reach 4 MiB, W26, 4 MiB jobs -> 8 jobs at w8 |
| dll100.fastest.stream-mt8 | 1.852 [1.64..2.04] | 1.928 | l1 Fast single-probe, W26 64 MiB armed by the 100 MB length, 12.5 MiB jobs -> 8 jobs at w8 |
| dll100.best.stream-mt8 | 1.561 [1.53..1.58] | 1.630 | l13 BtLazy tree, ring 22, chain reach 8 MiB, 16 MiB jobs -> 7 jobs at w8 |
| textreal.fastest.bulk-st | 1.525 [1.52..1.53] | 1.538 | l1 Fast single-probe, W20 1 MiB, single thread, no job grid |
| random.balanced.stream-st | 1.509 [1.18..1.63] | 1.516 | l9 chain, plain-lattice store, W26, single-threaded Read pump |

Runners-up: dll100.fastest.stream-mt4 1.487 (window 2 1.368), text.fastest.bulk-st 1.448 (1.446), textreal.fastest.stream-st 1.414, dll32.fastest.stream-mt8 1.403, text.fastest.stream-st 1.367 and dll100.best.stream-mt4 1.304.

Two classes carry the list. Raw-block and 100 MB DLL streams lose on the MT streaming schedule, where the same rows are near parity or ahead single-threaded: dll100.fastest reads x0.923 bulk-st but 1.49/1.85 stream-MT, and random.balanced reads x0.672 bulk-st and 0.881 stream-mt4 against 2.04 stream-mt8, so the w8 schedule sets the random cell. The prose Fastest row loses single-threaded: textreal.fastest 1.525 bulk-st and 1.414 stream-st at a byte delta of only -0.93 and -0.90 percent.

## Regressions against the R137 gate

The R137 gate's recorded numbers reproduce exactly. The 120-cell ratio sweep reads +4.03 percent geo-mean at the recorded fingerprint against the gate's +4.03, and the gate's two named cells read the same deltas: `text.opt.bulk-st` -0.68 and `text.balanced.stream-mt` +60.05. No ratio cell moved more than 1 percent.

The gate's open-frame absolute also holds: `textreal.balanced.stream-mt4` reads 10,403,981 B against the gate's post-landing 10,452,232 B, 0.46 percent denser and inside the 1 percent bar, so R138's four landings cost no recorded stream bytes.

The gate's far-screen cost cell holds. `jsonreal.fastest` bulk-st reads x1.233 against the gate's post-landing 1.247 (pre-landing 1.217), 1.1 percent better than the gate's reading, and `dll32.fastest` bulk-st reads x0.623 against 0.652, 4.4 percent better. The prose gain the screen paid for is still present: textreal.fastest 1.525 bulk-st.

## Noise

Every grid cell ran one window. Cells in the rankings and cells whose per-round ratio range exceeded 10 percent of x ran a second window with the same flags. The second-window set is dll100 fastest/balanced/best at w8, dll100 fastest at w4, dll32 fastest at w4 and w8, random balanced ST and MT, text balanced ST and MT, and the two `enc-mt` worker sweeps.

No cell swung more than 10 percent between its two windows. The largest swings are dll100.fastest.stream-mt4 1.487 to 1.368 (8.0 percent), dll100.fastest.stream-mt8 1.852 to 1.928 (4.1), dll100.best.stream-mt8 1.561 to 1.630 (4.4), dll32.fastest.stream-mt4 1.156 to 1.204 (4.2) and json.fastest.bulk-mt8 1.067 to 1.042 (2.4). `enc-st` ran twice end to end and every bulk-st cell reproduces within 5.6 percent, the widest being random.best at x0.107 against 0.113.

96 of 234 cells carry a within-run ratio range wider than 10 percent of x, concentrated in the mt modes: bulk-st 11, bulk-mt4 7, bulk-mt8 8, stream-st 13, stream-mt4 25, stream-mt8 32. The widest are dll32.fastest.stream-mt4 (0.98..1.58, x1.156, n=17), dll32.balanced.stream-mt8 (0.77..1.33, n=3, mad 0.254), text.balanced.stream-mt8 (0.72..1.26, n=8), json.fastest.bulk-mt8 (0.86..1.38, n=58) and random.balanced.stream-mt8 (1.85..2.34, n=8). Deep-tier cells stop at two pairs (n=2 to 4) because a round pair costs seconds, so read those as one-pair readings. The mode's wall rankings above are stable across their windows.

## Reproduce

```bash
target/release/zstdx-bench ratio --mt-workers 4
target/release/zstdx-bench matrix --mode enc-st --parallel 1 --shape json,text,skewed,random,zeros,jsonreal,textreal --file bench/big/dll32.raw --file bench/big/dll100.raw
target/release/zstdx-bench matrix --mode enc-mt --workers 4 --mt-workers 4 --shape json,text,skewed
target/release/zstdx-bench matrix --mode enc-stream --mt-workers 8 --level ultra --shape json,text,skewed,random,zeros,jsonreal,textreal --file bench/big/dll32.raw --file bench/big/dll100.raw
target/release/zstdx-bench matrix --mode enc-stream --no-mt --parallel 1 --level balanced --shape random
```
