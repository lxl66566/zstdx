# zstdx-bench

Benchmark and development-tool harness for the `zstdx` crate. Timing A/B runs on the tourbillon bench targets and the wide diagnostics and validation tools live in the subcommands. The crate stays outside the library so development dependencies never leak into it.

This page answers how to run each benchmark, which flags select corpus shapes and levels, and which subcommand gates a given kind of change.

- Build and run with `cargo run --release -p zstdx-bench -- <subcommand> [flags]`. Always use `--release`, because debug builds measure nothing.
- The corpus prerequisite is one run of `bash bench/gen_corpus.sh`. It writes 32 MiB files for five shapes: `json`, `text`, `skewed`, `random` and `zeros`. It also writes `.zst1/3/9` variants, plus `.zst19` for json, text and skewed.
- `bash bench/gen_real.sh` is an optional second script that fetches the two real-world opt-in shapes: `jsonreal`, one pinned hour of GitHub Archive event JSON lines, and `textreal`, the first 32 MiB of the enwik8 Wikipedia XML dump. Downloads are pinned and sha256-verified, and each shape also gets `.zst1/3/9` variants. The shapes join a sweep only through an explicit `--shape jsonreal,textreal`; an empty `--shape` keeps the core five, so recorded sweeps stay comparable. The 2026-11-24 corpus-realism calibration measured on these axes lives in `docs/src/dev/bench/methodology.md`. Since the 2026-11-26 pass the README figures are real-corpus only: the dec-st curated set and the dec-mt section carry optional jsonreal/textreal entries (skipped when the corpus is absent), so an explicit `--shape jsonreal,textreal` or the full five adds their cells.
- Timing subcommands (`matrix`, `small`, `files`) are release/wide diagnostics and share an interleaved A/B harness in `src/common.rs`; lane iteration timing uses the tourbillon targets above. Both sides alternate round by round and the per-round ratio is the primary verdict, which is resistant to clock drift. Each side gets a time budget from `--budget-ms`, default 500 ms, or from the `BENCH_BUDGET_MS` environment variable. A side that is far faster than its counterpart stops at one sixteenth of the budget once the slow side spent the full budget, because every further round costs a full slow-side round for a handful of fast-side samples; this bounds asymmetric cells such as the deep-level random rows, where the libzstd side runs seconds per round. Cells whose warmup round pair already costs 8 times the budget run two pairs instead of the 3-round minimum, so a multi-second round pair no longer pays the full floor three times over.
- `ZSTDX_DEC_SIMD_TIER=scalar|bmi2` is a library environment override. Unset means runtime detection, and an invalid value warns and falls back to detection. It forces the decode SIMD tier, so running the decode subcommands `files`, `mtcheck`, `corrupt` and `prof dec` under it gates the forced tiers on any machine; `tierdiff` runs both forced tiers itself and compares them cell by cell.
- Deterministic, instruction-count based benchmarks under valgrind live in the sibling crate [`zstdx-gungraun`](../zstdx-gungraun/Readme.md).

Level vocabulary is the same everywhere. The six ladder levels are `fastest`, `fast`, `balanced`, `best`, `opt` and `ultra`, paired in benchmarks with libzstd at numeric levels 1, 3, 9, 13, 17 and 19. `--shape` selects corpus shapes and `--level` selects levels from a comma-separated list. Omit either flag to mean all values. `matrix --level` also accepts numeric levels from 1 to 22.

## Tourbillon bench targets

Timing A/B runs on the tourbillon-harness bench targets rather than ad-hoc shell pair loops. `cargo bench -p zstdx-bench --bench micro` runs the `prefill` micros plus 51 zstdx-vs-libzstd cells (`dec-st` bulk on every shipped frame of the five core shapes and both real shapes, 4 MiB `enc-st` strips from the fastest to the best tier, `small` payloads) registered as cross-implementation A/B pairs that interleave both sides in-process, so frequency drift cancels and the pair ratio is the verdict. `cargo bench -p zstdx-bench --bench lanes` runs the lane timing cells on the same harness. The harness caches arm results by binary fingerprint, so a warm micro run re-measures only the pairs, about 110 s.

Build-to-build timing A/B uses the harness's replay interleave against a base bench binary: `cargo bench -p zstdx-bench --bench micro|lanes -- --compare-bin <base-bench-binary> [--json <path>]`. The base binary must have run once in this workspace, and the exit code is 1 on any regressed row. A regressed pair also exits 1; on the current tree the recorded synthetic encode regressions keep the micro pair exit code at 1, so the daily micro gate reads movement against a recorded per-cell baseline through the JSON-only `bench/micro_gate.py` (`record`, `gate`, `summary`), wired as `bash bench/pass.sh micro [--baseline FILE | --capture-baseline FILE]`. Tourbillon 0.4.1's `--compare`/`--compare-bin` compares solo rows only and never `ab` pair rows, which is why the pair-ratio baseline stays on that JSON gate. See [docs/src/dev/bench/tourbillon.md](../../docs/src/dev/bench/tourbillon.md) for the grid, the per-cell A/A widths that bound a verdict, the delta gate and the landing calibration.

`cargo bench -p zstdx-bench --bench lanes` is the companion solo suite for the recurring lane timing cells: 260 zstdx-only cells covering full-shape ST bulk encode (`bulk`), streaming encode ST/MT open/pledged read/owned plus the 64 KiB write cells (`stream`), and the 128 KiB hinted write-feed field cell (`field`), all with deterministic static inputs roundtrip-gated in setup and `Throughput::Bytes` volumes. `--list` prints the ids and tags. Lane base-vs-candidate A/B uses tourbillon's native `--compare` and `--compare-bin` replay interleave on two builds, with `--json` run documents. Linked git worktrees share one workspace history, so the base worktree records the baseline run and the candidate worktree compares against `latest`, a fingerprint prefix, or an absolute baseline binary path. In-process `ab_pair`/`ab_pair_state` remains the zstdx-vs-libzstd instrument in `micro`; lane timing uses `lanes` and no ad-hoc shell or Python pair scripts.

```bash
cargo bench -p zstdx-bench --bench lanes -- --list
cargo bench -p zstdx-bench --bench lanes -- tag:field
cargo bench -p zstdx-bench --bench lanes -- '^bulk/json/l1$'
cargo bench -p zstdx-bench --bench lanes -- --max-time 12s --compare latest '^bulk/textreal/l13$'
```

Deep cells (`tag:deep`, levels 13 and up) cost seconds per pass and need an explicit `--max-time`; the full unfiltered target runs 260 cells. Exact coverage, ids, tags, the cross-build workflow and the time-cap guidance live in [docs/src/dev/bench/tourbillon.md](../../docs/src/dev/bench/tourbillon.md).

## Subcommands

### `ratio`: compression ratio sweep

One deterministic pass per cell covers every level, both bulk and streaming, and both single-threaded and multi-threaded. The full corpus gives 120 cells, with both zstdx and libzstd measured per cell and no timing loops. Sizes are deterministic, so `diff` two runs or two builds to spot a regression. A geo-mean summary block is printed last, so `tail -n 40 <log>` shows the verdict; the header's `# corpus:` line carries each shape's raw length and a fingerprint, and a geo-mean quote is only comparable at an equal fingerprint because `text.raw` is rebuilt from the source tree. Every zstdx cell roundtrip-gates through both decoders before it is reported.

`--ladder` appends the off-tier numeric rows 16, 18 and 20-22 to the six tier rows, 220 cells in total. The summary keeps the 120-cell tier geo-mean and its worst/best cells on the six tier rows, then prints the appended rows as their own geo-mean block: one line per off-tier level, the off-tier total and the extended total. The flag therefore never moves a recorded tier number. It costs about 160 s on top of the 60 s tier sweep, because the appended rows are the slow deep tiers. The extended sweep of the 2026-12-12 tree reads in [docs/src/dev/bench/matrix.md](../../docs/src/dev/bench/matrix.md).

The reported percentage is `zstdx_ratio / zstd_ratio - 1`, so a positive value means zstdx is denser than libzstd.

```bash
cargo run --release -p zstdx-bench -- ratio                  # full sweep (~min, parallel)
cargo run --release -p zstdx-bench -- ratio --shape json,text --level ultra
cargo run --release -p zstdx-bench -- ratio --shape json,text,jsonreal,textreal   # + real-world axes
cargo run --release -p zstdx-bench -- ratio --mode bulk-st,bulk-mt
cargo run --release -p zstdx-bench -- ratio --ladder         # + rows 16/18/20-22 (~270 s)
cargo run --release -p zstdx-bench -- ratio --no-ref         # our sizes only
```

`--shape`, `--level` and `--mode` filter cells, and `--level` names tier rows only. `--mt-workers` sets the worker count both sides use in the mt modes and defaults to 4. `--parallel` sets how many cells compress concurrently and defaults to 16. Cells only measure sizes, so single-threaded cells still run the single-threaded encoder and the pool merely runs many of them at once. Keep `--parallel` within RAM, because each cell transiently holds a few 32 MiB-scale buffers. Higher parallelism is fine on large machines. Progress goes to stderr as `[n/total] …`, and rows and the summary go to stdout.

Run this after every encoder change that may alter output sizes. Use `dump` below when the output must stay byte-identical.

### `matrix`: wide wall-clock A/B

This is the heavyweight tool. Narrow it with `--mode` and filters instead of running `all` while iterating. Sections are `dec-st` for bulk and streaming decode, `dec-mt` for our parallel decode scaling where libzstd has no MT decode (`--no-verify` reruns the cells with `verify_checksum(false)`, tagged `.noverify`, to price the checksum absorb), `enc-st` for all ladder levels with size and ratio per cell, `enc-mt` for equal worker counts plus a zstd warm-pool reference (`--mt-grid` widens its fixed part to every shape's tier grid), and `enc-stream` for streaming encode ST and MT against libzstd plus the bulk-MT ceiling; enc-stream takes `--owned` to drive its MT cells' zstdx side through `read::OwnedEncoder` instead of the Read pump, and `--nt-read` to drive them through `read::NtSource` (the NT-store feed-copy reader), each self-gating frame parity per round. Every timed encode cell is gated on its own last round's frame: the frames are deterministic, so the cell roundtrips that frame through both decoders after the measurement instead of encoding a separate gate pass.

`enc-feed` reproduces the 7-Zip/FFI caller shape (see `docs/src/dev/bench/ffi-stream-gap.md`): both sides write-fed through a 128 KiB write pump with a srcSizeHint (`ZSTD_c_srcSizeHint` on the reference, `InputShape::with_len` with no pledge on ours), workers 8/16, levels 1/3/9/19. Payloads are the `mixed` corpus cell (json+text+skewed concatenated, or the `--shape` selection) plus raw `--file` entries such as `bench/big/dll100.raw`, each tiled `--repeat` times; a repeat past the 64 MiB full-band window adds no match structure, so `--repeat 4` is the cheap field-scale cell (about 400 MB) where the growing-grid ramp and the reserve behavior show. The section stays serial like the other mt sections.

```bash
cargo run --release -p zstdx-bench -- matrix --mode enc-feed --file bench/big/dll100.raw
cargo run --release -p zstdx-bench -- matrix --mode enc-feed --file bench/big/dll100.raw --repeat 4 --workers 16
```

`--mt-grid` replaces the `enc-mt` fixed part, which is the nine curated json/text/skewed x fastest/fast/balanced cells, with every selected shape plus raw `--file` payloads over the `enc-st` level axis. An empty `--shape` gives the five corpus shapes, explicit names add the real axes, and `--full-ladder` makes the same grid numeric 1-22. The grid runs at `--mt-workers` only and stays serial. The default cells, their names and their section shape stay unchanged. The nine-payload grid costs 520 s at `--mt-workers 4` and 775 s at 8 with the 100 MB dll payload, and the deep rows carry the cost.

```bash
cargo run --release -p zstdx-bench -- matrix --mode enc-mt --mt-grid --mt-workers 4
cargo run --release -p zstdx-bench -- matrix --mode enc-mt --mt-grid \
    --shape json,text,skewed,random,zeros,jsonreal,textreal \
    --file bench/big/dll32.raw --file bench/big/dll100.raw
```

`--parallel N` bounds the cells running at once in `enc-st` (tier and `--full-ladder` axes) and the `enc-stream` ST section, capped by a built-in memory budget over the payload size. Each cell keeps its interleaved A/B on one thread, but cells share the machine, so a paired cell's x can move.

The 2026-11-01 calibration on `enc-st` json held width 2 within 5 percent of serial x, and width 3 read json.ultra at x1.65 against 1.03 serial. `enc-stream` is a different case. On 2026-11-24 two width-2 runs read zstdx's mid cells 14 to 30 percent below `--parallel 1`, with dll100 fastest at 345 against 431 MiB/s, json balanced at 123 against 160 and text balanced at 1059 against 1536. libzstd's side stayed flat, so x moved by up to 0.4.

Pass `--parallel 1` for every `enc-stream` verdict and for every cell that feeds a README figure, and read paired cells as smoke readings. Cells in the 10 GB/s class inflate further under pairing, with text.fastest reading x0.90 at width 2 against 0.80 serial. `dec-st` and the mt sections never parallelize; decode cells are bandwidth-bound and the bulk pair reads x-inflated under sharing.

```bash
cargo run --release -p zstdx-bench -- matrix --mode enc-st --shape json
cargo run --release -p zstdx-bench -- matrix --mode dec-st --budget-ms 2000
cargo run --release -p zstdx-bench -- matrix --mode enc-mt --workers 8 --mt-workers 8
cargo run --release -p zstdx-bench -- matrix --mode enc-st --full-ladder --shape json --level 1,7,22
```

`--full-ladder` swaps the `enc-st` and `enc-stream` ST level axes to every numeric level from 1 to 22, with both sides at the same number. `--level` accepts tier names too, which then select their numeric level. The `enc-mt` default cells, the `enc-stream` MT section and the `enc-feed` ladder keep their tier subsets (`--mt-grid` is the enc-mt exception below), and `--no-mt` skips that MT section, so a full-ladder streaming pass measures the ST cells alone. The full 1 to 22 ladder is extremely heavy, so run it once before a release and keep it out of daily iteration. Combine it with `--shape`, `--level` and `--budget-ms` to narrow smoke passes.

`--pull <size>` takes a comma-separated list of bytes with an optional k or m suffix and defaults to `64k`. It loops the streaming cells over several reader pull sizes. The `dec-st` streaming cells and the `enc-stream` ST cells, all six ladder tiers, report one cell per size. The 64 KiB cell keeps its unsuffixed name and other sizes get suffixes such as `.4k` and `.1m`. The `enc-stream` MT section always runs at 64 KiB.

`--file <path>` is repeatable and appends payload files outside the corpus. A `.zst*` file adds `dec-st` cells, verified against the raw counterpart found next to it under the stem or `<stem>.raw`. Any other file adds raw-input cells to `enc-st` and to both `enc-stream` sections, ST and MT. Other sections reject `--file`. Each payload prints one `# payload: <name> <bytes>, fingerprint <hex>` line under the section's `# bench matrix:` header, because these files are generated outside the tree: a payload cell is comparable across rounds only at an equal line. See "Large payloads" below for the 100 MB and larger recipe.

### Large payloads of 100 MB and more

`bash bench/gen_big.sh` builds the deterministic pinned payload with `bench/gen_dll_pin.py`: `bench/big/dll100.raw` at 100 MiB, its first 32 MiB as `dll32.raw`, and the `.zst1/3/9/19` decode variants. The pinned generator uses a fixed integer replay and prints SHA-256 digests, so every platform produces the same bytes and a cross-round quote can cite the digest. `bash bench/gen_big.sh legacy` keeps the old live-system concatenation from `/run/current-system/sw/bin`; edit that script's `find` root for non-NixOS systems. The tools always print the FNV fingerprint of every payload they measure, and the script rebuilds a variant older than the raw so a release pass never pairs a decode cell with another generation's payload. See `docs/src/dev/bench/dll-payload.md`. Any explicit file path works as a `--file` payload, so ad-hoc large binaries need no corpus changes:

```bash
cargo run --release -p zstdx-bench -- matrix --mode enc-st \
    --file bench/big/dll100.raw --level fastest,fast,balanced
cargo run --release -p zstdx-bench -- matrix --mode dec-st \
    --file bench/big/dll100.zst3 --file bench/big/dll100.zst9
```

### Multi-frame decode payload

`bash bench/gen_multiframe.sh` concatenates six independent level-3 frames over mixed corpus shapes into `bench/big/multi.zst3` — 32 MiB of output, one dominant 16 MiB frame — plus the raw concatenation `bench/big/multi.raw` as its verification counterpart. It needs `bench/gen_corpus.sh` first. The payload gives the multi-frame parallel-decode lever its wall cell: `files --threads` measures today's whole-stream wall at st and every worker count, where stage A already stages across frame boundaries and stage B executes every frame's segments in input order (see `docs/src/dev/research.md`, Wildcards).

### `small`: small-payload encode

Measures per-call encode throughput for 1 KiB to 1 MiB payloads, including allocator effects, with zstdx against libzstd at the same numeric level. `--level` defaults to `fastest` and accepts tier names or numeric levels from 1 to 22. The timed zstdx side runs checksum-off, which matches the default of `zstd::bulk::compress`. The crate's `hash`-feature default of checksummed frames plus a sidecar thread above 256 KiB is a real user cost and not a fair A/B. `--size` and `--impl zstdx|zstd` pin one size or implementation for profiler attribution.

```bash
cargo run --release -p zstdx-bench -- small --size 4096
cargo run --release -p zstdx-bench -- small --shape json --level 1,3,9 --size 65536,262144
```

### `files`: decode timing on explicit files

Decodes the given `.zst` files under a time budget and verifies against the raw counterpart next to each file. Both the `z000033.zst` and `json.zst3` naming conventions work. `--threads 4,8,16` additionally times our MT decoder at those worker counts, since zstd has no MT decode counterpart. Each file prints the `# payload:` identity line of `matrix` before its cells.

```bash
cargo run --release -p zstdx-bench -- files bench/corpus/*.zst3
cargo run --release -p zstdx-bench -- files --threads 4,8,16 frames/*.zst3
cargo run --release -p zstdx-bench -- files --threads 4,8,16 bench/big/multi.zst3
```

### `emitframe`: emit one corpus file as a frame

Encodes one raw file to a frame for the downstream analysis tools. It supports bulk and stream paths, single and multithreaded modes, and any level, with an in-process roundtrip gate. It prints the encoder's exact MT job size as `job_size N`, and `piecepipe` must be given the same value. `ZSTDX_MT_RAMP_BYTES=<D>` arms the deep-offset ramp at job starts, see `match_generator::RampGate`.

```bash
ZSTDX_MT_RAMP_BYTES=2097152 cargo run --release -p zstdx-bench -- emitframe bench/corpus/json.raw /tmp/json.zst3 --level 3 --workers 4
```

### `piecepipe`: piece-pipeline critical-path analysis

Simulates parallel stage-B execution on one frame. It decodes the frame through the `seq_dump` executor hook, which records every match's absolute position and resolved offset exactly as executed. It cuts the output into pieces at `--job-size` boundaries and schedules the pieces under exact per-byte source dependencies at rate 1. The unlimited-worker wall is the critical path, so the serial or piece wall upper-bounds what piece-parallel stage B could win. `--depth D` audits an encoder-side depth guarantee for crossing reads shallower than D below a piece start. The subcommand needs `--features seq_dump`, and pieces must be cut at the real encode job boundaries given by `emitframe`'s `job_size` line.

```bash
cargo run --release -p zstdx-bench --features seq_dump -- piecepipe /tmp/json.zst3 --job-size 4194316 --depth 2097152
```

### `offhist`: match-offset spectrum and ramp-band damage

Decodes one stock frame through the `seq_dump` hook and prints the matched-byte mass per power-of-two offset bucket, the dominant exact offsets (the shape's period spectrum), and per depth D the matched bytes a ramp on the job lattice would reject — matches whose source sits within D bytes below a job start. `--region N` groups the rejected bytes per N-byte region to localize damage in mixed payloads. The predictor prices a shape's ramp cost class before any ramped encode; job zero never arms, so its matches are always kept.

```bash
cargo run --release -p zstdx-bench --features seq_dump -- offhist /tmp/json.zst3 --job-size 4194316 --depth 2097152
```

### `twinspect`: twin-distance spectrum probe for the ramp arming gate

Prices the deep-offset ramp's damage class per MT job and per depth D over a raw input, before any ramped encode exists (the arming-gate spec in docs/src/dev/bench/shapes.md, "Probe recommendation for the arming gate"). The scan follows the encoder's far screen: a per-byte gear hash triggers at content-relative positions, each trigger fingerprints its 64-byte window, and a fingerprint hit against the table of earlier windows is a twin whose stored position gives the distance. Distances land in power-of-two buckets. Uniform windows are entropy-gated (they twin at every distance), twins at or below 1 KiB stay outside the bar (only each job's first kilobyte can lose them), and the verdict keys on the cost-law damage share: a twin at distance o dies on the first `min(o, J) - max(0, o-D)` bytes of each job, so the damage sums those widths over the job's window sample while the raw `(0, D+J]` band share stays a companion column. The job lattice derives from the encoder's own `mt_job_size_for` at the given level and worker count, or `--job-size` pins it. `--bar` is the arming bar in percent of the damage share; a job arms at a depth when its damage stays at or below the bar, and job zero never arms, so its line reads as reference only.

```bash
cargo run --release -p zstdx-bench -- twinspect bench/shapes/text.raw
cargo run --release -p zstdx-bench -- twinspect bench/big/dll100.raw --depth 2097152 --bar 1.0
```

The report prints the frame's twin spectrum and top exact distances, then per depth the band share, the damage share and the frame verdict, then one line per job with its per-depth shares and verdict, and per depth the count of jobs that arm. The calibration table over the 14 shapes and the chosen bar live in docs/src/dev/bench/shapes.md.

### `jobdecomp`: per-job cost decomposition

Runs one raw file through the bulk-mt, stream-mt and single-threaded encoders and reports the `job_trace` spans per component. The components are the strip tree-fill, which is the job history the opt tier re-indexes through its binary tree, the in-job block-boundary refills, the hash3 strip ingestion, ultra's job-boundary seed parse, the per-job state reset, the LDM prefill and the per-job head-table clear. `head clear` is a sub-span of `prefill` and reads zero on chain rows since the head origin landed. The `dubt cmp` line reports the DUBT-tree compare volume, the call count and summed matched lengths of the btlazy finder's `count` and the opt rows' tree-search descents, so ST and job compares are directly diffable. Its per-compare atomics stretch the opt rows' own strip fills under this feature, so those rows' span shares are upper bounds while the counts stay exact. The caller-side shared-prefix-fill build `spf build` is posting-thread work that the job sums cannot see, including retired and discarded builds. The report also covers the spf build's ldm and chain split, the adopters' remainder fills, and the finish tail's own phases `finish` and `settle` with the parked donation wait, `post` and `drain`. `--pledge` declares the input size on the stream-mt cells; `--hint` drives them through the FFI caller shape instead (write encoder, 128 KiB continue writes, the length as a srcSizeHint, no pledge), so the field frame's growing-grid schedule and delivery spans decompose without a DLL. Each component is reported against the summed job time, which exceeds the wall clock on the mt paths because jobs run in parallel. Component shares, not walls, are the verdict, and interleaved A/B remains the wall tool. Setting `ZSTDX_TRACE_TIMELINE` in the environment makes the same builds print one stderr line per stream job post, claim, completion and finish boundary, in microseconds since the encoder's construction, with the claim lines in the job's view-relative coordinates. It is the tool for schedule-shape questions the span sums cannot answer, such as which single job sets a makespan.

The subcommand needs the encoder trace hooks from `--features job_trace`, which are compiled out of timing builds like `seq_dump`. The timeline also prints one line per in-order assembly (`TL ASM`, with the output Vec's live length and capacity, the finish-tail stack probe) and a `TL PUMP` summary at each finish (the caller's whole pump time, the `source.read` memcpy time inside it, and the pull count, the pump-side attribution pair). The report's `wloop` line carries the write path's own attribution pair family: the whole caller-thread `write` spans split into the chunk-copy spans and volumes, the `make_space` dead-prefix recycles (span, live-tail volume, call count), the growth reallocs (whose volume is the live bytes handed to `reserve_exact` — mremap-served grows copy nothing, a span far above memcpy rate is the tell) and the quiescence waits behind in-flight jobs:

```bash
cargo run --release -p zstdx-bench --features job_trace -- jobdecomp \
    bench/corpus/text.raw --level opt,ultra --workers 8 --iters 3
```

### `prof`: solo profiling loops

Tight single-side loops for `perf` with no reference side, so samples land in one code path. The forms are `prof dec <file.zst> [iters]`, `prof enc <zstd-level> <iters> <file...>` and `prof enc-stream <zstd-level> <iters> <file>`. `RUZ_CKSUM=1` switches the encode path to checksummed bulk.

```bash
cargo run --release -p zstdx-bench -- prof enc 3 20 bench/corpus/text.raw
```

### `dictmt`: dictionary multithreading wall A/B

Times the dictionary ST slice entry against the mt job path, where the frame's first job is seeded from the dictionary, at each worker count on one raw input. Rounds interleave. It prints the deterministic size table first: dict-st, dict-mt with the job-split delta, and plain-frame references. It keeps a plain st-vs-mt cell as the no-regression sanity gate. Every timed cell roundtrips through our decoder with the dictionary before timing. `--dict` takes a formatted dictionary produced by `zstdx-bench train --formatted`.

```bash
cargo run --release -p zstdx-bench -- dictmt bench/corpus/json.raw \
    --dict bench/dict-json --level fastest,fast,balanced,best --workers 4,8
```

### `dump`: byte-exact output snapshots

Compresses every corpus `.raw` into a directory so two builds can be compared byte for byte. Run `dump <dir>` per build, then `diff -r dir_a dir_b`. This is the regression gate for optimizations that must leave the encoder output unchanged. `--all-levels` covers the 14 gated rows, the six ladder tiers at their paired numbers plus the lazy band 10-12 and the deep rows 16, 18, 20, 21 and 22 that the pairing never reaches, with files tagged `.l1` through `.l22`. `--levels` names a subset as numbers or tier names, so a deep-row gate reads `--levels 16,18,20,21,22`, the lazy band reads `--levels 10,11,12` and a comparison against an older six-row dump reads `--levels 1,3,9,13,17,19`. `--workers N` routes compression through the multithreaded job path so the gate covers mt bytes too. Every emitted frame is roundtrip-gated through both in-process decoders and the libzstd CLI before it lands.

`--stream` swaps the bulk encoders for the streaming cores. This is the read-side incremental core that `matrix --mode enc-stream` drives, with one `read_to_end` and no flush. It emits every shape and level as the {st, mt} by {pledged, open} grid: `<shape>.raw.stream[.lN].zst`, `.stream-pledged`, `.stream-mt<W>` and `.stream-mt<W>-pledged`. The mt cells use `--workers`, default 4. One command then becomes the stream differential gate: `dump --stream --all-levels <dir>` per build, then `diff -r` the directories. The run is deterministic between runs, mt cells included, because the bytes carry no wall-clock or thread timing. The unpledged mt cells ride the Growing grid, which is keyed on the worker count by design, so never diff them across `--workers` values. Bulk anchors on the full corpus grid are as follows. Pledged-mt is byte-identical to the `--workers` bulk dump at every cell (the skewed and text l9 exceptions closed with the pledged grid's strip floor, see dev/perf/mt-stream.md). Pledged-st matches the bulk dump modulo the 4-byte declared-size header field, except json l13 where the stream is 721.9 KB smaller and is the better side. The open cells have no byte-equal bulk counterpart because of the undeclared header and the length-keyed bulk rows, and the balanced row's open streams past the probe's 8 MiB gate run the row's head verdicts, which diverge by design.

`--owned` (with `--stream`) swaps the read-side cells' drive through `read::OwnedEncoder`, the zero-copy in-memory source entry, under the same tags. The entry's frames must be identical to the read cells' at the same options, so an `--owned` dump diffed against a plain dump of the same build is the entry's byte-parity gate, separate from the cross-build gate. `--nt-read` (also with `--stream`) does the same through `read::NtSource`, the NT-store feed-copy reader: a copy cannot move the schedule, so the parity gate has the same shape.

Frames are independent and the gates run per frame, so emission uses the bounded cell pool (`--parallel`, default 6; bytes are deterministic regardless of the schedule, verified by diffing a parallel run against a serial one).

```bash
cargo run --release -p zstdx-bench -- dump /tmp/dump-a
cargo run --release -p zstdx-bench -- dump /tmp/dump-a --all-levels
cargo run --release -p zstdx-bench -- dump /tmp/dump-a --all-levels --stream
cargo run --release -p zstdx-bench -- dump /tmp/dump-a --levels 16,18,20,21,22 --stream
```

### `corrupt`: corruption smoke test

Flips bytes in a valid frame, with `--rounds` setting the number of copies, and asserts that the decoder either errors or succeeds without panicking or hanging. Both the streaming and the flat paths are exercised.

```bash
cargo run --release -p zstdx-bench -- corrupt bench/corpus/json.zst3
```

### `mtcheck`: MT decode validation

Decodes every `.zst*` file in a directory with several worker counts from `--workers`, default `2,4,8,16`, and byte-compares the output against the `zstd` CLI.

```bash
cargo run --release -p zstdx-bench -- mtcheck bench/corpus
```

### `parity`: decode-parity differential against the zstd CLI

The institutionalized craft-and-mutate differential, tracked as todo 21b and 21c, with design and sweep history in `docs/src/dev/review/diffbench.md`. The corpus is deterministic: 24 real frames from our encoder over 4 payload families at levels 1, 3 and 19 with checksums on and off, plus the handcrafted shapes of `zstdx::parity`, which are the same bytes the lib tests pin. Mutations are an exhaustive truncation ladder, rotating single-byte XOR flips, OR scans, strided deletes and strided inserts. The OR scans apply `|=` on the 18 header bytes with 4 masks, and `|= 0x03` at every position, which is the class that found the modes-byte reserved-bits hole that XOR misses. Every case is decoded by zstdx on a serial arm plus the `--mt` arms, and by `zstd -dcq` with one CLI spawn per case, which is the reference by design. Accept or reject verdicts and output bytes are compared. Any zstdx panic or any verdict or output divergence exits nonzero, so the mode can gate. The one documented CLI-versus-one-shot asymmetry, on window-violating offsets, is parity.md finding 7. It is adjudicated by libzstd's own one-shot `ZSTD_decompress` and reported as `oneshot-asymmetry` rather than a failure. A full sweep is multi-core work, so wrap it in `flock -x /tmp/myflock.lock`.

```bash
cargo run --release -p zstdx-bench -- parity                 # full sweep (~38k cases)
cargo run --release -p zstdx-bench -- parity --cases 2000     # deterministic stride sample
cargo run --release -p zstdx-bench -- parity --mt 2,4,8       # more MT arms
cargo run --release -p zstdx-bench -- parity --dict bench/dict-json
```

`--seed` reseeds the payload RNG. `--cases N` stride-samples to an approximate budget and always keeps clean replays. `--dict <path>` attaches the dictionary to both decoders and encodes the real seeds with it, and the dict-frame sweep itself is todo 21a. `--mt` selects the worker-count arms and defaults to `4`, and with `--dict` they run the sequential dictionary path. `--dump <dir>` writes every divergent case's bytes for offline replay. `--decode <file>` prints one file's verdicts from zstdx, libzstd one-shot and the CLI, for replaying a dumped case.

### `tierdiff`: forced-tier decode differential

Runs the decode hot loops' SIMD tiers against each other on the same inputs. The tier resolves once per process, so the subcommand re-execs itself under `ZSTDX_DEC_SIMD_TIER=scalar` and again under `=bmi2`, and compares every cell's output length plus FNV-1a hash. Each file runs through three cells: `stream` (StreamingDecoder), `flat` (`decode_all` into an exact-size target, the staged executor) and `indst` (`decode_all` into a target with room for one block maximum plus its pad, one block maximum of literals and the over-read tail beyond the frame's output, so the in-dst staging gate can engage). A length or hash divergence, a failed child or a cell that stops emitting lines exits nonzero.

```bash
cargo run --release -p zstdx-bench -- tierdiff
cargo run --release -p zstdx-bench -- tierdiff frames/*.zst3
```

### `seqstats`: matcher sequence statistics

Reports sequence statistics and the entropy lower bound of our matcher on one corpus file, with `--level` selecting the level. `--ref-frame <file.zst>` adds the differential mode. The reference frame, for example `bench/corpus/text.zst9`, is decoded through the `seq_dump` decoder hook and its (ll, ml, of-wire) triples are diffed against our encoder's parse of the same raw data. The report covers same-position divergences, matches that only the reference found bucketed by ml and offset-log with our covering sequence as context, per-side literal, match and repcode aggregates with entropy bounds, and the cold-start literal split over the first 768 KiB. `--divergences N` caps the printed events, which also count toward the missed-match context lines. `--dict <file>` compresses against a raw-content or formatted dictionary and decodes the reference frame with it, so the differential mode works on dictionary frames. The dictionary frame must come from the same dictionary the reference was compressed with. The hook sits in the decode hot loop, so `seq_dump` is a bench-crate feature and never enabled by default, because it would slow every measured decode by about 30 to 40 percent. Build it explicitly:

```bash
cargo run --release -p zstdx-bench --features seq_dump -- seqstats ...
```

### `jobrestart`: MT job-boundary parse-restart loss probes

Prices the two parse-side state restarts at MT job boundaries on one raw input, encoded through the bulk-mt path (byte-identical to the pledged stream grid) at each `--level` x `--workers` cell. Probe A replays the frame's wire sequences with the continuous decoder repcode triple and re-codes each job against its predecessor's carried terminal triple, split at the repcode gate (the job's first three full-offset sequences — the only span a boundary carry can re-code) from the post-gate upper bound. Probe B re-searches every job's first `--head` bytes with a hash chain bounded once to the job's own domain and once to the frame's dense strip, and reports the recoverable match bytes and offset bits. The subcommand needs `--features seq_dump`, like `offhist`.

```bash
cargo run --release -p zstdx-bench --features seq_dump -- jobrestart \
    bench/big/dll100.raw --level 1,3,9,19 --workers 8,16
```

### `stmdiff`: ST-vs-MT parse decomposition

Encodes one raw input through the bulk single-threaded and multithreaded entries, decodes both frames through the `seq_dump` hook, and diffs the two parses over matched-output bitmaps: the deficit (ST-matched, MT-literal bytes) and gain split per job into head, tail (the job-end pre-split clamp zone) and body, per power-of-two offset bin of the ST match's distance, and per source domain against the MT job geometry (`mt_frame_strip_for` / `mt_job_overlap_for` / `mt_frame_window_for`). It also reports the first divergence inside each job, the common-start match-length comparison, the top exact deficit offsets, and per-job TSVs under `--dump-dir`. The bin sums are assert-checked against the whole-frame deficit, so a coverage-mask bug cannot ship silently. With `--features seq_dump,cfg_dump`, each cell first prints the resolved matcher configuration of both entries side by side: the ST entry's reset and head-verdict flips, the MT frame's job geometry record, and every job's post-gate configuration. The latch `ZSTDX_CFG_DUMP_ST_CHAIN=1` keeps the stock chain row on the ST entry at level 9, which isolates the balanced-row substitution's share of the delta (the latch exists only in `cfg_dump` builds; stock paths never read it).

```bash
cargo run --release -p zstdx-bench --features seq_dump,cfg_dump -- stmdiff \
    bench/big/dll100.raw --level 1,3,9,19 --workers 8,16 --dump-dir /tmp/stmdiff
```

### `memat`: field-feed peak resident set

Feeds one raw payload through the FFI caller shape, the hinted 128 KiB-continue write pump with the output discarded, and prints the process peak RSS. Discarding the sink keeps the caller's output buffer out of the process footprint, so the number prices the encoder's own memory: the payload plus the accumulate buffer, the retired generation, the out queue, the in-flight job outputs and the tables. It is the reproducer for the streaming memory deficit against libzstd at the light levels (todograph 35), and `--iters` above 1 reuses the thread-local pool to show the long-run term.

```bash
cargo run --release -p zstdx-bench -- memat --file bench/big/dll400.raw --level 1 --workers 16
```

### `prefill`: `prefill_window` micro-benchmark

Times the matcher's window prefill per strategy on window-sized corpus strips. `--shape` defaults to `random,text,json`, and `--level` selects strategies.

### `train`: dictionary trainer tooling

Trains a dictionary with the in-tree trainer from files or directories, with `--size` capping the output. The default output is raw content. `--formatted` produces a formatted dictionary with entropy tables in the `zstd --train` shape, which libzstd accepts verbatim. `--content-of <dict>` dumps the content section of a formatted dictionary so content selection and entropy-table seeding can be A/B'd in isolation against `zstd --train`. `--format-content <content.bin>` finalizes an arbitrary content file, such as the CLI trainer's extracted content, with the training split's stats, which isolates table quality from content quality. `-v` prints the sweep's per-k metric and the winner.

Trainer knob overrides for A/B isolation, all defaulting to the library's values:

- `--grid compact|cli|<k>` sets candidate segment sizes. `cli` is libzstd's optimizer ladder.
- `--metric raw|formatted` sets what the sweep scores.
- `--hash exact|buckets` sets the frequency-table key, using exact fingerprints or libzstd's colliding f-bit buckets.
- `--boundary cross|stop` sets whether sample-boundary-spanning k-mers count.
- `--stats-level <n>` and `--stats-samples train|all` control the finalize stats parse.

```bash
cargo run --release -p zstdx-bench -- train bench/dict_files --out dict.bin --size 16384
cargo run --release -p zstdx-bench -- train bench/dict_files --out dict.bin --size 16384 --formatted
```

## `bench/pass.sh`: pass driver

`bash bench/pass.sh` runs the daily set `ratio micro` and writes each section's output to `<out>/<section>.log` plus `<out>/<section>.err` (default under `bench/scratch/`). `ratio` is the deterministic size sweep; `micro` calls `cargo bench` on the tourbillon target and writes its JSON run document beside its log. Each section takes its own exclusive machine-lock window with the timeout inside, and the release binary is built under the shared lock when a subcommand section runs. `bash bench/pass.sh all` adds the release/wide sections `dec-mt files-dll files-multi enc-mt8 enc-mt16 lanes`, the per-shape full numeric bulk ladders, the `stream-ladder` section and the real-corpus side sections (`dec-st-real dec-mt-real ratio-real enc-st-real enc-stream-mt8-real`). The `lanes` pass section runs a bounded `tag:controls` smoke (`--max-suite-time 90s`); target cell A/B runs `cargo bench -p zstdx-bench --bench lanes -- <filter>` directly. Optional deterministic sections `mtcheck parity tierdiff dump dump-stream` stay explicit, and `--list` prints the section sets. `stream-ladder` runs the `enc-stream` ST cells over levels 1 to 22 on the two synthetic pair json/text, the two real shapes jsonreal/textreal and the dll100 payload at `--parallel 1`, the data behind the README encode figure; the real-corpus side sections feed the remaining README figures, so every figure cell comes from a real-world payload. Name sections explicitly to run a subset, and `--out DIR` relocates the logs. Logs that back a README figure are copied into `bench/data/`, which is tracked, as `pass-083/` and `stream-ladder-20261209/` are. The legacy `zstdx-bench` timing subcommands are release/wide diagnostics, not lane iteration timing; timing A/B between builds uses `cargo bench ... -- --compare-bin <base-bench-binary>`. dll100 payloads join automatically when `bench/big` carries them, so run `bash bench/gen_big.sh` once beforehand; the multi-frame payload joins the same way through `bench/gen_multiframe.sh`, and the real shapes need one `bash bench/gen_real.sh`.
