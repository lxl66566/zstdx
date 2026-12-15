# Pinned dll payload

`bench/gen_big.sh` now generates the 100 MiB dll payload from `bench/gen_dll_pin.py` by default. The old system-binary concatenation remains available as `bash bench/gen_big.sh legacy`. The default output is `bench/big/dll100.raw` with `bench/big/dll32.raw` as its first 32 MiB, plus the usual `dll100.zst1/3/9/19` variants for decode cells.

The generator is deterministic on any Python 3 platform. It uses integer splitmix64 draws, a fixed 65536-entry literal table, and no system files, clock reads, random devices, floating point, or `hash()` ordering. Its schedule has 72 ELF-sized chunks and 46 unique content groups, matching the chunk sizes and repeat layout of the R151 payload. The first 2,000,000 bytes of the aggregate replay are rotated to the end so the base chunk's low-level density matches the old first ELF chunk. The generator writes the 32 MiB prefix beside the requested output path and prints both SHA-256 digests. Running it twice from different working directories with a cleared environment gives byte-identical files.

## Fingerprints

| payload | bytes | old SHA-256 | pinned SHA-256 |
|---|---:|---|---|
| dll100.raw | 104,857,600 | `8a46490423561ce1c48312ba146f1dc7b7079b2d3527a924c28f32741f29dbed` | `ee6483c7b25dab5dd0515747d338d1f3d61d538405e05406e45c8933bbf2207b` |
| dll32.raw | 33,554,432 | `d90e08cbf8775b394310943086a8ce8be94634d569a65bd005cd4b3d22ebf767` | `21e5a1e3f9a45cdd3215700f5812c254a06e1575c1a51747074f283323408713` |

Cross-round comparisons cite the SHA-256 above. The bench tools also print their `# payload: <name> <bytes>, fingerprint <hex>` FNV line; the SHA-256 identifies the generator output, and the FNV line identifies what a particular run read.

## Profile comparison

Entropy is bits/byte, byte shares are percentages, and `per4k` is the mean count of distinct byte values in 4 KiB windows. `w4`, `w8`, and `w16` are the fractions of positions whose 4-, 8- and 16-byte gram occurred earlier.

| payload | version | entropy | zero % | printable % | high % | per4k | w4 | w8 | w16 |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| dll100 | old | 6.3027 | 21.4195 | 34.0566 | 29.9260 | 199.4 | 0.90529 | 0.72084 | 0.56257 |
| dll100 | pinned | 6.2621 | 21.8514 | 33.6336 | 29.8697 | 232.5 | 0.87139 | 0.66935 | 0.56430 |
| dll32 | old | 6.2268 | 22.4604 | 32.9069 | 32.2931 | 200.4 | 0.92460 | 0.78975 | 0.69468 |
| dll32 | pinned | 6.2405 | 22.1164 | 33.4832 | 29.6880 | 232.0 | 0.88988 | 0.75722 | 0.68093 |

The repeat-width and distance distributions keep the same shape. Pinned `dll100` concentrates 15.3 percent of its 4-gram repeats at 1–4 MiB against 12.8 percent in the old payload, with 1.80 percent beyond 16 MiB against 1.75 percent old. Pinned `dll32` has 18.3 percent at 1–4 MiB and 3.50 percent at 4–16 MiB. The per-4 KiB distinct count is higher because the replay literal stream lacks the code page's uneven local byte skew; this is recorded as a residual profile difference.

## Compression ratios at levels 1, 3, 6, 9, 13 and 19

Ratios are raw bytes divided by compressed bytes. `libzstd` is the zstd 1.5.7 CLI; `zstdx` is `zstdx-bench emitframe --workers 1`. Old values are from the R151 baseline payloads and pinned values from the files with the SHA-256 above.

| payload | codec | version | L1 | L3 | L6 | L9 | L13 | L19 |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| dll100 | libzstd | old | 2.187 | 3.191 | 3.435 | 4.409 | 4.457 | 5.276 |
| dll100 | libzstd | pinned | 2.188 | 3.190 | 3.472 | 4.625 | 4.651 | 5.622 |
| dll100 | zstdx | old | 4.357 | 4.981 | 3.702 | 5.358 | 5.356 | 6.323 |
| dll100 | zstdx | pinned | 3.309 | 4.435 | 3.628 | 5.286 | 5.356 | 6.181 |
| dll32 | libzstd | old | 2.014 | 4.008 | 4.468 | 6.310 | 6.371 | 7.555 |
| dll32 | libzstd | pinned | 2.181 | 3.912 | 4.257 | 5.850 | 5.889 | 7.247 |
| dll32 | zstdx | old | 6.175 | 7.250 | 5.281 | 7.959 | 7.931 | 8.972 |
| dll32 | zstdx | pinned | 4.719 | 6.315 | 4.720 | 7.452 | 7.479 | 8.559 |

The pinned `dll100` libzstd ladder stays within 6.6 percent of the old ratio at every listed level, and `dll32` stays within 8.3 percent. The zstdx density gap at L1 narrows because the old payload's first chunk repeated more short literals than the pinned replay; levels 9 and above keep the same ordering.

## Reproduce

```bash
# Pinned default: writes dll100.raw, dll32.raw and dll100.zst1/3/9/19.
bash bench/gen_big.sh

# Standalone generator; writes OUT and OUT.32 and prints both digests.
python3 bench/gen_dll_pin.py /path/to/dll100.raw

# Legacy live-system ELF concatenation.
bash bench/gen_big.sh legacy
```
