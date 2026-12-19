# Matchers and Compression Levels

This page answers how each matcher strategy finds matches, what each ladder row runs, and which costs the measurements have bounded. It is organized by strategy tier, and each experiment states the change, the mechanism and the measured effect. The x notation is our time divided by the reference time, so values below 1 mean we are faster.

## Strategy ladder

The table lists the shipped rows. A tier is a named level band, and the numeric level is the ladder position 0-22.

| Tier | zstd level | Strategy | Key parameters |
|---|---|---|---|
| Uncompressed | 0 | raw blocks | none |
| Fastest | 1 | fast: hash5 single-probe table | window 768 KiB, table 2^15 u32 with dense blocks scanning the low 2^13 half, `ml >= 6` threshold, miss step `(miss>>2).min(255)`, rep0 pre-probe and rep1 chain |
| Fast | 3-5 | dfast: hash8 2^17 plus hash5 2^16 dual-table single probe | window 2 MiB (W21), four-anchor backfill after matches, stateless anchor miss step |
| Lazy band | 5-12 | tagged row matcher with the chain scan's selection semantics, libzstd's `ZSTD_RowFindBestMatch` storage | 5-8: H19/H19/H20/H20, `BOUNDED(4,searchLog,6)` rowLog 4, attempts `1<<min(S,rowLog)` at 8/8/15/15, greedy/lazy/lazy/lazy2. 10-12: H22/H22/H23 one log down at H21/H21/H22 (R137), rowLog 5/6/6, attempts 31/63/63, lazy2. `RowAttempts::{Stock,Light}` in `params.rs` halves the budget to 2/3/5/8 and 12/32/32 on a narrow-alphabet head verdict |
| Balanced | 6-9 | hash chain plus lazy, with LDM at windows of 64 MiB and above and frame-continuous inputs of 32 MiB and above | window W26, chain reach W22, H21, C20, depth 8, lazy2, u32 tables |
| Best | 13-15 | btlazy2: lazy2 selection over the DUBT tree in `dubt.rs`, with LDM at frame-continuous inputs of 32 MiB and above | window W26, tree domain W22, H22-23, S4/5/6 search matching C's L13-15 rows, mls 5, literal-aware lazy margins |
| Opt | 16-17 | btopt full port, with LDM at frame-continuous inputs of 32 MiB and above | window W26, tree domain W22-W23, far-class floor lifted to the window, H22, C22 (C -17's own ring) |
| Ultra | 18-22 | btultra(+2), with LDM | window W26, tree domain W23, far-class floor lifted to the window, H22, C23 (C -19's own ring), 2-pass first-block statistics seeding |

## Fastest

### Scan structure

The tier began as a zstd-fast style rewrite: a contiguous window, a single-probe u64 hash table keyed on hash5, a u64-chunk compare with forward and backward extension, and an increasing miss step. The table originally held `epoch<<48|pos` slots, and a reset only bumped the epoch. Entry width moved to u32 and the epoch was retired. Matching throughput rose about 3x, and text ratio jumped 54x because the old matcher found almost nothing on long-repetition data. The original commit is `a2cc982`, and the u32 table is `327bc99`.

The matcher maintains three recent offsets with the same semantics as the decoder's history through `do_offset_history`. A position with no literals probes rep0 at pos+1, where the current byte acts as the one literal, and backward extension is guarded by `start > anchor+1`. Emission records rep0 as `of_value` 1 and a new offset as `offset+3`. This moved json's rep hit rate from 0.07% to 7.6%. Immediate rep1 chain probing, the zstd rep_offset2 loop with an ll==0 swap of rep0 and rep1, then raised json ratio from 4.93 to 5.23.

Sparse indexing inserts every position in matches of 16 bytes or less. Longer matches insert only the `start+2` and `end-2` anchors. Pure dual anchors cost json 2.1% and text 6.3% ratio, so the extra start anchor keeps json's long-distance matches. The form gained 6% on json.

The table is 2^15 slots, halved from 2^16, with strided insertion on the miss path. A small table under high contention with newest-wins replacement creates a strong proximity bias, and zstd level 1 runs 2^14 slots against a 512K window for a 32:1 coverage ratio.

The hash path accepts a candidate only at `ml >= 6`. A 5-byte match costs about the same as the literals it covers, so rejecting it lets the scan advance toward longer match starts. Thresholds of 7 and 8 were tried: json saturated and text collapsed. A threshold of 6 is the balance point, and it moved json from 5.44 to 5.72.

The window grew from 448K to 768K because the text corpus's tile period falls in the 512K to 768K band, which unlocks cross-tile matches. Text ratio moved from 6.46 to 239.

### Probe and emission code

Select-based probing, libzstd's selectAddr idea, selects invalid candidates into the scan position itself. A byte compare plus `cand != ip` replaces the epoch, window base and distance triple compare. The rep0 pre-probe folds into the single comparison `probe >= win_base + rep[0]`. Json moved from 455 to 466 MiB/s.

A `TableEmit` context struct replaced a free function with 12 to 14 parameters, which guards against parameter stack spilling. Scan-side table access uses raw pointers.

The emit path split the coverage-indexing loop out of `TableEmit::emit` into an `#[inline(never)] insert_covered`. While it was inline, emit exceeded the inliner budget and each of the scan loop's five call sites paid a full spill and reload of the emit context, covering literals, sequences and rep state, plus a hash-constant rematerialization around the call. The call prologue and epilogue alone sampled about 9% on json.fastest. The split leaves emit small enough to inline at every site. Output is byte-identical, and gungraun measured json.fastest at 2.7% fewer instructions and text.fastest at 1.1% fewer.

The scan loop has two phases in one macro. The job-start seed state (`seed_offset`, `seed_hits`, `seed_budget`, `rep_pending`) only winds down, so the macro is instantiated twice: a seeded phase until convergence, then a steady phase with all four values constant-folded out. A single loop kept them live across every iteration, which was pure dead weight in bulk single-thread and post-convergence MT jobs, and about 24% of the scan's cycles sat on stack spill and reload traffic. Output is byte-identical. Gungraun measured fastest json and text at 10.1% and 10.0% fewer instructions, random at 2.0% fewer, and wall json.fastest moved from 477 to 532 MiB/s (x1.78 to 1.60) while text.fastest moved from 11279 to 12855.

`rep1_chain` also moved to `inline(always)`. Duplicating the body halves the inliner's budget per copy, and the helper otherwise flips to an outlined call whose argument setup dominates dense-match emits. Json was at 3.1% fewer instructions before that fix, and forcing the inline doubled the win.

### Steady-body slimming

Three pure overhead cuts landed on 2026-09-11 and are byte-identical, wall-neutral on json because the loop is branch and latency bound at IPC about 3. The pair-prep u64 feeds hash5, the 4-byte prefilter's low half and the rep compares, which removes two loads per pair. Rep probes compare in window-index space (`pidx >= rep[0]`), which deletes the per-position `rep0_lim = win_base + rep[0]` u64 chain and its spill. The fast and dfast `resolve` rebuilds the candidate as a distance, `dist = pos - entry + 1`, with double wrapping and no `entry-1` underflow. The empty sentinel and previous 4-GiB-cycle entries wrap huge, so one compare `dist <= reach` replaces the entry, wrap and window checks and returns `idx - dist` directly. The reach is `min(pos - win_base, max_window)`. Gungraun measured fastest json and text at 5.9% and 5.7% fewer instructions. Random paid 1.35% more instructions for two extra ALU operations per empty probe, and its wall stayed at 2.3 GiB/s. The `pos1 == anchor` select in the second probe is provably dead because `anchor <= pos < pos+1`, and it was folded out. A steady and tail loop split that folded `pair_len` to a constant 2 was dropped: it cut 3.3% of instructions but cost text.fastest 7% wall because the third macro instantiation displaced the hot blocks, as recorded in `negative.md`.

The pair's two repcode compares collapse into one unpredictable branch. An XOR prefilters `a` and `b` over the same loads, and the branch is taken when either is zero. Adjacent-position rep hits are correlated, so the fold predicts no worse than either compare alone. A taken fold whose first position misses arms the second position's compare-free full probe, and probe and emission order are untouched, so output is byte-identical. This is a branch-bound regime trade: gungraun measured 1.5% and 1.4% more instructions for wall json.fastest moving from 530 to 545 MiB/s (x1.62 to 1.57), and text.fastest's 1.4% change sits inside that cell's layout noise, with untouched fast cells moving ±3% to 8% in the same binary. Halving the probe count instead, libzstd's one-compare-per-pair ip2 policy, costs json.fastest 4.75% size.

The pair's two hash-match compares share one branch. Both candidates are resolved and pre-compared up front as `cand != ip && read4(cand) == cur` at both positions, then folded as `m = (cand == ip) as u32 | (read4(cand) ^ cur)` and `(m0 == 0) | (m1 == 0)`. LBR attribution on json and text 256K blocks, from checksum-parity builds, put the two compare jumps at 5.3% plus 4.3% and 6.4% plus 6.3% of all process samples before the fold, and the scan's branch profile is flat afterwards with a maximum of 1.6%. The pre-reads are loads only because table writes happen in emit, and emission order stays rep0 at p0, hash at p0, rep at p1, hash at p1, so output is byte-identical. The fold was gated by a full-ladder dump over 30 files plus L1 and L2 emitframe gates in single-thread and MT modes. Fold-only A/Bs over three or four interleaved rounds with medians:

| Cell | Before | After | x before | x after |
|---|---:|---:|---:|---:|
| json 256K | 622 MiB/s | 677 MiB/s | 1.528 | 1.400 |
| json 1M | 573 MiB/s | 614 MiB/s | 1.507 | 1.406 |
| text 256K | 354 MiB/s | 370 MiB/s | 1.718 | 1.650 |
| text 1M | 814 MiB/s | 841 MiB/s | 1.604 | 1.554 |

Json 4K and 16K stayed flat, and the 32 MiB matrix read json.fastest x1.502 against the earlier 1.52 to 1.57 band. The one regression is json-64K at 5%, from 744 to 696 MiB/s, reproduced across three sessions with 3% fewer instructions, 37% more branch misses and 7% more cycles per MiB. In the fully L1 and L2 resident single-block regime, the merged branch's streak pattern loses to the two originals' separate biases. Folding `rep1_armed` into the same condition was worse. After the fold no branch lever remains in this loop, and the remaining mid-size gap is instruction volume at 1.5x libzstd per probe event plus `insert_covered`'s store floor.

### The level-1 textreal branch structure (R133)

The R133 cell-scale attribution left one term unpriced on this row: textreal pays 6.52 branch misses per 1k instructions against libzstd's 3.45, 10.51M against 3.98M per 32 MiB encode, and its callgrind branch simulation put 7.35M of 12.66M mispredicts on the scan spine and 2.59M on the covered fill. This lane named every branch on the two bodies, priced the four structural forms against them and landed one: the four emit sites' backward extension, resolved from a word instead of a byte loop.

Method. Whole-payload `valgrind --tool=callgrind --branch-sim=yes --dump-instr=yes` over one `prof enc 1 1` pass per shape, read per source line with `callgrind_annotate --inclusive=no --show=Ir,Bc,Bcm`; `perf stat -e cycles,instructions,branch-misses,branch-instructions` over `prof enc 1 5` on both cells; the `scan_census` event rates for every branch's taken side; and `perf record -e ex_ret_brn_misp` sampling as a skid-independent cross-check of the region split (76.5 percent spine, 13.5 percent fill against the simulator's 58 and 20, agreeing within the sampling error). The simulator over-reads the hardware by 20 percent (12.66M against 10.51M), so the table below is share-ranked, not an absolute prediction.

Per-branch attribution, textreal 32 MiB level 1 bulk single-thread (12,655,180 simulated mispredicts over 155,412,992 branches). Executions are the branch instruction's own count per encode, so the two-branch lines execute once per pair for the first test and once per pair whose first test missed for the second.

| Region | branch | executions | mispredicts | share | taken side | class |
|---|---|---:|---:|---:|---|---|
| spine | hash fold `(m0 == 0) \| (m1 == 0)` | 7,644,618 | 3,279,962 | 25.9% | `m0` hit on 50.6% of pairs, `m1` on 25.7% | data-dependent |
| spine | accept `ml >= MIN_ML` at p0 | 2,624,460 | 917,345 | 7.2% | 61% of probes accept (0.310 of 0.506) | data-dependent |
| spine | back-ext p0, loop bound `start > anchor_idx && cand > cfl` | 3,450,948 | 790,353 | 6.2% | exits after 0-1 steps (0.43 bytes per emit) | data-dependent |
| spine | back-ext p0, byte compare `win[cand-1] == win[start-1]` | 3,716,640 | 617,809 | 4.9% | the step that exits the loop | data-dependent |
| spine | `if m1 == 0` | 1,827,483 | 497,477 | 3.9% | 25.7% of pairs | data-dependent |
| spine | accept `ml >= MIN_ML` at p1 | 1,333,345 | 480,329 | 3.8% | 57% accept (0.146 of 0.257) | data-dependent |
| spine | back-ext p1, byte compare | 3,010,809 | 467,332 | 3.7% | as p0 | data-dependent |
| spine | back-ext p1, loop bound | 2,192,296 | 201,235 | 1.6% | as p0 | data-dependent |
| spine | rep OR-fold `(a == 0) \| (b == 0)` | 5,187,110 | 54,405 | 0.43% | 1.2% of pairs | bias-dominated |
| spine | rep back-ext p0 / p1 | 74,419 / 4,617 | 18,823 / 2 | 0.15% | rep hits only | data-dependent |
| spine | `if rep1_armed` | 1,831,391 | 4,069 | 0.03% | 0.2% of pairs | bias-dominated |
| spine | `if m0 == 0` (disambiguation) | 3,440,754 | 4 | 0.00% | shares the fold's first test | layout-merged |
| spine | `while end - pos >= hash_read` back edge | 5,187,366 | 498 | 0.004% | 256 blocks | bias-dominated |
| spine | `if end - pos > hash_read` (pair length) | 5,187,110 | 38 | 0.0003% | tail share 0.000 | bias-dominated |
| spine | rep gate `if pidx >= rep[0]` | 5,187,110 | 1 | 0.00001% | always | bias-dominated |
| fill | rolled stride-2 loop `while p < end` | 7,112,039 | 1,552,031 | 12.3% | 5.5 inserts per call on the strided blocks | data-dependent trip count |
| fill | rolled pairs loop `while p < end` | 3,149,931 | 580,700 | 4.6% | 2.8 pairs per call on the dense blocks | data-dependent trip count |
| fill | parity peel `(end - p) & 1 == 1` | 639,275 | 302,272 | 2.4% | odd spans, about half | data-dependent |
| fill | `match_len <= 16` | 2,434,333 | 144,395 | 1.1% | 93.8% short | bias-dominated |
| fill | `p >= end` empty-span bail | 2,282,458 | 7,155 | 0.06% | rare | bias-dominated |
| fill | `covered_fill == Strided` | 2,282,450 | 839 | 0.007% | per-block constant | constant |
| fill | long path `hi <= insert_max` / `hi > lo` | 303,750 / 303,706 | 23 / 2 | 0.0002% | 6.2% of calls | bias-dominated |
| extends | `extend_match` asm loop exit | 19,032,772 | 1,550,533 | 12.3% | the match length | data-dependent |
| head tables | `insert_at` and the store path (inlined) | 14,684,829 | 699,007 | 5.5% | - | mixed |

Three readings decide the family. The fold is the largest single lump but its two branches are not a layout mistake: the second compare only runs when the first missed, and the first test doubles as the `m0`/`m1` disambiguation, whose own row costs 4 mispredicts because it is the same instruction. The accept tests and the backward-extension exits are the data's own entropy — 61% and 57% accept rates on a per-probe basis, and a backward run that averages 0.43 bytes per emission, i.e. a loop that exits on its first or second test. The fill's rolled loops are the third lump and carry a recorded price: the rolled form's store floor is what makes it cheaper than any fixed-count unroll (see the [matcher negative results](../negative/matchers.md#denseflat-covered-fill)).

The jsonreal contrast ranks the same branches at 3,981,357 mispredicts over 54,280,425 branches: fold 587,545 (28.7% of 2,048,666 executions), accept p0 111,648 (14.9% of 750,710), `m1` 43,050, accept p1 55,152, back-ext p0 129,531 + 94,455 and p1 63,764 + 24,912, rep fold 58,561, and the fill's `match_len <= 16` 207,496 (23% of its 901,183 calls, its 47% long-match share), parity peel 211,790 (46% of 456,406) and pairs loop 428,750 (17% of 2,524,413). The two real shapes rank the spine's fold first and the fill second; textreal's excess is volume, not a new site. What separates the shapes per position is the probe density: libzstd's fast loop pays 0.25 mispredicts per probed position because it probes every byte and its compare is taken about 12% of the time, while our miss ramp probes only where hits are likely and the fold is taken on 73% of pairs, i.e. a much more balanced decision at 1.42 per pair. The R130 geometry sweep already priced that dial: `miss ramp shift 1` reads textreal 279 against 248 MiB/s (+12.5 percent) for -5.37 points of level-1 ratio, far outside the 0.93-point budget.

The landed change is the backward extension as a word (`back_extend_len`, `hash.rs`, called at the four steady-body emit sites in `parse_fast.rs`). Every emission extends backwards into its pending literals while `win[cand-1] == win[start-1]`, bounded by the anchor and the candidate's own window floor; the byte loop paid three branch tests per step and a loop-exit for a run that averages 0.43 bytes on textreal. The helper reads the 8-byte words ending at both positions and takes the equal bytes as the xor's high-end zero bytes (`equal_tail_bytes`, the mirror of the existing `first_diff_byte`), which answers a run of at most 8 branch-free with `min(limit)`; a run that fills the word continues word-at-a-time, so the tiled text class's long runs pay an eighth of the byte loop's steps instead of a fallback. The `rep1`/`rep0` sites drop their dead `cand` update (the emission's `of_value` is 1, so only the match start moves).

Byte-identical by construction and measured: the bulk `dump --all-levels` over 42 frames, `dump --stream --all-levels` at `--workers 4` and `--workers 8` over 168 cells each, all `diff -r` empty, with the census event counts unchanged (5,187,110 pairs, 2,434,333 sequences, mean ML 9.57, extend 0.516/0.258, `back` 0.202, 12.7M covered inserts on textreal; 1,453,779 pairs / 901,183 sequences on jsonreal). Whole-payload callgrind on textreal: mispredicts 12,655,180 -> 11,832,413 (-6.5%), branches 155,412,992 -> 147,873,723 (-4.8%), instructions 1,583.57M -> 1,580.02M (-0.22%), spine self cost 455.53M -> 441.95M (-3.0%) and its mispredicts 7,354,977 -> 5,347,517 (-27%). `perf stat` medians of three alternating five-iteration passes, per encode: textreal branch misses 10.47M -> 9.74M (-6.9%), branches 200.2M -> 187.5M (-6.3%), instructions 1611.3M -> 1607.8M (-0.2%), cycles 707.5M -> 693.7M (-2.0%); jsonreal misses 2.85M -> 2.73M (-4.2%), instructions 535.2M -> 540.5M (+1.0%), cycles 214.9M -> 215.7M (+0.4%). Gungraun 1 MiB slices: json.fastest 31,182,868 -> 30,904,994 (-0.89%), text.fastest 16,445,619 -> 16,897,880 (+2.75%), skewed 8,798,976 -> 8,810,566 (+0.13%), random and zeros unchanged. The synthetic text cell's increase is the prologue's fixed cost against a parse whose emissions are 1/32 of textreal's while its backward runs stay short; the 32 MiB textreal cell, where the mispredicts are actually paid, reads -0.22 percent.

Locked position-balanced interleaved A/B against the base build, one core, eight rounds a side at a 250 ms cell budget, medians of `matrix --mode enc-st --parallel 1` over the four shapes at levels 1, 3 and 9: jsonreal.fastest 866.5 -> 871.5 MiB/s (+0.6 percent, x 1.2970 -> 1.2895, per-round x 1.294-1.486 against 1.281-1.293) and textreal.fastest 249.5 -> 254.0 (+1.8, x 1.8205 -> 1.7860, 1.806-2.003 against 1.768-1.795), with every control inside its own overlap: json.fastest 672.5 -> 676.0 (+0.5, x 1.2280 -> 1.2220), text.fastest 13533 -> 13530 (x 0.6180 -> 0.6175), the fast row -0.9 to +0.3 percent (x -0.6 to +0.6), the balanced row 61.0 -> 61.0 on textreal and 217.5 -> 219.0 on jsonreal, and the libzstd column flat on every row. The host was carrying co-tenants in this session (the base side's own x range reaches 2.003); an earlier eight-round session of the same family read +2.7 and +4.4 percent wall at x -2.7 and -4.0 with the controls flat, so the two sessions agree in direction and the per-round ranges are disjoint against the base in both.

### The level-1 hash probe's accept-bar fold (R135)

R133 named the row's remaining branch lumps and left the reopen condition that a form would have to lower the mispredicts without adding a branch to the loop. The hash probe's accept test (`ml >= MIN_ML`, taken on 61 percent of p0 probes and 57 at p1) and the byte-5 class behind its reject band are that condition's biggest single target: R133's dense 6th-byte pre-validation proved the reject band is exactly the probes the bar declines, then lost the cell on the guard's own branch (+5.11 percent whole-encode instructions). This lane resolves the predicate inside the probe fold instead, so the bar becomes a compile-time implication and the accept branch disappears.

Mechanism. Both positions' candidate compares are the same `xor` word the fold already tests, so the fold now requires the accept bar's bytes: `m = (cand == idx) as u64 | ((read8(win, cand) ^ v) << (64 - 8 * MIN_ML))`. The shift leaves exactly the bar's `MIN_ML` bytes in the word (6 on the stock scan, 4 on the small-wide row), so `m == 0` means the candidate is live and its forward extend is at least `MIN_ML` long. A candidate the fold admits therefore always clears the bar, and both hash sites drop the `ml >= MIN_ML` test; the 4-byte compare it replaces covers fewer bytes. The tail pair, the rep probes and the repcode chain keep their `MIN_MATCH` tests (a rep compare is 4 bytes wide and stays so), and the armed rows' gap clamp cannot shorten an admitted run: the loop bar keeps `end - pos >= HASH_READ`, i.e. at least 7 bytes ahead at the second position, and the extend only grows `ml`.

Byte identity is by construction and measured. The reject band the fold now declines before its extend call was already declined by the bar: a 4-byte compare that stops at byte 5 caps `ml` below 6 whatever the extend does, so admitting it could not change the emission, the extend is pure, and the table writes happen before every probe. The p1 probe of a pair whose p0 was declined on byte 5 runs exactly as before, because the fold's fired set is only read for `m0`/`m1` disambiguation (a 4-byte p1 hit that fails byte 5 was declined by the bar in the old code too). Gates: the 42-frame bulk ladder, the 168-cell stream ladder and the bulk mt4 grid (42 cells) all `diff -r` empty, every corpus shape xor-equal at level 1, and the four suites plus doctests green (623 nextest debug, 330 no-default-features, 618 release, 623 paranoid). The reject band's own share of the extend calls is R133's measurement: 39.8 percent on textreal (4.02M to 2.42M) and 17.3 percent on jsonreal (1.00M to 0.83M).

Whole-payload callgrind, one `prof enc 1 1` pass per binary on 32 MiB textreal/jsonreal at level 1 bulk single-thread: textreal instructions 1,580.3M -> 1,565.4M (-0.9 percent), branches 147.9M -> 136.4M (-7.8), mispredicts 12.20M -> 8.83M (-27.6), of which the fold 3.25M -> 2.74M, the two accept tests 1.42M -> 0, and the forward extend asm 1.88M -> 1.40M; jsonreal instructions 526.0M -> 532.9M (+1.3), branches 53.1M -> 51.3M, mispredicts 3.69M -> 3.40M (-7.7), of which the accept tests 0.11M -> 0 and the extend asm 1.15M -> 1.03M. `perf stat -e cycles,instructions,branch-misses,branches`, one pass over `prof enc 1 5`, per encode: textreal cycles 693.8M -> 587.5M (-15.3), instructions 1607.7M -> 1592.5M (-0.9), branch misses 9.68M -> 6.96M (-28.0); jsonreal cycles 214.7M -> 205.8M (-4.1), instructions 540.4M -> 547.1M (+1.2), branch misses 2.71M -> 2.35M (-13.3). The extend call saving carries the cell beyond the branch delta: the declined probes no longer pay a 27-byte asm compare.

| cell | metric | base | fold | delta |
|---|---|---:|---:|---:|
| textreal | cycles per encode | 693.8M | 587.5M | -15.3% |
| textreal | branch misses | 9.68M | 6.96M | -28.0% |
| jsonreal | cycles per encode | 214.7M | 205.8M | -4.1% |
| jsonreal | branch misses | 2.71M | 2.35M | -13.3% |

Locked position-balanced interleaved A/B against the base build, one core, eight rounds a side at a 250 ms cell budget, medians of `matrix --mode enc-st --level 1,3,9 --parallel 1`: textreal.fastest 253 -> 301.5 MiB/s (+19.2 percent, x 1.7790 -> 1.4975, ranges 299-304 against 252-257) and jsonreal.fastest 864 -> 918.5 (+6.3, x 1.2930 -> 1.2160, 901-929 against 829-868), with text.fastest 307 -> 340.5 (+10.9, x 1.6190 -> 1.4550) and json.fastest 669 -> 677 (+1.2, x 1.2210 -> 1.2060). The controls sit inside their own overlap: the fast row reads json +0.7, text +0.3, skewed +1.0, random +1.7, zeros +2.2, jsonreal +0.4 and textreal 0.0 percent in a second six-round pass, and the balanced rows read -2.1 to +1.7 percent at their recorded spread. A third pass over levels 1, 9 and 13 at 150 ms reads dll100.fastest 528.5 -> 578 (+9.4), skewed.fastest +1.7, random.fastest -1.7, zeros.fastest -0.2 and the best and balanced rows inside +/-3 percent. The trust pass on the fast row (six rounds, `--level 3` over all seven shapes) reads +0.0 to +2.2 percent, so the shared `push_seq_packed` stays untouched by the row-1 win.

The next lever this attribution leaves is the emit tail: `push_seq_packed`'s `ll == 0` test is a 50/50 branch worth 0.92M mispredicts on textreal and 0.15M on jsonreal, and its 8-byte literal store can carry the empty run branchlessly (a store of the anchor word plus `publish_len(end + min(ll, 8))` inside the block's established overrun reserve). Priced at 2.3 and 1.2 percent of the two cells, it is below this round's bar and is filed as todograph item `fastest-emit-tail-branch`. The extend chunk width is the other: the forward asm compare's loop exit is 1.50M textreal and 1.03M jsonreal mispredicts at 8 bytes per step, and a 16-byte first chunk would trade `p(ml >= 8)` entropy for `p(ml >= 16)` at 2 extra uops per call, which the short-match textreal cell cannot fund (its extend calls average 7.67 bytes). Both are in the [matcher negative results](../negative/matchers.md#the-level-1-hash-probes-pre-validation-forms-r135).

Reproduction. `cargo build --release -p zstdx-bench` on both trees, then `prof enc 1 1 bench/corpus/<shape>.raw` under `valgrind --tool=callgrind --dump-instr=yes --branch-sim=yes` with `callgrind_annotate --inclusive=no --show=Ir,Bc,Bcm`, and `perf stat -e cycles,instructions,branch-misses,branches` over `prof enc 1 5`; the A/B is `matrix --mode enc-st --level 1,3,9 --shape jsonreal,textreal,json,text --parallel 1 --budget-ms 250` on one pinned core under the exclusive machine lock, alternating base and fold binaries per round.

### Where the cycles go

A branch and cycle attribution on json.raw 32 MiB solo used perf stat, branch-miss and cycle sampling, and a counter build for event rates. Each encode carries 2.22M branch misses, 2.0% of 108.8M branches and about 12% of 281M cycles at roughly 15 cycles per miss. Cycles split into scan 52.8%, `insert_covered` 18.2%, `encode_sequences` 13.3%, bit-writer 4.3% and table choose 2.2%. The scan's instruction profile is flat after the fold, with a maximum of 2.3% at a spill store on the fold's input. Mispredicts split into `insert_covered` 26% to 28%, with the pairs-loop exit at about 12%, the 16-byte-or-less versus anchor split at about 2.3% and the parity peel at about 1.3%, the hash-compare fold at about 12%, `extend_match` exits at 2% or less each, and the rest below 1.5% per branch across the rep prefilter fold, m0 disambiguation, `ml >= 6` gates, backward-extension loops, `rep1_chain`'s break and `push_seq_packed`'s branches.

Event counts per encode are 2.35M pair iterations, the fold taken 1.32M times at 56%, m0 validating 1.10M at 47%, m1-only hits 0.37M at 16%, the rep prefilter firing 455K at 19%, hash-probe extends 1.47M of which 1.09M pass `ml >= 6` and 1.08M emit, leaving 26% rejects in the weak-validation band. The dense json scan is hit-path-dominated: over half of all pair iterations run the full extend, gate, backward-extension, bar and emit sequence, so it is not a miss loop. The one removable lump was the fill's branch structure, and its harvest is measured out: a fixed-count `DenseFlat` fill was falsified the same day at -7.9% misses for +7.9% instructions because the store floor protects the rolled loop, as recorded in the [matcher negative results](../negative/matchers.md). The current dense body's own event rates and the landed harvest of its reject band are in [dense-block instantiation](#dense-block-instantiation).

### Table size

The table geometry sweep covered hash_log 13, 14 and 16 against the landed 2^15, using same-session solo perf stat, an interleaved matrix and deterministic sizes. Each build was identical except the `HASH_LOG` constant, which keys the row, the initial allocation and the dense-body const-log instantiation together. Json gets denser and faster as the table shrinks because near-field repeats ride the newest-wins proximity bias: 2^14 gave 5,250,281 to 5,241,622 bytes, down 0.16%, at 5.6% fewer cycles, wall 602 to 637 MiB/s (x1.424 to 1.337), mt8 3727 to 3936 and 1% to 2% on the small band. 2^13 gave -0.35% at 8.7% fewer cycles, wall 662 at x1.297 and mt8 +9.1%. Text's unique tiles and dll's far twins die to slot overwrites: text +2.16% and +5.99%, with the +0.09% zstd-1 parity flipping to -2.03% at 2^14, and dll100 moving 48,815,803 to 50,962,327 to 52,156,684, up 4.41% and 6.85%. 2^16 inverts the trade: text -1.06%, dll100 -2.40% and json +0.07%, at 6.5% more json cycles and 7.0% more dll cycles, wall -6.1% and mt8 -5.0%. All three alternatives lose on the size axis, and dll100's +4.41% is ten times the fill-thinning precedent's rejected +0.46%. The gain and loss split cannot be gated by parse statistics because json and dll sit in the same dense band and only text's alphabet separates. 2^15 is the ratio-chosen optimum, and the tier's residual json deficit is the per-event instruction volume of that choice, recorded in the [matcher negative results](../negative/matchers.md).

The sweep's json half landed on 2026-10-30 as a gated dense-geometry instantiation. The covered-symbol bar already isolates the json class, so the dense body's const row scans a 2^13 geometry (`DENSE_HASH_LOG` in `gates.rs`) over the unchanged 2^15 allocation: the scan and its covered fill touch only the low 2^13 slots, while the row, the plain body, the dictionary fills and the allocation stay stock, and dictionary frames keep the row geometry because their content was indexed under it. The table writes that target the upcoming scan follow its instantiation through `fast_fill_log` — the gap fill, the strip fill and the RLE insert — with the strip fill reading the verdict the previous block left behind, which is exactly what the job's first block consumes, so their candidates stay visible at the smaller log. Every frame and job pays one plain head block at the row log, so the readings sit just off the sweep's uniform-table numbers.

Landed numbers, interleaved rounds per side against the base build over three sessions: json.fastest bulk single-thread moved 5,250,281 to 5,232,221 bytes, down 0.34%, with wall 574 to 628 MiB/s at x 1.450 to 1.350 on the tightest pair (575-581 to 615-637 across the other clean rounds), and mt8 moved 5,271,357 to 5,256,354 at wall 3352-3408 to 3513-3709 MiB/s, x 1.16-1.23 to 1.03-1.10. The stream dump's four json l1 cells all shrank, by 0.25% to 0.34%. Text fastest read 11.5-11.9 to 11.8-12.0 GiB/s and dll100 fastest 470-475 to 471-476 MiB/s, both with byte-identical output; json 64K and 256K stay byte-identical (a 256 KiB payload never gates) and json 1M read 168,664 to 168,447. The 120-cell ratio sweep moved exactly the four json.fastest cells at geo-mean +8.70%, and the full-ladder bulk and stream dumps moved only the json l1 cells.

### Per-event instructions against libzstd

A json 4 MiB level 1 comparison used callgrind `--dump-instr` with per-basic-block attribution, comparing the scan function plus `insert_covered` against `ZSTD_compressBlock_fast`, with event rates from instrumented builds of both sides. Ours runs 298,544 pair iterations, the fold taken 163,935 times, m0 137,407 and m1-only 148,808, with 192,147 emits: rep0 at p0 56,249, hash0 105,749, rep1 at p1 54 and hash1 30,095, plus 18,129 rep1-chain steps. Libzstd runs 424,793 iterations, 62,010 rep hits, 129,037 hash hits and 12,866 repchain steps. Both sides emit about 191-192K sequences over the same bytes, and ours uses 30% fewer pair iterations from the dense-mode stepping.

The whole encode is 121.46M instructions against C's 76.27M, and the sides split oppositely. Matcher plus fill is ours 90.98M, split into dense scan 62.43M, `insert_covered` 24.29M and plain startup 4.25M, against C's 40.38M, a 2.25x difference. The entropy side is ours 29.4M against C's 35.9M at 0.82x, where `encode_sequences`, the bit-writer and table choose win. The dense scan's 62.43M splits into pair-fixed probe machinery about 14.1M at 23%, from two hash5 probes, two read8s, two pack and store pairs, the m compares and bounds, at about 51 instructions per pair against C's 34, the resolve closure twice plus the OR-fold 8.07M at 13% as the single largest block with 44 instructions executed 224,184 times, miss-ramp rejoin 3.7M, post-probe rejoins 3.5M, forward and backward extends 6.7M, the dense bar plus `pays_for_offset_lit` 3.5M, and emit sites plus `rep1_chain` 7.5M. Per pair, ours runs 209 instructions against C's 95, and C walks 1.42x the pairs for the same output.

The resolve block is large because the u64 distance, reach and `(pos - win_base) - dist` chain carries window-base, max-window and previous-pointer spill reloads on the candidate load's address chain. C pays about 6 instructions per position in u32 index space. Both structural levers off this table are falsified, the u32 index-space resolve measured the same day and the register-removal class of incremental index and position cursors measured on 2026-09-23. The index forms trade the base's free position low half at the stores and resolve, one `sub` for the index at addressing, for a spilled `win_base32` reloaded every pair plus LEA rebuilds, as recorded in the [matcher negative results](../negative/matchers.md). The per-event excess is the closed price of the 2^15 newest-wins geometry.

### The scan's dispatch-slot regime

A 2026-11-03 top-down pairing asked whether the tier's json residue sits in the deep walk's regime, where instruction cuts buy near-zero cycles, or in an issue-bound regime where they convert at the dispatch rate. The vehicles were `prof enc` on json 32 MiB against the zstd crate's bulk loop, both with a fresh context per iteration, one pinned core, 40 iterations per side, and the AMD dispatch-stall counters (`ex_ret_ops`, `de_no_dispatch_per_slot.*`).

| metric per encode | zstdx | libzstd 1.5.7 |
|---|---:|---:|
| wall | 633-639 MiB/s | 837-846 MiB/s |
| cycles | 268.1M | 203.8M |
| instructions | 1043.2M | 615.3M |
| IPC | 3.88 | 3.02 |
| dispatched ops, 6-wide utilization | 1029.2M, 64% | 624.7M, 51% |
| backend-stall slots | 201.3M, 0.75/cycle | 239.7M, 1.18/cycle |
| frontend no-op slots | 192.4M, 0.72/cycle | 174.5M, 0.86/cycle |
| branch misses | 2.00M | 1.53M |
| L1 load misses | 8.4M at 2.8% | 12.9M at 4.9% |
| L2 misses | 0.10M | 0.20M |

The scan symbol (the dense const-log `start_matching_fast`) holds 145.7M cycles against 537.1M instructions, IPC 3.68 at 61% utilization, losing 0.63 backend plus 0.71 frontend slots per cycle. `insert_covered` holds 70.9M against 248.4M at IPC 3.49, and the entropy side runs at IPC 5.58. Libzstd's `ZSTD_compressBlock_fast` holds 127.4M cycles against 332.1M instructions, IPC 2.61 at 43% utilization, losing 1.13 plus 0.95 slots per cycle. Neither loop misses L2 at this shape, so the walk's miss stream is absent on both sides and L1 misses sit at half of C's rate.

The ruling: the dense scan is not walk-class. C's scan is the more stall-bound loop of the pair, so our 1.62x scan instruction excess yields only 1.14x scan cycles and the whole-encode instruction excess of 1.70x yields 1.32x cycles. Our scan dispatches 78% of its slots, loses 22% to explicit stalls, and pays about 11% of cycles in mispredict recovery. A 20% scan instruction cut projects to about minus 29M cycles, minus 11% of the encode, if the stall structure holds constant, and the walk's zero-conversion regime is excluded by the dispatching share. The projection needed a measured cut to pin the real rate, and the two probes of that round measured it from both sides: a hand-written resolve+fold asm island and a profile-guided relayout both failed to move the tier, recorded in the [matcher negative results](../negative/matchers.md). What remains open is the whole-loop kernel form, which owns the emit and `rep1_chain` paths instead of routing around them.

### Scan capture and replay

The whole-loop question needed a cheap trial vehicle, so a capture hook after the `job_trace` pattern landed behind the same feature: `ZSTDX_SCAN_CAPTURE=<path>,<pos_threshold>,<max_records>` arms at the first `start_matching_fast` entry at or past the threshold, and every following fast-scan block becomes one record. The record holds the block's full entry state — the window slice, the head table, the cursor, repcode, seed, ramp and covered-fill state, the instantiation flags — and its full result: literals, packed sequences, the post table and the post driver state. Single-threaded encodes only, since pool workers would interleave records.

The replay side is out-of-tree scratch: restore the entry state, re-run a copy of the steady single-segment body over it, and require the copy to reproduce the recorded literals, sequences, table and state bit-exactly. That gate caught two transcription bugs during the build, a wrong accept bar on the armed second-position rep probe and a missing pre-store read order, so it has teeth. Captures exist for json at 8 and 24 MiB windows, text and skewed, eight blocks each. Verify plus timing runs in about a second per capture, and the default build compiles none of it.

The captured streams also give clean event-rate coverage for the dense body, measured over 77.6K pairs at 13.5 positions per pair on json: the rep fold fires its first-position hit on 19.2% of pairs and 19.3% emit, the first position validates its hash candidate on 38.3% and emits on 32.3%, the second validates on 10.7% and emits on 9.9%, and 38.5% of pairs take the miss path.

The same harness timed the whole-loop kernel's upper bound, and the table is the R94 input. The spine column replaces the pair-fixed spine — both loads, hashes, pre-store table reads, newest-wins stores and both resolve+fold terms — with one asm block; the prefilter column adds the rep OR-fold as a second block. Everything else, the extends, the bar, emit and `rep1_chain`, stays shared Rust calling the same helpers.

| capture, 8 blocks | rust tsc/pos | spine asm | spine + prefilter asm |
|---|---:|---:|---:|
| json 8 MiB window | 3.2-4.6 | -5.2% | -0.7% |
| json 24 MiB window | 4.7 | -6.2% | -1.6% |
| text rep-chain blocks | 0.08 | -0.0% | -0.2% |
| skewed miss blocks | 0.05 | -5.7% | +13.9% |

The absolute tsc/pos swings with the machine's frequency drift, but the interleaved ratios are stable to a tenth of a percent within a binary. The buy saturates at the spine: 5-6% of the replayed scan on probe-mix and miss-path blocks, nothing on rep-chain blocks where the spine runs once per block. Extending ownership to the prefilter gives the entire buy back on json and turns negative on skewed, because the second per-pair block boundary costs more marshaling than the prefilter's arithmetic saves. The scan symbol holds 54% of the tier's json cycles, so 5-6% of the scan projects to about 3% of the encode. The verdict and the falsification are recorded in the [matcher negative results](../negative/matchers.md). R156 lane A reread the harness on the plain real-corpus captures with a whole-loop kernel that owns the emission fast path, in [the whole-loop kernel profile](#the-fastest-rows-whole-loop-kernel-profile-r156-lane-a).

### Fast-row stream coordinates

`pack_pos` stores `abs as u32 + 1`, so once a stream passes 2^32 positions every in-window candidate rebuilds a distance of 2^32 or more and the u64 resolve rejects the whole table. Past 4 GiB the ratio collapses to repcodes only. A 6-GiB streamed token replay produced 3.46 GB broken against about 1.24 GB fixed, with the rate tripling past 4 GiB, and the output stayed decode-valid throughout, so the defect is ratio-only.

The fix uses the loops' coordinate purity. Every window index derives from `pos - win_base` and every table entry from scan positions, so a `fast_shift` field rebases the whole domain at the parse interface. Entries store `abs - shift`, and the loop text, its codegen-visible arithmetic and the u64 resolve are untouched. Libzstd's reference design sidesteps the class entirely with window-relative positions that are never truncated. Strip fills through `LdmStripFill::Ingest` set `shift = strip base`, and the rebased MT jobs inherit their entries against the job's strip base, while defer and windowed fills leave the shift and the scan-side trigger re-anchors. The trigger rolls the epoch in `start_matching_codes` at `pos - shift > FAST_EPOCH_SPAN` (2 GiB): it clears both tables and sets `shift = win_base.max(pos - SPAN)`. The cleared entries are beyond every strategy's reach, with reach at most `max_window` and far below the span, so no candidate is lost, and a job more than 2 GiB past the last anchor loses only its first block's prefilled candidates. Two regimes exist: `shift <= win_base` is a pure numeric rebase, and `shift > win_base` is the borrowed giant window for bulk one-shots past 2 GiB, where the window slices forward and `win_base_local = 0`.

Gates are a translational-invariance unit test that parses sequence streams at base `(1<<33)+12345` and at base 0 for fast and dfast, a 6-GiB streamed token-replay integration test for ST Fastest, Fast and MT Fastest under a 2 GiB bar, a full-ladder dump, 310 tests and 30 libzstd CLI roundtrips. Cost, measured with gungraun against the base build, re-rolls the scan functions' register allocation at byte-identical output: fastest json, skewed, random and zeros stay at ±0.05% and text moves +0.54%, while fast json +0.68%, text +0.73%, skewed +1.98% and random and zeros stay flat.

A follow-up that maintains `shift <= win_base` by re-anchoring the window at epoch advance, folding the entry's saturating rebase and the sliced-window base, was measured out the same day. The fold is byte-identical and re-rolls the allocation again: fastest json -1.57% and text +1.91% instructions, fast rows -0.1% to -0.24%, net -0.4% with one real loss cell. The folded arithmetic is per-block prologue at about 0.001% of executions, not the live cost the original paid, so the two-regime entry form is the closed price, recorded in the [matcher negative results](../negative/matchers.md). That entry also records that the giant-window regime is defensive only, because no reachable caller adopts a window above 2 GiB.

### Dense-block instantiation

The tier has a second `const DENSE: bool` instantiation of `start_matching_fast`, selected per block from the previous block's parse. Dispatch keys on a `ScanDensity` field alongside `RampGate`, so four function instantiations exist. A block enters dense mode when it has at least 512 sequences, fewer than 4 literal bytes per sequence, and a fed-back literal table covering fewer than 32 symbols. The alphabet arm is load-bearing because parse statistics do not separate the classes: text's four match-dense blocks carry 99.5% of its sequences and overlap json's sequence band at 2133-9420 against 6560-6799 and its average literal-length band at 1.37-2.64 against 2.60-2.83. A statistics-only gate either leaks text, changing output and damaging the stepping, or excludes json. The literal alphabet separates them, with json at 11-25 symbols and 3.47 bits per byte, text's dense blocks at 78-83 symbols and 5.4 or more, and dll's sparsest statistics-passing block at 43, so the bar sits mid-gap.

The dense body hosts three levers that stay falsified or vetoed as unconditional forms, plus the 2^13 table geometry above. The fed-back-literal-price acceptance bar uses `dist >= 1024` as a pre-gate and `pays_for_offset_lit` after backward extension at both hash probes, declines fall through to the remaining probes and feed the miss ramp, and prices come from `note_literal_costs`, which already fires for the fast tier with a flat-4 default at frame and job starts. Miss-run stepping doubles the pair advance once `miss_count > 3`, one full missed pair. The plain instantiation's body is source-identical with the levers folded out.

Results: json.fastest size fell 3.91%, 3.83%, 3.67% and 3.34% across bulk single-thread, stream single-thread, bulk MT and stream MT, with bulk single-thread moving 5,466,381 to 5,252,606. The 32 MiB wall moved 559 to 590 MiB/s over three interleaved rounds, x1.528 to 1.443, and json-1M fell 2.72% at 608 to 630 MiB/s, x1.425 to 1.374. Json 4K and 64K are dormant at ±0.5% because single-block payloads never gate. Everything else is byte-identical: the 120-cell ratio sweep moved exactly the four json.fastest cells, the full-ladder corpus dump moved only json.l1, dll100 l1 and l3 emitframes are bit-equal, and dll100 fastest wall is flat at 358 MiB/s with the output xor-equal. The bar alone is -1.35%, reproducing the negative entry's number, stepping alone is -3.16%, and the combined form is -3.91%, so the levers stack. The step threshold's size response is non-monotone trajectory chaos, recorded in the [matcher negative results](../negative/matchers.md). Text.fastest pays -1.8% wall at byte-identical output from the plain instantiation's placement in the doubled-code binary, inside that cell's documented ±3% to 8% band, and the placement was not chased.

A 2026-10-31 decomposition refreshed the body's own state after the 2^13 geometry landed, with per-address callgrind attribution on the json 1 MiB fastest cell and a counter build for event rates. The encode reads 33.46M instructions, split into the dense scan at 14.06M (42%), `insert_covered` 6.18M, the plain head block and startup 4.74M, and the entropy side about 8.0M. Inside the scan the extends cost 14% (the phase-proof asm loop at 8.4% plus its entry and tail), the pair-fixed prep block about 23% at roughly 55 instructions over 58.1K pairs per MiB, register spill traffic about 16% at the loop head, the emit sites plus `rep1_chain` about 11%, the rep prefilter about 11% and the resolve-plus-fold about 11%. Event rates over 32 MiB: 2.42M pairs, 1.95M reaching the hash resolve (the rep probe emitted on the rest), the fold taken 57%, m0 validating 49% with 83% of its extends emitting, m1 extends at 279K with 88% emitting, the rep0 probe extending 464K times and never missing the `ml >= 4` bar, and 21% of pairs paying the doubled miss advance. The hash-probe reject band is exclusively ml 5: an ml-4 outcome requires a hash5 collision surviving the 4-byte prefilter, and none occurred, so byte 5 is the only byte whose mismatch caps the extend below the `ml >= 6` bar.

That band is harvested by the fourth dense lever, a 6th-byte pre-validation before both hash-probe extends. A differing byte 5 caps the extend below 6 whatever byte 4 does, so the gate would reject the outcome anyway and skipping the extend call is byte-identical by construction; the guard folds to the unguarded body when `DENSE` is false, and a debug assert pins that dense dispatch never pairs with the `MIN_ML 4` small-wide bars. Gungraun read json.fastest 33,455,769 to 33,383,785 instructions, -0.22%, with text, skewed, random and zeros exactly unchanged, so the plain body's codegen is untouched. The 30-cell bulk and 120-cell stream dumps are byte-identical, and the locked wall A/B over three alternating rounds per side read json fastest single-thread at 631 to 629 MiB/s medians, mt8 at 3683 to 3663, and dll100 fastest at 485 to 498, flat within noise as expected at this instruction delta. The deferral of the second-position resolve, the same decomposition's other candidate, re-rolled the loop's registers and lost, recorded in the [matcher negative results](../negative/matchers.md).

### Table allocation and hash-log instantiations

The fast, dfast and chain strategies originally held their head table and second table in two `Vec<u32>` allocations. The dfast steady loop paid both pointers' registers and their per-iteration spill reloads, callgrind-attributed as the `0x80` and `0x88(%rsp)` loads at the loop head and rep probe. One `tables` buffer now splits at `second`, with `[heads][second]`. Keep and refresh semantics across level switches are preserved exactly: kept heads with a resized second table use `truncate` and `resize` so only the new tail is zeroed, which is the old fresh-second-table behavior, and any heads-size change reallocates the whole buffer like the old two-allocation drop. In `start_matching_dfast` the split is the row's const log for instantiated rows, so the small table's accesses lower to displacements at `0x80000(%rsi,%rax,4)` and the loop's table state is one base register. Callgrind on dll4 measured the fast scan 145.22M to 136.55M instructions, down 6.0% and at 1.350x C's `ZSTD_compressBlock_doubleFast`, and the whole encode 205.9M to 197.2M at 1.099x C. Fastest moved 80.82M to 80.42M, down 0.5% as a layout side effect. Interleaved wall over four runs moved dll100 fast 383.5 to 387.2 MiB/s, fastest 370 to 373.5, text.fast +2.2% and skewed.fast +3.8%, with json and skewed fastest inside noise. The wall conversion is bounded by dll's 1.72 L1-miss per byte floor because the removed reloads were L1 hits. Output is byte-identical everywhere, gated by the full-ladder dump, dll100 l1 and l3 single-thread plus l1 and l9 bulk-MT emitframes, a 120-cell sweep diffed against a baseline-build sweep, and 199 plus 7 plus 16 tests. The steady loop still reloads the one base twice per miss iteration, so the register famine is reduced and not gone.

The fastest scan still carried its hash log as a runtime register with a per-position `shr %cl` and `(-log)&63` precomputed in the preheader after the dfast const-log landing treated only the fast tier. Instantiating `HASH_LOG` 15 as a const parameter removes the register and makes shifts immediate. The result is a per-body register-allocation re-roll. The dense body's roll landed well with json4 fastest scan 64.23M to 62.04M, down 3.4%, whole call -1.8%, wall parity, while the plain body measured dll4 80.82M to 81.94M, +1.4% at wall parity, because the freed register was consumed elsewhere. The dispatch therefore instantiates the const row only for `ScanDensity::Dense` blocks of full-row inputs where `params.hash_log == HASH_LOG`, and the plain body keeps the runtime-log form with dll4's scan instructions bit-identical at 80,817,944. Output is byte-identical under the full-ladder dump and dll100 l1 and l3 emitframes.

Dropping the dead mask in `hash5_log`, `hash_at_log` and `hash8_at_log` removed a provable no-op. `>> (64 - log)` already leaves exactly `log` bits, so `& ((1 << log) - 1)` is dead, but with a runtime `log` LLVM cannot prove it and rebuilds the mask as `mov -1; shl cl; not; and` per hash. The mask hoists out of the steady scan loops but is rebuilt per call inside an outlined body, which the chain walk paid every search. Dropping the AND is byte-identical by construction and gated by the full-ladder dump. Gungraun measured fastest json and text at 5.2% and 6.4% fewer instructions, fast at 4.2%, 7.5% and 6.1% on json, text and skewed, balanced at 6.1%, 5.9% and 0.6%, and opt and ultra at 0.1% or less.

The output bitstream uses u64-spelling bit writes, described on the [encoding page](encoding.md). Final ratio on json is 6.15 against zstd-1's 6.11.

### Level-1 real-shape scan census

The R129 decomposition read jsonreal.fastest at 856 against 1121 MiB/s (x1.309) and textreal.fastest at 246 against 450 (x1.829) while the same code reads synthetic text at x0.56 and synthetic json at x1.33. This census paired the scan's event counts with callgrind self-instruction attribution against libzstd's `ZSTD_compressBlock_fast` on all four shapes at level 1, bulk single-thread, 32 MiB inputs: jsonreal and textreal from `bench/gen_real.sh`, json and text from `bench/gen_corpus.sh`. It is probe-only; no encoder path changed.

Event counts per encode (the `scan_census` counters, 32 MiB input):

| Cell | pairs | positions | sequences | mean ML | mean LL |
|---|---:|---:|---:|---:|---:|
| jsonreal | 1,453,779 | 2,907,302 | 901,183 | 34.25 | 2.98 |
| textreal | 5,187,110 | 10,374,220 | 2,434,333 | 9.57 | 4.22 |
| json | 2,436,815 | 4,873,373 | 1,652,431 | 17.28 | 3.03 |
| text | 43,312 | 86,489 | 28,376 | 621.65 | 1.93 |

The sequence counts and means reproduce `seqstats` exactly on jsonreal and textreal, which is the census's own correctness gate.

Probe rates per pair, and per-event work:

| Cell | rep gate | rep fold | hash probe p0 | bar/emit p0 | hash probe p1 | emit p1 | extend p0 calls | mean extend p0 | extend p1 calls | mean extend p1 | back-extension bytes | scan inserts | covered inserts/seq | covered bytes/seq |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| jsonreal | 1.000 | 0.046 | 0.516 | 0.441 | 0.127 | 0.094 | 0.554 | 29.40 | 0.130 | 23.95 | 0.168 | 2.000 | 5.87 | 34.25 |
| textreal | 1.000 | 0.012 | 0.506 | 0.310 | 0.257 | 0.146 | 0.516 | 7.67 | 0.258 | 7.10 | 0.202 | 2.000 | 5.22 | 9.57 |
| json | 1.000 | 0.198 | 0.332 | 0.331 | 0.102 | 0.101 | 0.524 | 16.25 | 0.103 | 20.50 | 0.221 | 2.000 | 9.45 | 17.28 |
| text | 1.000 | 0.028 | 0.626 | 0.474 | 0.206 | 0.137 | 0.653 | 621.72 | 0.206 | 9.76 | 0.189 | 2.000 | 7.65 | 621.65 |

The rep gate is the window-bound prefilter, the fold is the OR-folded repcode hit, `p0`/`p1` are the pair's two positions, and the extend columns count extend calls per pair with their mean forward length. Synthetic json is the only cell running the dense const-log instantiation (21.2 percent of its pairs take the doubled miss step, its fold fires on 19.8 percent against textreal's 1.2); the other three run the plain body. Insert volume is the scan's own head-table stores (2 per pair) plus the covered fill's, 10.4M scan stores and 12.7M covered stores on textreal.

Callgrind self-instruction totals per encode, in M Ir. Ours is the `start_matching_fast` function split by inlined source file, `fill` is the outlined `insert_covered_fast`, `entropy` is the encode-sequences, bitwriter and table-build side:

| Cell | spine | core arithmetic | hash/load primitives | of which extend | of which hash5 | head table + emit | pack | rep history | scan | fill | entropy | encode total |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| jsonreal | 124.62 | 61.92 | 69.80 | 61.08 | 15.70 | 42.11 | 17.22 | 4.83 | 320.49 | 61.99 | 143.01 | 536.76 |
| textreal | 475.39 | 205.67 | 179.63 | 148.50 | 44.82 | 128.71 | 44.81 | 16.11 | 1050.32 | 175.32 | 388.84 | 1643.41 |
| json | 234.64 | 119.90 | 92.22 | 77.59 | 32.70 | 85.99 | 29.86 | 6.98 | 569.60 | 156.12 | 227.19 | 981.20 |
| text | 3.86 | 1.91 | 16.93 | 16.67 | 0.51 | 1.33 | 0.47 | 0.16 | 24.66 | 2.38 | 4.23 | 41.27 |

Libzstd, same inputs, its body and its `ZSTD_count`/`ZSTD_count_2segments` extends:

| Cell | body | extends | scan | entropy | encode total | total Ir/byte ours | total Ir/byte libzstd |
|---|---:|---:|---:|---:|---:|---:|---:|
| jsonreal | 125.63 | 91.79 | 217.42 | 154.11 | 408.59 | 16.0 | 12.2 |
| textreal | 423.10 | 203.99 | 627.09 | 419.26 | 1103.70 | 49.0 | 32.9 |
| json | 202.47 | 134.91 | 337.39 | 261.66 | 647.37 | 29.2 | 19.3 |
| text | 3.39 | 35.18 | 38.57 | 5.67 | 63.12 | 1.2 | 1.9 |

The C side's own counters (patched throwaway build of `ZSTD_compressBlock_fast_noDict_generic` at the same commit, `/root/programs/fork/zstd` d9c0c7e2) read 2,205,645 iterations and 103,204 rep hits on jsonreal, 7,977,577 and 74,684 on textreal, 3,371,186 and 492,184 on json, 54,082 and 1,456 on text. The rep hit rate per pair lands at 4.68, 0.94, 14.6 and 2.7 percent against our fold's 4.6, 1.2, 19.8 and 2.8: the two loops select the same repcode class at the same rate, so the divergence is not a probe-rate difference.

Per position (the pair's two probes), the attribution against the same C cells:

| Cell | ours exec Ir/pos | libzstd body Ir/pos | ours extend Ir/pos | libzstd extend Ir/pos | ours excluding extends | libzstd body | ratio excluding extends |
|---|---:|---:|---:|---:|---:|---:|---:|
| jsonreal | 110.2 | 49.3 | 21.0 | 20.8 | 89.2 | 28.5 | 3.13 |
| textreal | 101.2 | 39.3 | 14.3 | 12.8 | 86.9 | 26.5 | 3.28 |
| json | 116.9 | 50.0 | 15.9 | 20.0 | 101.0 | 30.0 | 3.37 |
| text | 285.1 | 356.6 | 192.7 | 325.2 | 92.4 | 31.4 | 2.94 |

The census attributes the real-cell gap in two terms and the synthetic inversion in a third:

- The per-position body is shape-invariant and about 3.1 to 3.4x libzstd once extends are excluded, on every cell including the one where we win. The 2.25x per-event figure recorded against libzstd at json 4 MiB is the jsonreal-class value, 2.24x per position and 1.47x per encode; textreal reads 2.57x per position and 1.67x per encode, and synthetic text reads 0.80x per position because its extends dominate. The excess is spread across spine (45 percent of the textreal scan) and core arithmetic (20 percent), not concentrated in one removable block: the pair-fixed prep, resolve and fold own it, the same regions every falsified island touched.
- Extends are at parity per position on real text (ours 14.3 against C's 12.8) and cheaper on synthetic text (192.7 against 325.2), so the asm extend loop is not the gap on any shape.
- The synthetic-text reading is a parse-volume effect, not a body effect: level 1 emits 28,376 sequences with mean ML 621.65 on 33.5 MB, 86K probed positions against textreal's 10.4M and 2.43M sequences at mean ML 9.57. On that cell the encode is 41.27M instructions against libzstd's 63.12M because the few positions and the cheap long extends dominate; the same body at 3.2x per position never gets to run enough positions to matter. Synthetic json sits between (4.87M positions, mean ML 17.28), which is why it reads x1.33 wall rather than x1.83: its volume is closer to the real text cell.

Reproduction. Build the corpus with `bash bench/gen_corpus.sh` and `bash bench/gen_real.sh`. The census counters are the `scan_census` feature (`zstdx` and the bench crate): `cargo run --release -p zstdx-bench --features scan_census -- prof enc 1 1 bench/corpus/{jsonreal,textreal,json,text}.raw` prints one `census` block per file and resets between files. The wall reading uses the same command without the feature. The attribution builds twice with `CARGO_TARGET_DIR=/tmp/target-dbg RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none" cargo build --release -p zstdx-bench` (the wrapper adds `-C strip=debuginfo`, so `strip=none` must come last), then runs `valgrind --tool=callgrind --dump-instr=yes --callgrind-out-file=cg-ours.out <binary> prof enc 1 1 bench/corpus/<shape>.raw`; `callgrind_annotate --inclusive=no --threshold=100 cg-ours.out` prints the per-function self costs used above, split by the inlined file as `parse_fast.rs` (spine), the `core` source files (arithmetic), `hash.rs` (hash, loads and extends), `tables.rs` (head table and emit), `seq_codes.rs` (pack) and `sequence_execution.rs` (rep history). The libzstd side is a five-line C harness against a `-O2 -g` build of the same C tree (`make -C lib libzstd.a CFLAGS="-O2 -g -fPIC"`), one `ZSTD_compress(..., 1)` per input, run under the same `valgrind` command; libzstd's row is `zstd_fast.c:ZSTD_compressBlock_fast` plus `zstd_compress_internal.h:ZSTD_compressBlock_fast` (the count and match compare helpers). The C event counters come from the same throwaway patch: per-iteration, rep-hit and `_offset` counters in `ZSTD_compressBlock_fast_noDict_generic`, printed by the harness at exit. The `zstdx-gungraun` fastest group records the 1 MiB synthetic baseline at zstdx 31.33/17.52/8.84/2.14/0.56M Ir against libzstd 19.74/10.60/12.19/3.99/1.63M for json/text/skewed/random/zeros; the 32 MiB real cells cannot be read from the 1 MiB slices because the text tile benefit needs the tiled span.

The geometry sweep this census armed (todo 53) read eleven one-knob builds on the same four cells. No point bought the real cells' wall inside their level-1 ratio verdicts: the closest point spends 0.85 points on jsonreal for 4.0 percent wall, ending 0.15 points under its 0.70-point verdict, and every other wall-positive point spends 3 to 8.5 points. The frontier, the probe-arrangement verdicts and the reopening condition are in the [matcher negative results](../negative/matchers.md), "Level-1 real-text geometry sweep".

### Level-1 real-shape per-symbol split

The R130 census stopped at source-region granularity. This split went per symbol on the same method Lane F used on the tree rows: whole-program `valgrind --tool=callgrind --dump-instr=yes` on 8 MiB prefixes of `jsonreal` and `textreal` at level 1, bulk single-thread, `callgrind_annotate --inclusive=no --threshold=100` reading the inlined-frame `file:function` self costs, against libzstd 1.6.0 built from the `zstd-sys` 2.2.0 sources (`-O2 -g`, one `ZSTD_compress(..., 1)` per input). The 8 MiB slice reproduces the 32 MiB census's per-sequence volume to about 1 percent, so it is the affordable probe cell.

Reference scan (M Ir, textreal/jsonreal 8 MiB): `zstd_fast.c` 112.31 / 35.86, `zstd_compress_internal.h` (the inlined hash, `ZSTD_count` extends and `ZSTD_storeSeq`) 39.16 / 19.04, `mem.h` (the `MEM_read*` primitives) 10.65 / 4.46, `emmintrin.h` 1.15 / 0.52, `bits.h` 0.90 / 0.30 and `zstd_internal.h` 0.77 / 0.32, i.e. 164.94 / 60.50M. Ours before the change, split by inline symbol:

| Symbol | textreal | jsonreal |
|---|---:|---:|
| `parse_fast.rs` spine (pair pipeline, probes, folds) | 119.30 | 33.73 |
| `hash.rs` (hash5, 8/4-byte loads, the extend asm) | 44.86 | 18.10 |
| `tables.rs` (head get/put, emit, `rep1_chain`) | 32.25 | 11.25 |
| `core::num::uint_macros` (the resolve and ramp arithmetic) | 28.35 | 9.31 |
| `seq_codes.rs` (pack) | 11.22 | 4.60 |
| `core::cmp` (`min` on the reach and the miss step) | 8.55 | 2.49 |
| `core::ptr::mod` (`read_via_copy`/`write_via_move` table slots) | 6.91 | 2.17 |
| `sequence_execution.rs` (rep history) | 4.03 | 1.29 |
| `alloc::vec` + `alloc::raw_vec` (literal copy and sequence push) | 5.27 | 1.87 |
| `core::ptr::mut_ptr`, `const_ptr`, `nonzero` | 2.50 | 0.82 |
| scan total | 264.55 | 86.02 |

Per emitted sequence the scan reads 434.7 against libzstd's 271.0 on textreal and 381.8 against 268.5 on jsonreal. The spine, hash, extends, head-table slots and the sequence store are at or below C's per-event volume; the port's extra volume is the Rust-core arithmetic the C body pays inline, and the largest single owner inside it is the candidate resolve: `uint_macros` plus `cmp` is 36.90M on textreal and 11.80M on jsonreal, 14 percent of the scan on both shapes.

The landed change is that resolve in the entry domain (`parse_fast.rs`, `resolve`). Distance form computed `dist = pos - entry + 1`, clamped a `reach = min(pos - win_base, max_window)`, tested `dist <= reach` and rebuilt the index as `(pos - win_base) - dist`. Both bars are entry compares instead: `1 <= dist <= pos - win_base` is `entry - (win_base + 1) <= pos - win_base` in wrapping u64 (which rejects the empty sentinel, stale epochs and entries past the scanning position), `dist <= max_window` is `entry + max_window > pos`, and the window index is `entry - (win_base + 1)`, so no distance and no clamped reach stay live. Byte-identical by construction and measured (the Fastest corpus dump over all seven shapes `diff -r` empty). Per-symbol Ir at unchanged event counts (M Ir, textreal -> jsonreal): `core::cmp` 8.55 -> 2.10 and 2.49 -> 0.58, `uint_macros` 28.35 -> 25.25 and 9.31 -> 8.29, `core::ptr::mod` 6.91 -> 5.60 and 2.17 -> 1.78, spine 119.30 -> 114.31 and 33.73 -> 32.55, against the displaced `tables.rs` +3.8 / +2.6 percent, `seq_codes.rs` +2.1 / +1.5 and `hash.rs` +1.3 / +0.8. The scan moves 264.55 -> 249.68M (-5.62 percent) on textreal and 86.02 -> 81.74M (-4.97) on jsonreal, and the whole encode 408.25 -> 393.28M (-3.66) and 142.66 -> 138.36M (-3.01).

Locked position-balanced interleaved A/B, one core, eight rounds a side at a 250 ms cell budget, medians of `matrix --mode enc-st --parallel 1`: jsonreal.fastest 850.5 -> 860 MiB/s (+1.1 percent, per-round ranges 847-855 against 854-862) and textreal.fastest 246 -> 248 (+0.8, 245-247 against 247-250), with the fast cells flat (jsonreal.fast +0.6 inside overlapping ranges, textreal.fast -0.2), the balanced controls flat (jsonreal 197 -> 197.5, textreal 56 -> 56) and the libzstd column flat on every row (1103-1119 and 445-452).

### The dfast row's real cells per symbol (R150)

The [R146 census](#the-r146-encode-speed-census) reads level 3 at `jsonreal` x1.149 and 750 MiB/s, `textreal` x1.083 and 242, `json` x1.048 and 446, and `text` x1.036 and 330, 0.024 s per 32 MiB over the four cells, and the dfast row was the census's only encode row with no attribution. This pass ran the Fastest row's per-symbol method on its two real cells.

**Method.** Both sides encode the same payload at the same geometry: level 3 is libzstd's dfast at W21, H17/H16 and minMatch 5 in both trees, and the 1 MiB frames differ by 44 B on `textreal` and 30 B on `jsonreal`. Ours is a release build carrying debug info (`RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none" cargo build --release -p zstdx-bench`); the reference is libzstd 1.6.0 from the `zstd-sys` 2.2.0 sources at `-O2 -g` behind a one-shot `ZSTD_compressCCtx` harness. Both ran one pass per payload under `valgrind --tool=callgrind --dump-instr=yes`, read with `callgrind_annotate --inclusive=no --threshold=100`. The event volumes are a throwaway `scan_census` counter block in our dfast body and in `ZSTD_compressBlock_doubleFast_noDict_generic`, both reverted: 214,368 against 213,821 pair iterations and 103,079 against 103,368 sequences on `textreal`, 100,064 against 100,071 and 29,883 against 29,868 on `jsonreal`. The two bodies therefore pay the same events, and every instruction comparison below is per event.

Ours, split by inline symbol (M Ir and Ir per pair iteration):

| symbol | textreal | per pair | jsonreal | per pair |
|---|---:|---:|---:|---:|
| `parse_dfast.rs` spine (pair pipeline, probes, folds, rep chain) | 9.233 | 43.1 | 3.455 | 34.5 |
| `hash.rs` (hash8/hash5, 8/4-byte loads, the extend asm) | 6.212 | 29.0 | 2.366 | 23.6 |
| `tables.rs` (table get/put, anchor re-seeds, emit) | 6.942 | 32.4 | 2.247 | 22.5 |
| `core::num::uint_macros` (the resolve and position arithmetic) | 5.406 | 25.2 | 1.872 | 18.7 |
| `seq_codes.rs` (pack) | 1.610 | 7.5 | 0.578 | 5.8 |
| `core::ptr::mod` (table slot and read helpers) | 1.604 | 7.5 | 0.528 | 5.3 |
| `sequence_execution.rs` (rep history) | 0.763 | 3.6 | 0.197 | 2.0 |
| `core::cmp` (the reach and step minima) | 0.598 | 2.8 | 0.220 | 2.2 |
| `alloc::vec` + `alloc::raw_vec` (literal copy and sequence push) | 0.703 | 3.3 | 0.212 | 2.1 |
| `core::ptr::mut_ptr` + `core::num::nonzero` | 0.311 | 1.5 | 0.090 | 0.9 |
| scan total | 33.383 | 155.7 | 11.764 | 117.6 |

Reference, by inlined source file (M Ir and Ir per pair iteration):

| file | textreal | per pair | jsonreal | per pair |
|---|---:|---:|---:|---:|
| `zstd_double_fast.c` (pair loop body and complementary inserts) | 13.367 | 62.5 | 4.775 | 47.7 |
| `zstd_compress_internal.h` (hash, `ZSTD_count`, `ZSTD_storeSeq`) | 9.205 | 43.0 | 3.627 | 36.2 |
| `mem.h` (`MEM_read*`) | 0.680 | 3.2 | 0.403 | 4.0 |
| `emmintrin.h` | 0.208 | 1.0 | 0.067 | 0.7 |
| `bits.h` | 0.114 | 0.5 | 0.034 | 0.3 |
| `zstd_internal.h` | 0.105 | 0.5 | 0.036 | 0.4 |
| scan total | 23.678 | 110.7 | 8.942 | 89.4 |

**Reading.** The scan is 33.38 against libzstd's 23.68M on `textreal` and 11.76 against 8.94M on `jsonreal`, 1.41x and 1.32x at event parity. The whole encode is 47.90 against 41.67M and 17.78 against 16.48M, 1.15x and 1.08x, so the entropy stage is 20 percent lighter than libzstd's and the scan carries the deficit. Grouping the same self costs by what the lines do:

| group | textreal ours / libzstd | x | jsonreal ours / libzstd | x |
|---|---:|---:|---:|---:|
| hash and extends | 6.212 / 6.850 | 0.91 | 2.366 / 2.600 | 0.91 |
| table traffic and emission | 9.314 / 5.608 | 1.66 | 3.022 / 1.752 | 1.73 |
| body and core arithmetic | 17.857 / 11.220 | 1.59 | 6.376 / 4.590 | 1.39 |
| scan total | 33.383 / 23.678 | 1.41 | 11.764 / 8.942 | 1.32 |
| whole encode | 47.903 / 41.665 | 1.15 | 17.781 / 16.477 | 1.08 |

The hash and extends are 9 percent ahead of libzstd's on both shapes, which repeats the Fastest row's verdict on that group. The two excess groups are the table traffic plus emission at 1.66x and 1.73x, and the body plus core arithmetic at 1.59x and 1.39x. The body group carries 6.64M of `textreal`'s 9.70M scan excess, 13.9 percent of the whole encode, and the table group 3.71M, 7.7 percent. On `jsonreal` they are 1.79M (10.1 percent) and 1.27M (7.1 percent).

The body group's largest owner is the candidate resolve, which is still in the distance domain on this row: `uint_macros` plus `cmp` is 6.01M on `textreal` and 2.09M on `jsonreal`, 12.5 and 11.8 percent of the whole encode. The Fastest row's port of the identical resolve to the entry domain removed 9.55M of its 264.55M scan at byte-identical output, 3.6 percent, which scales to about 1.2M here, 2.5 percent of the `textreal` encode. The table group runs three bound tests and `push_seq_packed` per sequence against libzstd's one `step < 4` test and unconditional complementary inserts; a form at libzstd's own volume is worth 7.7 percent of the `textreal` encode and 7.1 of `jsonreal`. The row is therefore not at its floor: two byte-identical forms were priced above the round's 2 percent bar, and the entry-domain resolve port landed as the next section.

Reproduction. Build both sides as above, `head -c 1048576 bench/corpus/<shape>.raw` for the probe cell, and run `valgrind --tool=callgrind --dump-instr=yes --callgrind-out-file=<out> <binary> prof enc 3 1 <prefix>` for ours and `<harness> 3 <prefix>` for the reference, then `callgrind_annotate --inclusive=no --threshold=100 --auto=yes`. The groups are the inline symbols above for ours; for the reference they are the `ZSTD_hash8`/`ZSTD_hash5` and `ZSTD_count` lines of `zstd_compress_internal.h` for hash and extends, its `seqStorePtr->*` and `ZSTD_copy16` lines plus the `hashLong[...]`/`hashSmall[...]` store lines of `zstd_double_fast.c` for table traffic and emission, and the remaining self cost for the body.

### The dfast row's entry-domain resolve (R151)

The R150 next slice ported `start_matching_dfast`'s `resolve` to the entry domain, the form R131 lane J landed on the Fastest row. A live entry sits above `win_base` and at or before the position whose store wrote it, so `entry - (win_base + 1) <= pos - win_base` in wrapping u64 rejects the empty sentinel, previous-4-GiB-cycle entries and entries past the scanning position, `entry + max_window > pos` is the window bar, and the window index is `entry - (win_base + 1)`. The distance and the clamped reach leave the loop. The three probe sites drop the per-position `reach` and `reach1` minima; the pair pipeline and insertion order are untouched, so the frame bytes are identical.

**Byte gate.** `dump --all-levels` (98 bulk frames) and `dump --all-levels --stream` (392 stream frames) diff empty against the base build at `c3f77ed6`.

**Instructions.** Same 1 MiB cells and method as R150 (`prof enc 3 1`, `valgrind --tool=callgrind --dump-instr=yes`, `callgrind_annotate --inclusive=no --threshold=100` on a `RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"` release build). The scan is bounded by the same 214,368 and 100,064 pair iterations on `textreal` and `jsonreal`, so every comparison is per pair. The named resolve symbols lose 30.7 and 32.9 percent: `uint_macros` plus `cmp` moves 6.004 -> 4.158M on `textreal` and 2.092 -> 1.404M on `jsonreal`. Inlining shifts the remainder between the spine and the table helpers, while the scan total drops 4.82 and 2.41 percent and the whole encode 3.36 and 1.59 percent.

| symbol | textreal base / new (M Ir) | jsonreal base / new (M Ir) |
|---|---:|---:|
| `parse_dfast.rs` spine | 9.233 / 10.324 | 3.455 / 3.980 |
| `tables.rs` | 6.942 / 6.270 | 2.247 / 2.063 |
| `hash.rs` | 6.212 / 5.966 | 2.366 / 2.395 |
| `core::num::uint_macros` | 5.406 / 4.158 | 1.872 / 1.404 |
| `core::cmp` | 0.598 / 0.000 | 0.220 / 0.000 |
| `seq_codes.rs` | 1.610 / 1.726 | 0.578 / 0.615 |
| `core::ptr::mod` | 1.604 / 1.484 | 0.528 / 0.499 |
| `sequence_execution.rs` | 0.763 / 0.729 | 0.197 / 0.194 |
| `alloc::vec`, `raw_vec` and the small helpers | 1.015 / 1.116 | 0.302 / 0.331 |
| scan total | 33.383 / 31.774 | 11.764 / 11.481 |
| whole encode | 47.903 / 46.295 | 17.781 / 17.498 |

Per pair iteration the scan moves 155.7 -> 148.2 Ir on `textreal` and 117.6 -> 114.8 on `jsonreal`, and the whole encode 223.5 -> 216.0 and 177.7 -> 174.9.

**Wall.** Locked, position-alternating, eight invocations a side of `matrix --mode enc-st --level 3 --shape textreal,jsonreal,text,json --budget-ms 200 --parallel 1` (each invocation carries 3 to 5 internal interleaved rounds), reporting the median of the per-invocation medians (and the range across invocations):

| cell | base x | new x | base MiB/s | new MiB/s | libzstd MiB/s base / new |
|---|---:|---:|---:|---:|---:|
| `textreal.fast` | 1.089 [1.069..1.113] | 1.062 [1.052..1.066] | 241 | 246 | 262 / 261 |
| `jsonreal.fast` | 1.189 [1.181..1.195] | 1.140 [1.136..1.146] | 718 | 744 | 852 / 850 |
| `text.fast` | 1.050 [1.047..1.088] | 1.026 [1.008..1.053] | 326 | 333 | 342 / 342 |
| `json.fast` | 1.075 [1.067..1.081] | 1.033 [1.028..1.036] | 433 | 449 | 464 / 464 |

The four cells gain 2.1, 3.6, 2.1 and 3.7 percent with disjoint ranges, and the reported frame sizes stay byte-identical (`textreal` 11,896,929 B, `jsonreal` 3,684,504, `text` 8,379,687, `json` 6,336,103).

**Reproduction.** Build the base and new `zstdx-bench` binaries, run the two dumps above and `diff -r` each against the base, build both with `RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"`, take `head -c 1048576 bench/corpus/<shape>.raw` and run callgrind as in R150, then alternate the two binaries on `matrix --mode enc-st --level 3 --shape textreal,jsonreal,text,json --budget-ms 200 --parallel 1` eight times a side under the machine lock. Gates: debug and paranoid `cargo test -p zstdx`, `cargo clippy --workspace --all-targets`, `cargo clippy -p zstdx --no-default-features --all-targets`, and `cargo fmt --all -- --check`.

### The dfast row's anchor bounds and u32 resolve (R151 lane N)

R150 priced level 3's table traffic plus emission at 1.66x and 1.73x libzstd's group, 3.71M and 1.27M instructions of excess (7.7 and 7.1 percent of the whole encode), and lane B then moved the candidate resolve to the entry domain. This pass changes three byte-identical pieces inside that group.

**Emission anchors.** Every `DfastEmit::emit` call starts at or before `curr_idx + 1` and covers at least `MIN_MATCH` (4) bytes: the long and short probes start at `ip_idx` or `ip_idx + 1`, the rep probe at `probe`, and the LDM wholesale match at `seg_end`; backward extension only adds bytes. Hence `match_end - 2 >= curr_idx + 2`, and the pair anchor (`curr_idx + 2`) always lies inside the bound whenever the long anchor (`match_end - 2`) does. The in-bound path now tests `match_end - 2 <= insert_max_idx` once, puts both pair anchors, and tests `match_end - 2 < insert_max_idx` for the small anchor at `match_end - 1`. Only the block tail, where the pair anchor still fits while the match end passes the bound, takes the cold `else if` branch. The two always-true `match_end >= 2` and `match_end >= 1` tests leave the hot path, and the `insert_max_idx` reload count per emission drops from three to two.

**Rep chain bound.** The dfast chain advances by `rep[1]` and needs both `win_base + pos >= rep[1]` (the u64 checked subtraction succeeds) and `cand_abs >= win_base` (the candidate stays inside the window). Both reduce to `pos >= rep[1]`, and `cand_abs - win_base` is `pos - rep[1]`, so the chain compares the window indices directly. Between the loop guard and the 4-byte compare the emitted window drops from ten instructions (`win_base + pos` in u64, the checked subtraction, the floor compare and the difference) to eight; the `RAMPED` instantiation rebuilds `cand_abs` only on its fast-path check.

**u32 resolve.** The entry-domain resolve of lane B ran in u64 (`entry as u64 - lo`, `entry + max_window > pos_abs`). The fast epoch keeps `pos - shift` at or below `FAST_EPOCH_SPAN` (2^31) plus one block, and `max_window` is at most the 2^26 window, so `lo = win_base + 1`, `ip`, `idx = entry - lo` and `idx + max_window + 1` all fit u32; `lo + ip = pos_abs + 1` stays below 2^32, so an entry below `lo` still wraps above `ip` in u32 and is rejected exactly as in u64. The resolve drops the entry widen and the third probe's `pos1_abs` temporary.

**Byte gate.** `dump --all-levels` (98 bulk frames) and `dump --all-levels --stream --workers 4` (392 stream frames) diff empty against the base build.

**Wall.** Locked, position-alternating, four invocations a side of `matrix --mode enc-st --level 3 --shape textreal,jsonreal,json,text --budget-ms 200 --parallel 1`, each invocation carrying its own interleaved 3 to 5 rounds. The table pairs the per-invocation zstdx MiB/s in pair order; the ratio is the median of the four matched base/new pairs.

| cell | base MiB/s | new MiB/s | pair ratios | median |
|---|---:|---:|---|---:|
| `textreal.fast` | 245, 240, 240, 246 | 248, 254, 252, 252 | 1.012, 1.058, 1.050, 1.024 | 1.037 |
| `jsonreal.fast` | 727, 723, 716, 740 | 742, 749, 754, 745 | 1.021, 1.036, 1.053, 1.007 | 1.028 |
| `json.fast` | 441, 439, 440, 446 | 449, 457, 455, 452 | 1.018, 1.041, 1.034, 1.013 | 1.026 |
| `text.fast` | 332, 328, 329, 331 | 338, 340, 338, 337 | 1.018, 1.037, 1.027, 1.018 | 1.023 |

The two real cells clear the 2 percent bar at 3.7 and 2.8 percent, and the two synthetic controls also move 2.6 and 2.3 percent up. The other ladder rows keep size-identical matcher and sequence symbols between the two binaries; the level 1, 6 and 9 controls stay within the run spread, and the level 13 cells' pair mean stays within 7 percent at their 12 to 184 MiB/s readings.

### The dfast row's probe words and strict candidate bound (R151 lane S)

Lane N left level 3 at 4 probes' worth of bound tests and one window load per consumer: each probe resolved its table entry to `cand` (falling back to `ip`), then tested `cand != ip` before the byte compare, and the short hash, long probe, short probe and upgrade probe each reloaded the word at the scanning position. This pass removes the select and the duplicate loads, byte-identically.

**Strict candidate bound.** An entry resolving to `idx == ip` can never pass `cand != ip`, so the probe tests `idx < ip` directly and tests the window bar only after it (`idx + max_window + 1 > ip`). The invalid case skips the window read instead of aliasing `ip`. The pair of compares `idx != ip` and `idx <= ip` collapses to one `idx < ip` compare, one fewer branch, and the `ip` select leaves the resolve.

**Probe words.** The pair loop loads `v0 = read8(win, ip_idx)` once and carries it across the miss step; the long hash, short hash, long-probe compare and short-probe compare all use `v0` (the two 4-byte compares use its low 32 bits, equal to `read4` by little-endian load). The prepared probe at `ip1_idx` loads `v1` once and uses it for the long hash, the upgrade probe's 8-byte compare and the next position's `v0`. `ip1_idx` jumps ahead of `ip_idx + 1` on the miss step (`ip1_idx += 1 + ((ip1_idx - anchor_idx) >> 8)`), so the rep probe at `ip_idx + 1` keeps its own `read4`; reading `v1` there passed every 32 MiB corpus frame and failed on `dll100.l3`, where the longer literal runs advance the step.

**Entry bias.** `DfastEmit` carries `entry_base = pack_pos(win_base)` and adds the window index in u32 for both tables' inserts and the three anchor stores. The pair insert drops the u64 absolute add, wide-to-narrow truncation and `+1`; the two match-end anchors drop the same sequence.

**Perf stat.** Eight passes of `prof enc 3 8` on the 32 MiB cells, base against new: `textreal` instructions 12.198G -> 11.738G (-3.77 percent), cycles 5.572G -> 5.390G, branch misses 47.53M -> 47.22M; `jsonreal` instructions 3.792G -> 3.664G (-3.38 percent), cycles 2.026G -> 1.912G, branch misses 23.64M -> 22.86M; `skewed` instructions 18.401G -> 17.200G (-6.53 percent) with cycles flat at 6.25G.

**Byte gate.** `dump --all-levels` (98 bulk frames) and `dump --all-levels --stream --workers 4` (392 stream frames) diff empty against the base build. Level 4, the row's other dfast row, also diffs empty on its 7 bulk and 28 stream frames, and the `dll100` level 3 ST and MT frames are identical.

**Wall.** Locked, position-alternating, eight invocations a side of `matrix --mode enc-st --full-ladder --level 3 --shape textreal,jsonreal,text,json,skewed,random --file bench/big/dll100.raw --budget-ms 200 --parallel 1`. Each row lists the per-invocation zstdx MiB/s in pair order, the matched new/base ratio per pair, the median ratio, and the median libzstd-normalized x.

| cell | base MiB/s | new MiB/s | pair ratios | median | median x base -> new |
|---|---:|---:|---|---:|---|
| `textreal.l3` | 255, 254, 254, 252, 254, 251, 254, 252 | 263, 256, 257, 256, 257, 261, 262, 263 | 1.031, 1.008, 1.012, 1.016, 1.012, 1.040, 1.031, 1.044 | 1.024 | 1.039 -> 1.013 |
| `jsonreal.l3` | 752, 754, 757, 770, 761, 756, 761, 758 | 796, 776, 785, 782, 781, 797, 787, 798 | 1.059, 1.029, 1.037, 1.016, 1.026, 1.054, 1.034, 1.053 | 1.036 | 1.131 -> 1.077 |
| `text.l3` | 337, 347, 348, 350, 342, 338, 341, 345 | 348, 344, 345, 341, 354, 349, 350, 350 | 1.033, 0.991, 0.991, 0.974, 1.035, 1.033, 1.026, 1.014 | 1.020 | 1.001 -> 0.998 |
| `json.l3` | 454, 452, 459, 453, 473, 456, 455, 459 | 468, 463, 463, 457, 465, 472, 467, 468 | 1.031, 1.024, 1.009, 1.009, 0.983, 1.035, 1.026, 1.020 | 1.022 | 1.022 -> 0.986 |
| `skewed.l3` | 226, 222, 221, 224, 225, 222, 226, 222 | 227, 217, 219, 223, 218, 227, 226, 226 | 1.004, 0.977, 0.991, 0.996, 0.969, 1.023, 1.000, 1.018 | 0.998 | 1.004 -> 0.999 |
| `random.l3` | 2361, 2355, 2398, 2352, 2389, 2356, 2356, 2397 | 2342, 2384, 2323, 2392, 2334, 2399, 2390, 2382 | 0.992, 1.012, 0.969, 1.017, 0.977, 1.018, 1.014, 0.994 | 1.003 | 0.860 -> 0.853 |
| `dll100.l3` | 459, 452, 459, 437, 446, 452, 445, 459 | 463, 420, 464, 447, 452, 466, 449, 449 | 1.009, 0.929, 1.011, 1.023, 1.013, 1.031, 1.009, 0.978 | 1.010 | 0.936 -> 0.921 |

Both real cells clear the 2 percent bar at 2.4 and 3.6 percent, and the two synthetic pair cells move 2.0 and 2.2 percent up. All libzstd-normalized x readings move the same way. The level 3 controls stay within 1 percent (`dll100` has one 0.929 noise pair at a 420 MiB/s reading). Four paired invocations a side of `--level 1,6,9,13 --shape text,json --budget-ms 300` and of `--level 1,3,6,9,13 --file bench/big/dll100.raw --budget-ms 150` keep every control median within -0.9 to +1.7 percent: `text.l1` 1.000, `json.l1` 0.992, `text.l6` 0.996, `json.l6` 0.992, `text.l9` 0.998, `json.l9` 1.000, `text.l13` 0.992, `json.l13` 1.000, `dll100.l1` 1.017, `dll100.l6` 0.994, `dll100.l9` 0.997, `dll100.l13` 1.000.

**Reproduction.** Build the base and new `zstdx-bench` binaries, run the dumps above and `diff -r` each against the base, then run `perf stat -e instructions,cycles,branches,branch-misses,L1-dcache-load-misses -- <bench> prof enc 3 8 bench/corpus/<shape>.raw` for the three shapes, and alternate the two binaries on the wall command above eight times a side under the machine lock. Gates: debug and paranoid `cargo test -p zstdx`, `cargo clippy --workspace --all-targets`, `cargo clippy -p zstdx --no-default-features --all-targets`, and `cargo fmt --all -- --check`.

### Level-1 real-shape cell-scale attribution (R133)

R130 priced the fastest row's real-cell gap on 8 MiB slices and per position; R131 lane J then moved the candidate resolve. This round re-derived the question on the whole 32 MiB payload with four instruments at once, because the row's cells straddle two regimes: on `textreal` the scan becomes increasingly overhead-bound close to libzstd while on the generated `text` shape it reaches 0.64x libzstd's instructions and 9 GiB/s. Method: whole-program `valgrind --tool=callgrind --cache-sim=yes --branch-sim=yes --dump-instr=yes`, one `prof enc 1 1` pass per binary on `bench/corpus/{textreal,jsonreal,json,text}.raw`; `perf stat` over `prof enc 1 5` on both sides (cycles, instructions, branch misses, L1 and dTLB load misses, frontend stalls; LLC and backend-stall counters are unavailable on this host); the `scan_census` counters at cell scale; and for the reference side libzstd 1.6.0 built from the `zstd-sys` 2.2.0 sources at `-O2 -g` behind a one-shot `ZSTD_compressCCtx` harness, with the fast row's events counted by a throwaway patch in `ZSTD_compressBlock_fast_noDict_generic` (iterations, emits, match bytes, rep emits). The census reproduces `seqstats` exactly, and the C counters reproduce the two `seqstats --ref-frame` sequence counts (1,996,913 and 852,537). The reference source at `/root/programs/fork/zstd` d9c0c7e2 reads the same extends and a 7 percent lighter body on both shapes (scan 627.09M textreal, 217.42M jsonreal against 674.95M and 233.94M here, extends 203.99M and 91.79M identical), so the `zstd-sys` copy's `compiler.h` patch only changes the body's inlining.

Events per encode (32 MiB, level 1, bulk single-thread):

| Cell | ours pairs | ours positions | ours seqs | mean ML | ours match bytes | C pairs | C positions | C seqs | C match bytes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal | 5,187,110 | 10,374,220 | 2,434,333 | 9.57 | 23.29M | 7,977,577 | 15,955,154 | 1,996,913 | 21.21M |
| jsonreal | 1,453,779 | 2,907,302 | 901,183 | 34.25 | 30.87M | 2,205,645 | 4,411,290 | 852,537 | 30.56M |
| json | 2,436,815 | 4,873,373 | 1,652,431 | 17.28 | 28.55M | 3,371,186 | 6,742,372 | 1,618,910 | 28.75M |
| text | 43,312 | 86,489 | 28,376 | 621.65 | 17.63M | 54,082 | 108,164 | 25,970 | 33.49M |

Instruction attribution per encode (M Ir), by callgrind self cost, ours `start_matching_fast` / `insert_covered_fast` against C's `ZSTD_compressBlock_fast` (body) and the inlined `ZSTD_count`/`ZSTD_storeSeq`/`MEM_read*` primitives (extends):

| Cell | side | spine excl. extends | extends | covered fill | emit, pack and entropy | total |
|---|---|---:|---:|---:|---:|---:|
| textreal | ours | 841.97 | 148.50 | 175.32 | 417.78 | 1583.57 |
| textreal | libzstd | 470.96 | 203.99 | 0 | 470.62 | 1145.57 |
| jsonreal | ours | 243.44 | 61.08 | 61.99 | 154.29 | 520.79 |
| jsonreal | libzstd | 142.15 | 91.79 | 0 | 188.61 | 422.55 |
| json | ours | 462.63 | 77.59 | 156.12 | 255.49 | 951.82 |
| json | libzstd | 231.40 | 134.91 | 0 | 305.13 | 671.45 |
| text | ours | 7.45 | 16.67 | 2.38 | 14.24 | 40.73 |
| text | libzstd | 3.86 | 35.18 | 0 | 24.47 | 63.52 |

Per-unit prices, the same cells divided by their own events:

| Unit | textreal ours | textreal libzstd | x | jsonreal ours | jsonreal libzstd | x |
|---|---:|---:|---:|---:|---:|---:|
| spine per probed position | 81.2 | 29.5 | 2.75 | 83.7 | 32.2 | 2.60 |
| extends per probed position | 14.3 | 12.8 | 1.12 | 21.0 | 20.8 | 1.01 |
| extends per match byte | 6.38 | 9.62 | 0.66 | 1.98 | 3.00 | 0.66 |
| covered fill per emitted sequence | 72.0 | 0 | - | 68.8 | 0 | - |
| emit, pack and entropy per emitted sequence | 171.6 | 235.7 | 0.73 | 171.2 | 221.2 | 0.77 |
| tail (fill + emit) per emitted sequence | 243.6 | 235.7 | 1.03 | 240.0 | 221.2 | 1.08 |
| whole encode per probed position | 152.6 | 71.8 | 2.13 | 179.1 | 95.8 | 1.87 |
| whole encode per emitted sequence | 650.5 | 573.7 | 1.13 | 577.9 | 495.6 | 1.17 |

The divergence is neither the search length nor the per-sequence machinery behind a different price: the spine pays 81.2 and 83.7 Ir per probed position on the two real shapes, 3 percent apart, and the emit tail 171.6 and 171.2 per emitted sequence, against libzstd's 29.5 and 32.2 and its 235.7 and 221.2. The only two unit prices that do separate the shapes favor textreal, and neither is a loss: its extends are shorter, 14.3 against 21.0 Ir per position and 6.38 against 1.98 per match byte at equal per-byte parity with libzstd, and its covered fill runs on a shorter span, 72.0 against 68.8 per sequence. The excess is therefore the event volume times those prices. Textreal carries 3.57 times jsonreal's probed positions and 2.40 times its covered inserts for the same 32 MiB, so the 438.0M Ir excess over libzstd (x1.382) decomposes as spine +371.0M, covered fill +175.3M, extends -55.5M and emit tail -52.8M, and jsonreal's 98.2M excess (x1.233) as +101.3M, +62.0M, -30.7M and -34.4M. Both cells' largest term is the spine at x2.60-2.75 excluding extends, which is the R130 census's shape-invariant verdict re-derived per position on the whole payload; what changes between the cells is only how many times that price is paid. The generated `text` cell inverts for the same reason: 86,489 probed positions against textreal's 10.4M, with extends at 69 percent of its scan (16.67M of 24.12M) and cheaper per byte than libzstd's.

`perf stat`, per encode (five iterations, whole process, both sides the same harness shape):

| Metric | textreal ours | textreal libzstd | jsonreal ours | jsonreal libzstd |
|---|---:|---:|---:|---:|
| wall, MiB/s | 248 | 473 | 858 | 1177 |
| cycles | 695.2M | 381.6M | 218.4M | 161.7M |
| instructions | 1611.9M | 1152.2M | 535.1M | 422.6M |
| IPC | 2.32 | 3.02 | 2.45 | 2.61 |
| branch misses | 10.51M | 3.98M | 2.88M | 1.95M |
| branch misses per 1k instructions | 6.52 | 3.45 | 5.39 | 4.62 |
| L1 load misses | 28.61M | 33.48M | 9.20M | 9.44M |
| dTLB load misses | 19.3K | 19.3K | 20.4K | 16.0K |
| frontend stall cycles | 110.1M | 38.6M | 39.9M | 23.0M |

The wall ratio is the instruction ratio times a CPI ratio, and the CPI term is textreal's alone: 1.399 x 1.302 = 1.82 on textreal against 1.266 x 1.067 = 1.35 on jsonreal (the 1.91 and 1.37 wall readings carry the harness's own non-encode cycles), with the rest of each reading in the cache-miss and frontend-stall columns. The branch data is the whole of it: textreal pays 6.52 branch misses per 1k instructions against libzstd's 3.45, on 1.40 times its branch count, while jsonreal is at 1.17x. Callgrind's branch simulator splits the same total by region on textreal: 12.66M mispredicts at 8.1 percent of 155.4M branches for ours against 4.05M at 3.6 percent of 111.3M for libzstd, of which the scan spine owns 7.35M (58 percent), the covered fill 2.59M (20 percent), the extend path 1.55M and the head tables 0.70M; libzstd's own body owns 2.92M of its 4.05M. Sampled on the retired-misprediction counter (`perf record -e ex_ret_brn_misp`), the same binary puts 76.5 percent of the mispredicting samples in the spine and 13.5 percent in the covered fill. Per emitted sequence the spine therefore pays 3.02 mispredicts against libzstd's 1.46, and the fill another 1.06 that libzstd has no counterpart for.

That is the row's remaining ledger: 438.0M instructions of which 371.0M is the spine's body and 175.3M the covered fill, partly financed by 108.3M of extends and emit tail we win, plus 6.5M extra mispredicts worth about 100 to 120M cycles, 14 to 17 percent of the cell's wall. The candidate prices and every recorded kill they restate are in the [matcher negative results](../negative/matchers.md#level-1-real-shape-candidates-at-cell-scale-r133).

Reproduction. `cargo build --release -p zstdx-bench --features scan_census` then `zstdx-bench prof enc 1 1 bench/corpus/<shape>.raw` prints one census block per file; the attribution build is `CARGO_TARGET_DIR=/tmp/target-dbg RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none" cargo build --release -p zstdx-bench` under `valgrind --tool=callgrind`, and `callgrind_annotate --inclusive=no --threshold=100 --show=Ir,Bc,Bcm` gives the per-symbol rows. The C side is `gcc -O2 -g -fPIC` over `zstd/lib/{common,compress,decompress,dictBuilder}/*.c` plus `common/xxhash.c` with `-DXXH_NAMESPACE=ZSTD_` (the `zstd-sys` copy ships no Makefile), behind a `ZSTD_compressCCtx` one-shot with a fresh context per iteration; `perf stat -e cycles,instructions,branch-misses,L1-dcache-load-misses,dTLB-load-misses,stalled-cycles-frontend` over five iterations of the same binary pair gives the wall table.

### The Fastest row's cell-scale cycle profile (R139)

R139 asked whether the Fastest row's prose wall has a removable cost. The answer is no: the wall sits in the row's byte-bearing parse shape, split between the per-position scan body and the interior covered fill, with the sequence writer and literal encoder already at or below libzstd's per-sequence volume. This profile prices that split on the two prose payloads and on the two shapes whose Fastest cell wins.

Method. The release binary (`codegen-units = 1`, bench-profile debug info) runs one `prof enc 1 1` encode per 32 MiB file under `valgrind --tool=callgrind --callgrind-out-file`, and `callgrind_annotate --inclusive=no --threshold=100` gives instruction self costs split by inlined source region. Cycle shares are `perf record -F 999` over the same loop and `perf report` per symbol. Event volumes are the `scan_census` build. Cycles and instructions are shares of one whole encode, and the host carried co-tenants, which moves absolutes but not shares.

Instruction shares per encode (Ir, percent):

| Region | text | textreal | random | zeros |
|---|---:|---:|---:|---:|
| encode total, M Ir | 1,325.3 | 1,592.2 | 61.7 | 12.8 |
| encode total, Ir/byte | 39.50 | 47.45 | 1.84 | 0.38 |
| match finder (scan body + covered fill) | 74.67 | 71.14 | 0 | 0 |
| of which covered fill | 15.35 | 10.86 | 0 | 0 |
| sequence writer (`encode_sequences` + `choose_tables_fast` + FSE build) | 19.98 | 16.84 | 0 | 0 |
| sequence pack (inside the scan body) | 2.97 | 2.77 | 0 | 0 |
| literal encoder (histogram + Huffman build and four-stream writer) | 4.18 | 7.29 | 0 | 0 |
| block split | 0 | 0 | 0 | 0 |
| incompressibility gate | 0 | 0 | 19.91 | 0 |
| far-screen twin probe | 0 | 3.65 | 23.39 | 0 |
| raw-block output copy | 0 | 0 | 54.58 | 0 |
| uniform (RLE) scan | 0 | 0 | 0 | 90.50 |

Cycle shares per encode (`perf report`, percent):

| Region | text | textreal | random |
|---|---:|---:|---:|
| match finder | 73.77 | 66.18 | 0 |
| of which scan body | 59.47 | 56.13 | 0 |
| of which covered fill | 14.30 | 10.05 | 0 |
| sequence writer | 13.10 | 12.32 | 0 |
| literal encoder | 3.8 | 7.8 | 0 |
| far-screen twin probe | 0 | 2.45 | 3.90 |
| incompressibility gate | 0 | 0 | 5.20 |
| raw-block output copy | 0 | 0 | 11.79 |
| kernel page allocation, faults and copies | ~3 | ~6 | ~41 |

The two share tables agree on the ordering: the match finder owns about three quarters of the prose wall, the sequence writer one eighth, the literal encoder under one tenth, and the Fastest row runs no block split. The gap between instruction and cycle shares is the sequence writer's high-IPC ALU stream and the fill's store-and-branch structure; `encode_sequences` is 17.5 percent of text's instructions and 11.0 percent of its cycles, while the fill is 15.4 and 14.3 percent. The winning cells have no match finder wall at all: random pays the raw-output copy, the far-screen twin probe and the incompressibility gate over 1.84 Ir/byte, and zeros pays one uniform scan at 0.38 Ir/byte. Their Fastest cells read x0.941 and x0.207 against libzstd, so the row's wall is a property of the parse-bearing shapes, not of the level's frame machinery.

Event volumes from the census (per encode):

| Cell | pairs | positions | sequences | mean LL | mean ML | covered inserts/seq | covered bytes/seq |
|---|---:|---:|---:|---:|---:|---:|---:|
| text | 3,818,820 | 7,637,640 | 2,417,961 | 1.91 | 11.97 | 7.75 | 11.97 |
| textreal | 5,187,110 | 10,374,220 | 2,434,333 | 4.22 | 9.57 | 5.22 | 9.57 |

Both prose cells emit about 2.42M sequences, so the whole instruction difference is per-event price: 548 Ir per sequence on text and 654 on textreal, against random's 1.84 Ir per input byte and zeros' 0.38.

Pricing the gap. R133's per-symbol ledger on the same textreal payload still holds at this tree's 1,592.2M total: the spine excluding extends is 842M against libzstd's 471M, the extends 148.5M against 204.0M, the covered fill 172.9M against no counterpart, and emit, pack and entropy 417.8M against 470.6M. Per probed position the spine pays 2.60 to 2.75 times libzstd's body on 0.65 times its probe count, while extends and the emit tail are at or ahead of libzstd per unit. That is the whole attribution: the Fastest row's wall is the spine's per-position body volume, plus a dense interior fill libzstd's fast path does not perform. Both terms produce bytes. The fill indexes 11.97 and 9.57 covered bytes per sequence at 10.9 to 13.6 Ir per insert, which is the load, mask, multiply, shift and store floor the recorded lane-widening, `DenseFlat` unroll, dual-anchor and AVX-512 variants already failed to beat, and any cheaper insert count moves the ratio. The spine's body is the recorded register-famine floor: five resolve hostings, batched probing, the 6th-byte guard and the eval-order forms all re-rolled the saturated allocation and lost, and the remaining excess spreads over the pair pipeline, the resolve and the fold rather than one block. The sequence writer and literal encoder are already below libzstd's per-sequence volume, 0.73 to 0.77 on the emit tail, so there is no third bucket to move.

Verdict: refuse. No change reaches 3 percent of the cell's wall at neutral or denser bytes. The negative record holds the per-lever prices in [the matcher negative results](../negative/matchers.md#level-1-real-shape-candidates-at-cell-scale-r133) and the R139 refusal that re-derived them.

### The Fastest row's prose spine per site (R141)

R139 priced the row by region share. This pass re-reads the same two cells per source site and per instruction, pinned to the census counts, so a candidate form can be priced against a position instead of a region. The site table is the anchor the R135 fold, the falsified resolve hostings and the pending [reopen conditions](../negative/matchers.md#the-prose-spine-per-site-r141) are all read against.

Method. One `prof enc 1 1` pass per 32 MiB payload on a release build carrying debug info (`RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none" cargo build --release -p zstdx-bench`), `valgrind --tool=callgrind` and `callgrind_annotate --inclusive=no --threshold=40 --auto=yes` for per-line instruction counts; `perf record -F 4000` over `prof enc 1 10` and `perf annotate --stdio` for per-instruction cycle shares; the `scan_census` feature for the event counts. Both cells are level 1 bulk single-thread, released 1,605.9M Ir on textreal and 1,337.6M on text; textreal sits 0.9 percent above R139's 1,592.2M because the two passes ran different trees and flag sets, so read the shares here and the absolutes as this page's own.

Events per encode, unchanged from R139: textreal 5,187,110 pairs, 10,374,220 probed positions, 2,434,333 sequences, 10.27M literal bytes, 12.7M covered inserts; text 3,818,820 pairs, 7,637,640 positions, 2,417,961 sequences, 4.62M literal bytes, 18.7M covered inserts. Every admitted hash probe emits at both positions on both shapes (`hashprobe0 == hashbar0 == hashemit0`, 0.310 of pairs on textreal and 0.453 on text, the second position 0.146 and 0.154), the dense acceptance bar and the ramp decline nothing, the repcode prefilter fires on 1.2 percent of textreal's pairs and 1.4 of text's, and 96 to 97 percent of sequences come from the hash sites.

Instruction census by source region (M Ir, and Ir per probed position over 10.37M and 7.64M positions):

| region | textreal | per position | text | per position |
|---|---:|---:|---:|---:|
| scan body (`parse_fast.rs` self) | 444.6 | 42.8 | 325.5 | 42.6 |
| head-table slots and emit tail (`tables.rs`) | 132.9 | 12.8 | 116.7 | 15.3 |
| hash and extends (`hash.rs`) | 155.3 | 15.0 | 148.6 | 19.5 |
| of which the 5-byte hash | 31.1 | 3.0 | 22.9 | 3.0 |
| core arithmetic (`uint_macros`, `ptr`, `cmp`, `util`, `nonzero`, `mut_ptr`) | 153.1 | 14.8 | 128.4 | 16.8 |
| sequence pack (`seq_codes.rs`) | 43.1 | 4.2 | 38.5 | 5.0 |
| rep history (`sequence_execution.rs`) | 16.6 | 1.6 | 14.7 | 1.9 |
| literal copies (`alloc::vec`) | 18.3 | 1.8 | 17.7 | 2.3 |
| spine total | 972.0 | 93.7 | 796.0 | 104.2 |
| covered fill (`insert_covered_fast`) | 195.5 | 18.8 | 225.8 | 29.6 |
| scan total | 1,167.5 | 112.5 | 1,021.8 | 133.8 |

The scan is 72.7 percent of textreal's and 76.4 percent of text's instructions. Per emitted sequence the two sides read 479.6 and 422.6 scan Ir, and the fill reads 15.4 and 12.1 Ir per covered insert.

Site census inside the pair loop (M Ir over 5.19M pairs on textreal and 3.82M on text, per pair):

| site | textreal | per pair | text | per pair |
|---|---:|---:|---:|---:|
| resolve `entry.wrapping_sub(lo) <= idx && entry + max_window > pos` | 41.1 | 7.9 | 30.2 | 7.9 |
| fold `m0 = (cand0 == idx0) \| ((read8(cand0) ^ v0) << FOLD_SHIFT)` | 41.1 | 7.9 | 30.2 | 7.9 |
| fold `m1` | 30.8 | 5.9 | 22.6 | 5.9 |
| repcode prefilter `(a == 0) \| (b == 0)` | 36.2 | 7.0 | 26.6 | 7.0 |
| repcode `pidx` select (`idx0 == anchor_idx`) | 25.9 | 5.0 | 19.1 | 5.0 |
| repcode window bound `pidx >= rep[0]` | 25.9 | 5.0 | 19.1 | 5.0 |
| pair-length bar `end - pos > hash_read` | 25.9 | 5.0 | 19.1 | 5.0 |
| loop bar `end.saturating_sub(pos) >= hash_read` | 23.2 | 4.5 | 17.7 | 4.6 |
| fold branch `(m0 == 0) \| (m1 == 0)` | 22.8 | 4.4 | 16.9 | 4.4 |
| miss step `1 + (miss_count >> 2).min(255)` | 13.8 | 2.7 | 7.2 | 1.9 |
| lines the compiler cannot map (spill traffic) | 78.8 | 15.2 | 59.2 | 15.5 |

Cycle shares per instruction, `perf annotate` on the scan body (percent of the whole encode; textreal then text): the fold's two zero tests 3.56 and 4.03 with 2.64 and 4.39, the `win.len()` reload immediately behind them 2.76 and 2.69, and the `je` to the first-position probe 1.55 and 1.35, so the fold's decision region alone is 10.5 and 12.5 percent. The region's samples sit on the two zero tests and the branch, so its price is the candidate load's latency on the branch input; the arithmetic around them is already the R135 minimal form, one load, one xor, one shift, one or and one setcc.

Spill traffic is the second owner: 18.55 percent of textreal's and 18.20 percent of text's scan-body samples are instructions with a stack operand, 10.3 and 10.1 percent of the cell. The steady pair reloads five values per iteration: `win.len()` at the forward extend's entry, which is the single hottest reload at 2.76 and 2.69, the window pointer for the fold's candidate read, `lo` and `win_base + max_window` for the resolve's two tests, and `pos`. Four of the five are block constants the loop re-reads because the register file is short, so the fold's decision region pays a reload of `win.len()` on its taken path right behind the two zero tests.

Region cycle shares agree with the instruction split in ordering (percent of the encode): match finder 66.3 and 73.1, of which the fill 11.05 and 17.78, sequence writer 12.3 and 13.6, literal encoder 6.9 and 3.0, far screen 2.35 and 0. The fill's cycle share exceeds its instruction share on text because its rolled loops' trip counts are the shape's own entropy.

### The level-1 scan's null-probe census (R146)

The row's hot path has three closed sides (the probe-fold accept bar, the entry-domain resolve and the word backward extension), and the round before this one closed its region and per-site pricing. R146 asked three questions the record had never answered: how far behind the cursor the probe's candidate sits, how much of the scan hits positions whose probe finds nothing, and whether literal collection and sequence emission are one pass or two. All three are census facts now, and the change they arm was built and priced: the fold hoisted above the repcode prefilter reads a loss.

**Reading the x axis.** `AbReport::print` prints `x = a/b` over the two measured sides and `matrix`'s `enc_st_cell` passes zstdx as A and the zstd crate as B, so every x in this page, in the pass tables and in the todo bodies is zstdx's time divided by libzstd's time: x above 1 is a zstdx deficit and x below 1 a win. The one inverse scale in the docs is the 2026-09-12 CLI curve in `status.md`, which states zstdx throughput as a fraction of libzstd's speed and says so.

Current row, `matrix --mode enc-st --parallel 1 --budget-ms 200 --level 1` at base d1e7bd4d, one lock hold, cell medians:

| Cell | zstdx MiB/s | libzstd MiB/s | x |
|---|---:|---:|---:|
| textreal.fastest | 294 | 453 | 1.541 |
| text.fastest | 337 | 496 | 1.478 |
| jsonreal.fastest | 914 | 1125 | 1.231 |
| json.fastest | 678 | 824 | 1.215 |
| random.fastest | 2317 | 2054 | 0.900 |
| skewed.fastest | 2779 | 1238 | 0.445 |

The two prose cells are the row's worst and the record's named reopening target (`r139-fastest-prose-st-wall`).

**Census.** Four counter classes (`HashDist0`, `HashDist1`, `MissPairs`, `StepSum`) extend the `scan_census` feature, which no timing build compiles. One `prof enc 1 1` pass per shape, 32 MiB, bulk single-thread, level 1; distances are mean window bytes from the probed position back to the admitted candidate, the null fraction is the share of pair iterations that reach the miss ramp with both positions unemitted, and the step is the pair advance divided by the null pairs.

| Cell | pairs | positions | sequences | mean ML | dist0 | dist1 | null pairs | step per null pair | positions with no emit |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal | 5,187,110 | 10,374,220 | 2,434,333 | 9.57 | 26,451 B | 43,072 B | 53.3% | 3.81 | 76.5% |
| jsonreal | 1,453,779 | 2,907,302 | 901,183 | 34.25 | 32,350 B | 93,369 B | 42.5% | 4.45 | 52.5% |
| json | 2,436,815 | 4,873,373 | 1,652,431 | 17.28 | 5,396 B | 14,392 B | 37.5% | 5.41 | 37.7% |
| text | 3,818,820 | 7,637,640 | 2,417,961 | 11.97 | 23,674 B | 51,612 B | 37.9% | 3.30 | 41.5% |

Probe distance. The admitted candidate sits 26 KiB behind the cursor on textreal and 32 KiB on jsonreal, three times the 32 KiB L1d capacity on the record class and 0.8 of it on prose, and its second position reaches 43 and 93 KiB. The fold's `read8(win, cand)` is therefore the scan's one demand miss stream, one line per admitted probe, and the extend that follows re-reads the same line: R141's 10.5 percent fold-decision cycle share is that latency on the branch input. The line is an L1 fill that hits L2 at both positions on both payloads, measured below in [the fold's candidate read](#the-level-1-folds-candidate-read-is-an-l2-hit-r146), so the share is L2 latency and issue pressure rather than a DRAM stall.

Positions with no emit. 76.5 percent of textreal's probed positions and 52.5 percent of jsonreal's produce no sequence, and half the pair iterations (53.3 percent) find nothing at either position. The miss ramp buys almost nothing there: the pair advances 3.81 positions per null pair on textreal, i.e. a mean step of 1.9, because a match-dense parse resets `miss_count` every few positions. The multi-probe geometry sweep's ramp lever (`miss ramp shift 1`: +12.5 percent textreal wall for -5.37 points of level-1 ratio) remains the only knob on that volume and remains a ratio trade.

Literal collection and sequence emission are two passes. `TableEmit::emit` copies the pending literal run out of the window into the staging `Vec<u8>` (the `overrun::store_u64` + `publish_len` path for runs of 8 bytes or less, `extend_from_slice` otherwise) and pushes one 16-byte `SeqWord`; `encode_sequences` then re-reads both to build the literals section and the bitstream. The staging half is 23.4M Ir on textreal, 1.5 percent of the cell (18.3M in `alloc::vec`'s literal copy plus 5.1M in libc's `memcpy`), and the reading half is inside `encode_sequences`' 199.6M Ir, 12.4 percent. The row's two-pass literal and sequence staging is 1.5 percent of the cell to delete at best, so it cannot fund the round's bar on its own.

**The change it armed, priced.** The distance row says the fold's two candidate loads are the scan's cache-latency event, so the form resolves and loads both candidates above the repcode prefilter: the ~20 instructions of gate, OR-folded compares and seed probe then execute under the two window loads instead of behind them, at zero instruction count. Byte-identical by construction and by measurement (the four shapes' frame xors equal the base build's), the form reads a loss on every cell: position-balanced interleaved `matrix --mode enc-st --parallel 1 --budget-ms 200 --level 1`, six rounds a side, the two binaries alternating position per round, medians of zstdx MiB/s —

| Cell | base | fold hoisted | delta |
|---|---:|---:|---:|
| json.fastest | 676 | 654.5 | -3.2% |
| text.fastest | 337.5 | 335 | -0.7% |
| jsonreal.fastest | 906 | 901.5 | -0.5% |
| textreal.fastest | 295 | 290 | -1.7% |

The per-round base ranges are 672-677 on json and 293-296 on textreal against the form's 636-660 and 287-291, so json and textreal are disjoint in the wrong direction. The mechanism is register pressure: `cand0`, `cand1` and the two `m` words stay live across the repcode block, which holds `pidx`, the two rep words and the seed pointer, and this loop's allocation is the recorded saturated one. The refusal and its reopen condition are in [the matcher negative results](../negative/matchers.md#the-level-1-scans-fold-hoist-r146).

Reproduction. `cargo build --release -p zstdx-bench --features scan_census` then `zstdx-bench prof enc 1 1 bench/corpus/<shape>.raw` prints the census block, whose new line is `census probe: dist0=… dist1=… miss/pair=… step/pair=…` (the step is over all pairs; divide by the null fraction for the null-pair step). The A/B is `matrix --mode enc-st --parallel 1 --budget-ms 200 --shape json,text,jsonreal,textreal --level 1` on the two binaries under the exclusive machine lock, alternating which binary runs first. The hoisted form is `zstdx-targets/r146-f/r146-fastest-fold-hoist.patch` beside `zstdx-bench-hoist`.

### The level-1 emit's two-pass staging (R146)

The census above left the row's emit as the largest named non-scan term: `push_seq_packed` copies every literal run into a staging `Vec<u8>` and pushes one 16-byte `SeqWord`, and `encode_sequences` re-reads both to build the literals section and the bitstream. This pass priced fusing the emission into the scan. The fusion is blocked by the table order and the staging it can delete is 1.8 percent, so it is refused; the mechanism and the refused reshaping are in [the matcher negative results](../negative/matchers.md#the-level-1-emits-two-pass-fusion-r146).

Callgrind self cost per 32 MiB level-1 bulk single-thread encode, `prof enc 1 1` on a release build with debug info (`RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"`):

<!-- prettier-ignore -->
| 32 MiB level 1 | textreal | text | json | jsonreal |
|---|---:|---:|---:|---:|
| cell Ir | 1,605.90M | 1,337.58M | 948.85M | 539.49M |
| sequences | 2,434,333 | 2,417,961 | 1,652,431 | 901,183 |
| `encode_sequences` | 199.61M (12.43%) | 198.27M (14.82%) | 135.50M (14.28%) | 73.89M (13.70%) |
| its Ir per sequence | 82.0 | 82.0 | 82.0 | 82.0 |
| `pack_seq` in the scan | 43.12M (2.69%) | 38.48M (2.88%) | 30.45M (3.21%) | 16.90M (3.13%) |
| `choose_tables_fast` | 23.87M (1.49%) | 23.72M (1.77%) | 16.25M (1.71%) | 8.93M (1.65%) |
| literal and sequence staging | 29.11M (1.81%) | 24.27M (1.81%) | 17.97M (1.89%) | 9.37M (1.74%) |

The post-pass reads 82 instructions per sequence on every payload, i.e. the same body at four different sequence densities, and the staging is the same 1.8 percent of each cell. `perf record` over a twelve-iteration level-1 pass on textreal puts `encode_sequences` at 11.68 percent of cycles and the staging's `memmove` at 0.87, and `perf annotate` inside the symbol reads 19.2 percent of its samples on an instruction with a stack operand, 2.2 percent of the cell.

**The order constraint.** `encode_sequences` seeds the three tANS states from the last sequence and walks backwards, one transition per channel per sequence, and every emitted value is a function of the block's ll, ml and of tables. `choose_tables_fast` selects those tables from the histogram of all of the block's codes, so no per-sequence transition exists before the block's last sequence has been emitted. A scan-time emit would have to fix a table ahead of the block's close and would rewrite the bitstream of every block whose selected mode differs from the guess.

**The code fusion is already landed.** The other form the census named, staging only what the emitter cannot reconstruct, is this tree's current shape: `seq_codes::pack_seq` computes the three wire codes and the merged add-bit payload inside the emit path (2.7 to 3.2 percent of the cells), and the block encoder reads no (ll, ml, of) triples. What it still reads is the packed word, two loads per sequence, 2.4 percent of the post-pass and 0.2 to 0.4 percent of the cell.

**The refused reshaping.** The pass's own stack traffic was the one remaining candidate inside the term: the three epilogue-only `table_size.ilog2()` results sat beside the states in the preheader and stayed live across the loop. Computing them after the loop drops the symbol's stack-operand instructions from 81 to 76 and costs 0.76 percent more instructions per encode (32,343,713,603 against 32,100,332,604 over twenty textreal encodes), because the loop's allocation re-rolls into a larger frame. Refused, patch and binary at `zstdx-targets/r146-s/r146-seqpass-loghoist.patch` and `zstdx-bench-hoistlog`.

Reproduction. The census is `valgrind --tool=callgrind` over `zstdx-bench prof enc 1 1 bench/corpus/<shape>.raw` with `callgrind_annotate --inclusive=no --threshold=99 --show=Ir`; the symbol rows quote self cost. The cycle and per-instruction shares are `perf record -F 2000` and `perf annotate` over `prof enc 1 12`; instruction counts are `perf stat -e instructions:u` over `prof enc 1 20`, reproducible to 0.01 percent on one binary.

### The level-1 fold's candidate read is an L2 hit (R146)

The census above leaves the candidate load's memory class open: the admitted candidate sits 26,451 B behind the cursor on textreal and 32,350 B on jsonreal, near the 32 KiB L1d, so the distance funds a structural form (a resident near-field slice of the table, a candidate in the head slot, a consumed word) only if the read is a fill. The fold-hoist refusal in [the matcher negative results](../negative/matchers.md#the-level-1-scans-fold-hoist-r146) infers from its loss that both loads are L2 hits; this pass measured it instead. The x axis is the one stated in the census section above: `AbReport::print`'s x is zstdx time over libzstd time, so the row's worst cells, textreal.fastest at x1.541 and text.fastest at x1.478, are deficits, and this pass asks whether memory can move them.

**Method.** `valgrind --tool=cachegrind` over `prof enc 1 1 bench/corpus/<shape>.raw` on the release build with debug info (`RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"`), with the hierarchy set to this box's L1d (`--D1=32768,8,64 --I1=32768,8,64`) and two last levels, `--LL=1048576,16,64` for the 1 MiB L2 and `--LL=33554432,16,64` for the 32 MiB L3, then `cg_annotate --show=Ir,Dr,D1mr,DLmr` for per-source-line attribution. The hardware cross-check is the Zen4 `ls_dmnd_fills_from_sys` group plus `cycles` and `instructions` on the timing binary over `prof enc 1 20` of each payload.

Per-line counts. `m0`/`m1` are the two `(cand == idx) | ((read8(win, cand) ^ v) << FOLD_SHIFT)` lines, one candidate load each per pair iteration; `DLmr` is the last-level read-miss count under the named model.

| 32 MiB level 1 | textreal | jsonreal |
|---|---:|---:|
| pairs, positions | 5,187,110, 10,374,220 | 1,453,779, 2,907,302 |
| `m0` load: Ir / D1mr / L2-model DLmr / L3-model DLmr | 41.08M / 3,625,016 / 91,803 / 0 | 11.20M / 777,043 / 32,582 / 0 |
| `m1` load: Ir / D1mr / L2-model DLmr / L3-model DLmr | 30.81M / 3,294,327 / 86,091 / 0 | 8.40M / 650,670 / 29,319 / 0 |
| candidate L1 misses per pair | 1.33 | 0.98 |
| admitted probes per pair (`hashprobe0` + `hashprobe1`) | 0.456 | 0.535 |
| `back_extend_len`'s `read8(start-8) ^ read8(cand-8)` | 2.42M reads, D1mr 0, DLmr 0 | 0.84M reads, D1mr 13, DLmr 0 |
| head-table read `unsafe { *self.ptr.add(h) }` | 10.37M Ir, D1mr 7.73M, DLmr 364 | 2.91M Ir, D1mr 1.81M, DLmr 309 |
| cell D1 misses per encode, read + write | 25.33M | 7.62M |
| hardware `ls_dmnd_fills_from_sys` per encode | 25.01M | 7.04M |
| of which `local_l2` | 24.25M, 97.0% | 6.61M, 93.8% |
| of which `local_ccx` (L3) | 554K, 2.2% | 275K, 3.9% |
| of which `dram_io_near` | 213K, 0.85% | 98K, 1.4% |

The model is consistent with the counters: its D1 misses per encode, read plus write, are 25.33M on textreal against 25.01M demand fills and 7.62M on jsonreal against 7.04M.

**Reading.** The candidate read is an L1 miss that hits L2 at both positions on both payloads. Under a 1 MiB last level, 2.5 percent of the position-0 and 2.6 percent of the position-1 misses leave it on textreal and 4.2 and 4.5 percent on jsonreal; under a 32 MiB last level the two candidate lines read **zero** last-level read misses on both payloads, so no candidate load at 26 or 32 KiB reaches DRAM. The hardware split agrees at the whole-cell scale: 94 to 97 percent of all demand fills are served by the local L2 and 0.85 to 1.4 percent by DRAM.

Two structural facts fall out of the per-line counts. The candidate L1-miss stream is larger than the admitted set, 1.33 misses per pair against 0.456 admitted probes on textreal, because `resolve` admits most head entries as in-range and the 6-byte compare then rejects them; the probe distance the census reported is the admitted subset's. And the scan's other random stream, the head-table read, is also an L2 stream, 7.73M L1 misses and 364 last-level misses on textreal.

**The extension behind the candidate re-reads that line and pays nothing.** `back_extend_len`'s word pair ending at the candidate is `read8(win, cand-8)`, which lands in the fold's own line or the line directly before it, and it reads 0 and 13 L1 misses over 2.42M and 0.84M reads with zero last-level misses. The forward `extend_match`'s first word pair is exactly the fold's two loads on the same line, so its misses are line crossings past the candidate's line; its last-level misses, 147,561 on textreal and 368,560 on jsonreal (27.3 and 69.5 percent of the two cells' read misses), cannot come from the hash arm, whose candidate sits 26 to 32 KiB back, so they are the repcode arm's arbitrary offsets and long tails. That is the row's DRAM stream and it has an offset geometry, not a probe-distance one.

**Consume.** The candidate line cannot be consumed rather than reloaded, because nothing behind it reloads the line from memory: the fold's load is the only fill on it and every later read of it is an L1 hit, which is the register-side twin of R143's finding that a second hint on a line the first already has in flight is an L1 access rather than a fill. What is left is the word: `extend_match`'s first comparison is exactly the xor the fold already computed, so an extend seeded with it would skip two L1 loads and its first iteration for 0.456 admitted probes per pair, 2.37M calls on textreal. Its ceiling is the extend asm line's own volume, 46.84M Ir of 1,609.0M, of which the first iteration's two loads and compare, about seven instructions on each of the 2.37M calls, are 1.0 percent of the cell, against the round's 2 percent of wall at the cell's 0.4 exchange rate and the saturated allocation every live-range change re-rolls. No form is built.

**Close.** The distance is not a DRAM miss stream, so the row's memory story on this site is closed: the fold's 10.5 percent cycle share is L2-hit latency and issue pressure that the out-of-order window already covers, which is the fold-hoist loss read from the memory side, and textreal.fastest x1.541 and text.fastest x1.478 keep their deficit in the spine's per-event issue volume. The row's DRAM sits in the repcode extend arm, filed as `r146-fastest-repcode-extend-fill`.

Reproduction. `CARGO_TARGET_DIR=zstdx-targets/r146-c/dbg RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none" cargo build --release -p zstdx-bench`, then `valgrind --tool=cachegrind --cache-sim=yes --branch-sim=no --D1=32768,8,64 --I1=32768,8,64 --LL=<1048576|33554432>,16,64 --cachegrind-out-file=<out> <bin> prof enc 1 1 bench/corpus/<shape>.raw` and `cg_annotate --show=Ir,Dr,D1mr,DLmr <out>`. The counters are `perf stat -e ls_dmnd_fills_from_sys.all,ls_dmnd_fills_from_sys.local_l2,ls_dmnd_fills_from_sys.local_ccx,ls_dmnd_fills_from_sys.dram_io_near,cycles,instructions <bin> prof enc 1 20 bench/corpus/<shape>.raw`. Outputs are `zstdx-targets/r146-c/cg-l2-<shape>.out` and `cg-l3-<shape>.out` with their `.ann.txt` annotations beside the `build`, `dbg` and `census` target directories.

### The level-1 repcode extend's fill (R146)

The candidate-read close left the extend loop's repcode arm as the row's named DRAM home (`r146-fastest-repcode-extend-fill`). This pass measured that arm's address geometry and priced the one form the geometry leaves. The x axis is the one above: `AbReport::print`'s x is zstdx time over libzstd time, so textreal.fastest x1.541 and text.fastest x1.478 are deficits.

**Geometry.** The census's new line, `census rep: gate_dist=… hit_dist=… hit_ml=… hit_le_1k=… hit_le_32k=… hit_le_1m=…`, samples the offset history at the prefilter's window-bound test (every pair) and at a first-position repcode hit, and sums the hit's forward extension. One `prof enc 1 1` pass per shape, 32 MiB, bulk single-thread, level 1:

| Cell | rep hits/pair | hits | mean offset | mean forward ML | ≤1 KiB | ≤32 KiB | ≤1 MiB | prefilter mean offset |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal | 0.010 | 52,571 | 21,938 B | 17.18 B | 31,005 | 15,216 | 6,350 | 32,846 B |
| jsonreal | 0.037 | 54,091 | 73,522 B | 57.34 B | 11,551 | 25,257 | 17,283 | 59,787 B |
| json | 0.192 | 467,427 | 521 B | 16.62 B | 438,145 | 28,405 | 877 | 4,111 B |
| text | 0.013 | 48,866 | 13,834 B | 16.70 B | 30,947 | 13,848 | 4,071 | 32,764 B |

No repcode offset reaches past 1 MiB on any shape, so the candidate's own line is an L2 class address that the watch history holds, not a random far reach. The arm's forward run is 17 bytes on prose against 57 on the record class, which prices how far past the candidate's line the extension walks.

**What the arm touches, and what already holds it.** Each hit extends `win[cand..cand+ml]` against `win[pidx..pidx+ml]` with `cand = pidx - rep[0]`. The candidate's first line is not this arm's to demand: the prefilter's own compare load, `read4(win, pidx - r) ^ read4(win, pidx)`, reads exactly those four bytes one compare earlier, and the recorded base run's annotation puts that load's line at 5,187,110 reads, 124,896 L1 misses and **zero** last-level misses on textreal — the start line never leaves L2, and the extension's first word pair is an L1 hit on both sides. The fold's candidate load is a different address class (26 to 32 KiB behind, the section above), so nothing the fold loaded reaches this arm's start either. What is new on this arm is only the line each match *crosses into*, about 0.27 per side per match on textreal and 0.9 on jsonreal at those mean lengths, once per crossing.

**The extend line's last-level misses are a first-touch stream across all call sites.** The recorded base run attributes 147,561 last-level read misses to the `extend_match` asm line on textreal and 368,560 on jsonreal, 27.4 and 69.5 percent of the two cells' read misses, and the same runs read 539,130 and 530,115 total read misses against the 524,288 lines of a 32 MiB window: the cell's read misses are essentially one compulsory first touch per window line under a model with no prefetcher, and the extend line owns the share of those touches it happens to make first. The repcode arm cannot be that share by volume: it runs 1.3 percent of textreal's extends (52,571 of 4.01M) and 5.5 percent of jsonreal's (54,091 of 992K), and its crossing bound is 0.55 new lines per hit on textreal and 1.8 on jsonreal, i.e. 29K and 97K lines, 20 and 26 percent of the extend line's misses and 5.5 and 18 percent of the two cells' read misses. The hardware split caps the whole term harder: 213K and 98K `dram_io_near` demand fills per encode, 13.6 and 6.3 MB, against the cells' 109 and 35 ms, is 1.3 and 1.8 percent of wall at 10 GB/s, with 97.0 and 93.8 percent of all fills served by the local L2. The repcode arm is a five-digit share of a term worth 1 to 2 percent, so it cannot fund textreal.fastest x1.541 or text.fastest x1.478; those keep the spine's per-event issue volume.

**The priced form, landed.** The geometry leaves exactly one address to start earlier: the line after the candidate's own line, since the arm's own compare load already demanded the first. `prefetch_line` (the `prefetch_l1` hint shape) issues it at the prefilter's hit, before the extend's first word, and the form is byte-identical by the mandated gate. Position-balanced interleaved `matrix --mode enc-st --parallel 1 --budget-ms 200 --shape json,text,jsonreal,textreal --level fastest,fast,balanced`, six rounds a side, the two binaries alternating position per round, medians of zstdx MiB/s —

| Cell | base | continuation prefetch | delta |
|---|---:|---:|---:|
| json.fastest | 673.5 | 683.0 | +1.41% |
| text.fastest | 337.0 | 339.0 | +0.59% |
| textreal.fastest | 293.5 | 293.5 | +0.00% |
| jsonreal.fastest | 911.5 | 913.0 | +0.16% |
| json.fast | 441.5 | 442.0 | +0.11% |
| text.balanced | 865.0 | 860.5 | -0.52% |

The json.fastest ranges are disjoint, 670-678 against 678-684, which is the crossing class the form consumes: 57-byte rep matches cross the candidate's line on most hits. text.fastest's 17-byte matches cross a quarter as often, so its +0.59 sits inside the cell's 333-342 range overlap, and textreal.fastest reads the same median. The fast and balanced rows run no fast-family scan at all, so the code path is absent there and their moves are the session's drift (jsonreal.fast 721-752 against 723-739, textreal.balanced 60-61 against 53-61, both overlapping). The form is a record-class-only lever, landed at that narrowness.

Reproduction. `CARGO_TARGET_DIR=zstdx-targets/r146-rf/census cargo build --release -p zstdx-bench --features scan_census` then `zstdx-bench prof enc 1 1 bench/corpus/<shape>.raw` prints the block. The extend line's per-line counts are the recorded base run's `cg_annotate` line for `core::arch::asm!` in `hash.rs`. The form's A/B is the `matrix` command above on the two binaries under the exclusive machine lock, alternating which binary runs first; outputs are `zstdx-targets/r146-rf/ab/r<round>-<arm>.txt` beside the `base`, `cand`, `census` and `dbg` target directories.
## Fast

### Tier choice and skeleton

The Fast tier first used chain plus lazy, but libzstd level 3 is dfast. The hot 2.5 MB table with per-position insertion and lazy's doubled search left json 2.73x behind and text 3x slower than Fastest. After the dfast port, json gained 80% at 175 to 314 MiB/s with ratio 5.47 to 5.33, overtaking zstd-3's 5.31, and text gained 154%.

The skeleton uses two tables, hash8 2^17 with prime `0xCF1BBCDCB7A56463` and hash5 2^16 reusing the chain buffer. It inserts then probes, pipelines two positions, upgrades to a long probe at ip+1 after a short hit, catches up backward, and pre-probes the repcode at ip+1. It performs zero table insertion inside a match, backfills four anchors into both tables after a match, and runs an immediate repcode loop.

The emission path slimmed to a 16-byte `SeqWord` single stream. Codes, add-bits and add-bit widths move from three streams into one, so three pushes become one. Push and pack must be `inline(always)`, because plain `#[inline]` leaves them uninlined and still costs 6.8%. Sequences with no literals, which are 50% of json and all rep chains, skip the literal copy, and probes become conditional moves. Json moved from 314 to 366 MiB/s.

The miss step became stateless at `1 + (ip-anchor)>>8`, dropping the per-256-jump counter pair. The backfill predicate became exact, meaning it backfills only when the match covered the probe position, which replaced the step<4 proxy. Json gained 1.7% and text 2.6%.

### Code layout and constants

The two-phase scan loop and `inline(always)` on `rep_chain` mirror the Fastest split. This loop's live set is larger because it carries two tables and two hash logs, so the dead weight cost more. Gungraun measured fast json and text at 5.7% and 5.4% fewer instructions, skewed 8.1% and random 5.7%. Wall moved json.fast 371 to 387 MiB/s (x1.29 to 1.25), text.fast 10821 to 12033, and skewed.fast x1.37 to 1.31.

Distance resolution and an index-space rep probe on 2026-09-11, the same two rewrites as the Fastest steady body, land bigger here because the dfast body carries two tables and two resolves per position. Gungraun measured fast json and text at 9.7% and 8.4% fewer instructions. Wall sits at x1.22 to 1.25 against zstd-3, with the instruction cut the solid part because between-run drift is 5%.

`DfastEmit::emit` moved from `#[inline]` to `inline(always)`. The phase-split macro instantiates call sites twice, halving the inliner's budget per copy, so plain `#[inline]` flips to an outlined call in the steady phase. The calling convention was the tax: three stack-passed arguments, repcode round-tripping memory, `Vec` pointer, length and capacity loads through `self`, and prologue and epilogue, about 50 of the outlined body's 170 instructions per sequence over 1.21M calls and 26% of the whole fast encode on dll32. Inlined, the sequence push and anchor writes fold into the loop like libzstd's storeSeq, and no layout lottery materialized because all four shapes improved. Output is byte-identical. Gungraun measured fast json 8.2%, text 7.5% and skewed 1.3% fewer instructions, with the fastest tier bit-for-bit unchanged because `TableEmit::emit` was already `inline(always)`. Interleaved wall moved dll100 335 to 359 MiB/s (x1.47 to 1.35), json 386 to 421, text 11055 to 11616 and skewed 184 to 199. Balanced, best and opt moved within 1% because their `emit_chain` was already inlined and had no separate symbol at level 6.

The scan's MT ramp gate became a `const RAMPED: bool` instantiation on 2026-09-16. The loop had carried the gate as three live u64 values plus per-site never-taken branches on every disarmed frame, which covers all bulk single-thread paths and MT jobs without `ZSTDX_MT_RAMP_BYTES`, and the dfast loop paid a spilled `end` reload on its match path at `cmpq $0x0,0xc0(%rsp)`, 1.4% of dll100 samples. The loops are now `const RAMPED: bool`, dispatch keys on `RampGate::is_armed()` with the chain keeping the dynamic form, and the false instantiation folds `ramp_blocks` and `ramp_ext_floor` to nothing and frees the registers. Output is byte-identical under the full-ladder dump, dll100 l1, l3 and l9 emitframe gates and 188 plus 16 tests. Interleaved dll100 fast moved 359 to a 362-381 range with a median of 372 over nine rounds, +3.5% and x1.211 to 1.16, while fastest stayed flat because its dll wall is entropy and insert bound rather than this loop's registers. The matrix read json.fast x1.075 and text.fast x0.548, and both fastest cells stayed in band, so the doubled instantiation count cost no layout regression.

Const-generic logs instantiated the dfast scan's two hash shifts on 2026-09-16. The body owned the tier's remaining dll100 gap at 1.42x C's instructions on a 4 MiB dll slice: 145.0M against 101.8M callgrind instructions under the same toggle as `ZSTD_compressBlock_doubleFast`, about 63 against 45 instructions per miss iteration. The small-table shift reloaded from the stack every iteration as `shr rax,cl` plus a `[rsp+0xa8]` load, the long-table shift held a register and still reloaded per pass, and gcc's C loop pays the same class. `start_matching_dfast` now takes `const LONG_LOG` and `const SMALL_LOG`, dispatches on the tables' actual lengths, and instantiates the two full rows at 17/16 and 18/18 with immediate shifts, removing two shift values from the live set while the window pointer stays live across the loop. Clamped-window inputs take a `RUNTIME_LOG` instantiation identical to the old code. Callgrind measured dll4 145.0M to 138.0M, down 4.9% and at 1.356x C, and json4 73.2M to 70.0M, down 4.4%. Interleaved wall moved dll100 fast +3.4% at 198 to 205 MiB/s and json fast +3.6% at 446 to 462 over nine rounds each. Two C-parity restructures of the same loop were falsified the same day: the loop's saturated register budget re-rolls allocation on every added live value, so only register-negative changes convert, as recorded in the [matcher negative results](../negative/matchers.md).

### Window

The window grew from 1 MiB to 2 MiB (W21) on 2026-09-12. Libzstd's levels 3 through 9 all run windowLog 21, and on large real binaries the window decides ratio. A control experiment on the 100 MB ELF-concat corpus from `bench/gen_big.sh` capped libzstd-3 at wlog 20 and landed within 0.03% of our old 1 MiB output at 42,050,022 against 42,063,166 bytes, so same-window our dfast was already at parity. The 2 MiB window then moved both sides: dll fast went 42.06 MB to 30.19 MB, 28% smaller and 8.1% denser than libzstd's own L3 at 32.86 MB, while running 39% faster at 236 to 329 MiB/s, because longer matches shrink both the scan and the literal stream. Json ratio fell 1.2% from 6,262,491 to 6,339,383, exactly libzstd parity because both use W21, text and skewed sizes are bit-identical, and speeds rose 4% on json to 387 MiB/s, 11% on text to 12045 and 12% on skewed to 183. The pre-u32-table falsification, json -1.1% and -4% speed, did not reproduce under the current matcher.

### dll shape and emission costs

The dll shape has avg_ll 3.58 against json's 0.72 and avg_ml 10.9 against 15.3, so it is literal-heavy with short matches. Its L1 load misses run 1.72 per byte against json's 0.79 because the hash spread is near-uniform and table probes stop hitting L1. At matched windows the residual speed gap to libzstd-3 is x1.35 at 359 against about 480-560 MB/s after the emit inline.

Callgrind on dll32 against the zstd CLI's `ZSTD_compressBlock_doubleFast` with storeSeq inlined decomposed the gap. The miss-loop bodies are near-identical at about 45 against 47 instructions per iteration at the same `1 + run>>8` step, so an earlier reading of three times more scanned positions did not reproduce, and sequence and average literal-length counts differ because our output is denser. The excess was `DfastEmit::emit` at about 170 instructions per sequence, outlined with an 8-argument call, rep through `&mut` memory, `Vec` fields loaded through `self` and unprovable-order sub checks, against libzstd's inlined storeSeq and anchors, plus the literals pipeline whose huff0 stream half is now closed by the dual-accumulator port on the [encoding page](encoding.md). We win 2x on `encode_sequences` at 74.6M against 158.1M instructions. Wall on this shape is cycle-parity with the CLI's compress worker, and the CLI's headline number pipelines I/O on a second thread.

The dll100 shape refresh on 2026-09-16 measured avg_ll and avg_ml at 9.56 and 11.98 at l1, 3.59 and 15.45 at l3, and 4.52 and 26.42 at l9, so the recorded avg_ml 10.9 fast-tier shape is the pre-2026-09-15 corpus. Sequence counts run at parity with libzstd at l1 and l3 and 29% below at l9, so the presumed parse-density lever does not exist. Sizes against the zstd crate bulk single-thread are 48.89 against 47.92 MB at l1 (+1.88%), 30.19 against 30.87 at l3 (-2.23%) and 22.39 against 22.70 at l9 (-8.40%).

### Covered fill

The fastest tier's dll100 decomposition put `insert_covered`, the dense interior fill for matches of 16 bytes or less at about 36M inserts per 100 MB, at 8.1% of cycles, while C's fast tier pays exactly two anchors per match at `start+2` and `end-2`. Dual anchors everywhere, C's exact policy, costs dll100 0.46% size for 7.3% wall, json 1.58% and text 3.04%, with the pre-regeneration falsification measuring worse. Stride 2 costs dll only 0.042%, because the pair-pipelined scan probes adjacent positions and any two consecutive probes cover both stride parities, so a phase-shifted future scan still hits within one byte. It costs json 0.90% and text 1.40%, because the second parity's value is 20 times more shape-skewed: dll's duplicated mass has many earlier copies to hit at any phase, while a json or text tile's only copy must be hit at the shifted phase.

The landed policy selects `CoveredFill::{Dense,Strided}` per block from the previous block's parse, requiring at least 64 sequences and at least 4 literal bytes per sequence. Dll fires on 645 of 799 blocks carrying 77.7% of the fill coverage, json's per-block average literal length sits tightly at 2.60 to 2.99, text's at 1.00 to 2.64, and skewed only fires on sequence-poor literal tails barred by the floor. The branch lives inside the outlined `insert_covered`, never in the scan loop. Dll100 fastest size moved 48,825,383 to 48,804,295, down 0.043% because halved newest-wins churn keeps older far entries alive, at 354 to 358 MiB/s over 11 interleaved rounds (+1.1%, and +1.7% in an earlier seven-round session). About 45% of the ungated ceiling converts, and the rest pays the rolled strided loop's per-insert overhead and the dormant branch. Json and skewed wall stayed flat, and text.fastest gained 7.7% from a layout roll in that build's favor, the documented ±7% to 12% class. The corpus is byte-identical everywhere under the 30-file full-ladder dump, json and text 1M, all three emitframe modes across json, text and skewed, dll100 l3 and l9, and dll100-mt4 roundtrips at 48,817,644. Gungraun small-band dormant instructions moved +0.22% to +0.52% on json and text and +0.09% to +0.13% on random. The unrolled stride-2 pair form loses 1.2% wall to the rolled one, and the gated dual-anchor extreme at +3.7% wall and +0.54% size is rejected on the dll100 size axis, both recorded in the [matcher negative results](../negative/matchers.md).

### Zero-add-bit pack path

LL codes 0-15 encode the literal length itself and ML codes 0-31 encode ml-3, both with zero add bits. When `ll < 16 && ml < 35`, the whole `pack_seq` pack degenerates to `bsr` plus ORs, with no lookup and metadata load pairs and no variable-shift add merge. LLVM builds the `(1<<log)-1` mask as `0x80000000 >> log; dec`, and that path disappears. Coverage is 99.997% of LL and 96.5% of ML on json.fast, and dll's averages of 3.58 and 10.9 sit deep inside. Text's average ml of 557 sits outside, but it emits about 30 times fewer sequences per MiB. Skewed's ll < 16 share is only 63.5%, yet branch misses measured exactly equal at 6.89M on both builds because its gap sequence is locally regular. Gungraun measured fast json and text at 4.5% and 4.2% fewer instructions, fastest at 1.7% and 2.1%, and balanced at 0.3% and 0.6%, with skewed, random and zeros flat. Wall stayed within noise on every re-measured cell at json 431, dll100 358-363 and skewed perf-stat cycles -1.2%, because the fast tiers' wall on the 32 MiB shapes stays branch and latency bound and the cut targets literal-volume shapes on drift-free machines.

### Per-sequence emit diet

The real-corpus L1 attribution pass (recorded in `bench/scratch/l1-attrib`) put the fast row's deficit against libzstd almost entirely in per-sequence fixed costs: on jsonreal the emit chain plus the covered fill hold 52.6% of the matcher's instructions at 901183 sequences, 253 of the 482 matcher instructions per sequence, while the entropy backend is already ahead. Two per-sequence taxes were cut, both byte-identical by construction.

The covered fill's calling convention was the first. The general `insert_covered` takes eleven arguments, five through the stack: a 24-byte `Option<TableHandle>` passes by reference to a caller-built stack temporary, and four scalars ride the stack after it, so each of the scan's five emit sites paid the setup, the call and a context reload after the return — measured at about 18 instructions per emitted sequence in the release disassembly. The fast family has no chain table, no origin and no dictionary fill, so `TableEmit::emit` (the fast rows' only emit; chain rows go through `emit_chain`/`emit_linked`, and dfast and row carry their own contexts) now calls the outlined `TableEmit::insert_covered_fast`, a `&self` method carrying `win`, `start` and `match_len` in registers while the fill constants load off the memory-resident context once at entry. The general form became chain-only and takes the links handle directly, which also drops the `Option` materialization from every chain rep-1-chain emit.

The literal store budget was the second. `push_seq_packed`'s short-literal path re-checked the capacity per push (`reserve(8)`, about 5 instructions per sequence on every strategy), because the old covering reserve was established piecemeal. The scan now establishes the whole budget once at `start_matching_codes` entry — the pending span `[anchor, block_end)` plus 8, the `overrun` module's per-block contract, valid because each block byte enters the literal stream at most once and the 8-byte word store may overrun the published length by 7 — and every scan funnels through that entry: `compress_block`, the splitter's re-stage and `reach_probe` alike.

Gungraun against the pre-change build, per hunk bisected (the two landed hunks alone): fastest json -6.04% and text -3.40% Ir, fast -0.30% to -0.71% across its shapes, best skewed -1.61% from the chain-only links form, opt -0.12% to -0.34%, balanced and ultra flat within ±0.15%, and fastest skewed +0.24% as the placement class's lone outlier. A third hunk, replacing the seq_codes interval-compare tails with bit-scan ladders (and a cold-outlined wide path), read fastest text -6.49% but json -5.24% against the shipped hunks' -6.04%, opt +0.17% to +0.24% and best json +0.33%, a placement-dominated mix recorded in the [matcher negative results](../negative/matchers.md), and was dropped. Locked interleaved wall on the real corpus moved L1 bulk ST jsonreal from 814 to 856 MiB/s (x1.374 to 1.308) and textreal from 240 to 247 (x1.874 to 1.826), dll100 from 503 to 522 (x1.024 to 0.989, at parity), and stream ST jsonreal from 785 to 822 (x1.268 to 1.234) and textreal from 244 to 252 (x1.730 to 1.693). Gates: byte-identical full-ladder bulk and stream dumps, the debug, paranoid, no-default-features and release test suites, and a clean 168-cell ratio sweep.

## Row matcher rows 5-12

### Landing

Rows 5-8, the old chain rows `chain(19,18,·,4,0)` through `chain(20,19,·,8,2)`, run libzstd's row matcher storage as of 2026-09-20. Libzstd's own L5-8 rows in `clevels.h` are H19/H19/H20/H20 with S3/S3/S4/S4, a rowLog of `BOUNDED(4,searchLog,6)` equal to 4, attempts `1<<min(S,rowLog)` at 8/8/16/16, greedy/lazy/lazy/lazy2 and mml 5. Our rows apply this storage under the chain scan's selection semantics: literal-aware lazy walk, store gate, rep probes, rep1 continuation, seed probe, miss ramp and backward extension, with `parse_chain`'s scan loop and the candidate source swapped. The chain rows' link chase was latency-bound at about 66 cycles per step over the 4-6 MiB two-table working set, while a row holds its 16 candidates in one cache line with no dependent loads between them.

### Layout deviations

Five layout deviations from libzstd are each measured. The tag packs into the entry's top byte above the position's low 24 bits as `(tag<<24)|((pos+1)&M24)`, with 0 as the sentinel, and the rebuild resolves uniquely in `[pos-2^24, pos)` against the scanning position with the 4 MiB-or-less window arbitrating. This gives one table and one line per row instead of libzstd's u32 `hashTable` plus u8 tag table, and the mask compare becomes lane-wide through `srli_epi32`, `cmpeq_epi32` and `movemask_ps` with one bit per entry, which the pitfalls entry explains is load-bearing.

The cycling insertion head, libzstd's `ZSTD_row_nextIndex` stored in its tag-row byte 0, lives in a parallel one-byte-per-row array of 32-64 KiB, L2-resident and off the entry line. No slot is burned on head storage, giving 16 usable slots against libzstd's 15, and the fill loop's head load never serializes behind its own cold-line stores. The array clears per job with the head table because slot choice is output-shaping state under the pooled-state determinism contract.

The search is two-phase like libzstd's `matchBuffer`. Phase 1 collects in-reach tag matches with each candidate's window line prefetched, because the beat-check reads are independent multi-MiB-window misses and an inline verify serialized them, and phase 2 verifies. The reach check and candidate rebuild work entirely in the 24-bit wrap domain, where `((pos+1)-entry) mod 2^24` is the true distance because the packing bias cancels, so phase 1 is one u32 subtraction per candidate with no 64-bit rebuild. The iteration is head-ordered newest-first with a rotated mask where bit i is slot `(head+i)&15` and no early break, because pooled-state residue and the search-time rep-advanced insert leave mixed ages in a row, and a break would cut the walk short of newer in-window candidates behind one stale entry. The ramp gate folds out of the per-candidate loop through a `RAMPED` const generic, the fast loop's discipline.

### Retention and fill

Retention is the ratio mechanism. A cycling-head row keeps the 16 newest same-bucket entries in FIFO order over insertion, which is position order. A position-indexed slot at `pos&15`, tried first for its one-blind-store fill, keeps the newest entry per phase class and loses a twin to the first same-row same-phase insert, with probability `(1-1/16)^k` against 1 for k below 16. That form cost text.l5 6.4% and json.l5 4.3% size over the LRU form at equal everything else. The LRU head costs the fill one extra load and store per insert against the phase slot's blind store and won on every shape.

Covered fill follows libzstd's `ZSTD_row_update_internal` policy: dense through a 384-byte span, then head 96 and tail 32 with the middle skipped. The chain's old dense-64 and stride-4 grid skips three of four boundary anchors, and a row's fixed capacity makes every skipped anchor a permanently lost candidate, which cost text.l5 0.9% size on the stride form. On the interiors above 384 bytes that text rides rep codes over, the dense form also pays about 5x the fill volume. Text is 99.6% match bytes, and the skip alone moved text.l5 x1.47 to x0.60 against libzstd, the single largest speed lever of the landing. A stride-4 middle variant with head 96, stride 4 and tail 32 bought dll32.l8 -0.9 percentage points and was declined as a `--file`-only class against a corpus-shape speed axis.

The miss step stays the chain's ramp `1+miss>>2` rather than libzstd's anchor-distance grid `1+(pos-anchor)>>8`. Re-measured on the row, libzstd's step costs json 1.4% to 2.9% size and 12% to 14% speed for about 0.6% of text's, because the ramp's skipped positions are a ratio win on rep-dense shapes and the row's cheap probes were not the dear side. Attempt counts stay at libzstd parity at 8/8/16/16. Halving l7 and l8 to 8, the old chain rows' depth halving retried on the row, bought json l7 and l8 -13% to -15% time for +1.6% and +0.9% json, +1.2% and +1.0% text and +1.0 to 1.2 percentage points dll size, and the tier's ratio identity refuses the trade at the ladder's middle.

### Results and gates

Results on bulk single-thread against zstd at the same numeric level: json levels 5-8 read size -7.4%, -16.6%, -16.9% and -17.0% at x1.39, 1.49, 1.61 and 1.43. Text reads +0.6%, +0.7%, +0.6% and +0.9% at x0.60, 0.46, 0.49 and 0.40, where the old chain rows read +4.8% to +2.8% at x1.28, 0.82, 0.86 and 0.62. Skewed sizes are byte-identical at x0.05 to 0.06. Dll32 reads +0.5%, +3.8%, +3.8% and +4.2% at x1.07, 1.09, 1.16 and 1.16, where the old chain read +0.6% to +4.0% at x1.29 to 1.44. Dll100 reads -1.9%, +3.0%, +2.9% and +3.2% at x1.06, 1.10, 1.15 and 1.15, where the old chain read -1.1% to +3.7% at x1.27 to 1.46. Net against the old chain rows, the row form is denser or at parity on every shape and level, faster on text by 2x, on dll by 15% to 25% and on skewed, and slower on json l5, l6 and l8 at x1.39-1.49 against 1.20-1.38. The json residue is the shared selection machinery of store gate, literal-aware pricing and rep1 continuation, which also bounds the chain at x1.20-1.24, plus the row's 8-16-attempt scans against the chain's depth-4 walk. Instruction attribution on json.l5 reads +34% instructions at equal L1 loads and IPC 2.83, pure instruction volume in the collect, verify and fill loops rather than stalls. Gates were a 120-cell tier sweep at geo-mean +8.67% with the worst cell json.fast.bulk-mt at -0.14%, identical to the 2026-09-19 snapshot, a 30-file tier dump byte-identical with row 9's balanced red line intact, 307 tests green, and emitframe mt4 and mt8 byte-deterministic on json l5-8 and dll32 l5, l7 and l8.

Rows 10-12 landed on the row matcher on 2026-09-21. The lazy band's top swapped off `chain(22,21,W22,16/32,2)` and `chain(23,22,W22,32,2)` onto libzstd's own L10-12 rows: `row(22,5,W22,32,2)`, `row(22,6,W22,64,2)` and `row(23,6,W22,64,2)`, with rowLog `BOUNDED(4,S,6)` at 5/6/6, attempts 31/63/63 at the width-minus-one cap, unchanged window, min_match and lazy2, no LDM and no chain_reach, and levels 9 and 13 untouched. Two code edges came with the wider rows. The head-rotation mask `1u64 << entries` overflows at rowLog 6, panicking in debug and, in release on x86, masking the count to 0 and collapsing the mask so the row silently finds nothing. It is fixed with a compile-time rotate_right on the full-u64 row, recorded in the [encoding pitfalls](../pitfalls/encoding/codegen.md). The search's candidate buffer grows to the row width through a `row_search_cap` const-generic split at 16/32/64 because a plain array length cannot key off a const generic. Table footprint shrinks, with l12 at H23 32 MiB against the chain's H23 plus C22 at 48 MiB.

Results on bulk single-thread against zstd at the same numeric level, new rows against the old chain rows: sizes are json -0.51%, -0.29% and -0.41%, text -1.94%, -1.95% and -1.95%, dll100 -0.48%, -0.55% and -0.50%, and dll32 +0.35%, +0.34% and +0.39% under the 1 percentage point bar, with skewed, random and zeros byte-identical. Against libzstd the same cells read json -16.4% to -16.8%, text +0.8% and dll100 +3.0%. Wall x against libzstd, chain to row: json 2.186, 2.870 and 1.815 to 1.645, 1.654 and 1.620, text 0.838, 0.737 and 0.506 to 0.519, 0.578 and 0.375, dll100 1.654, 1.828 and 1.567 to 1.177, 1.174 and 1.210, 25% to 36% faster, and skewed 0.031, 0.024 and 0.013 to 0.052, 0.035 and 0.023 at 1171-1372 against 1923-2008 MiB/s, the same 1.7x row-versus-chain cost rows 5-8 pay and still 20x to 40x ahead of libzstd. Json stays at x1.62-1.65 because 31-63 attempts make the search volume real, unlike rows 5-8's 8-15, but the tier's identity is ratio.

The rows 10-12 calibration swept attempts parity against halved, rowLog 5 against 6, and L12 at H23 against H22, with sizes on json, text, dll32 and dll100 plus interleaved walls. Parity at 31/63/63 lands. Halving to 16/31/31 buys json x1.645, 1.654 and 1.620 to 1.362, 1.275 and 1.312, and text x0.519, 0.578 and 0.375 to 0.479, 0.512 and 0.347, but costs size on every column: json +0.62%, +0.41% and +0.40%, text +0.84%, +0.50% and +0.50%, dll32 +0.15%, +0.12% and +0.13%, and dll100 +0.32%, +0.22% and +0.25%. That is the same trade rows 5-8 refused, and this round's framing buys the dll and text columns rather than json. RowLog 5 on rows 11 and 12 collapses l11 byte-identical onto l10 and costs l12 +0.46% json, +0.54% text, +0.14% dll32 and +0.28% dll100, so it was refused. L12 at H22 collapses l12 onto l11 for text and dll and costs dll100 +0.07% and dll32 +0.035% with json -109 bytes, so it was refused because H23 is also libzstd's row. Gates for rows 10-12 were a 120-cell ratio sweep byte-identical against the base build, a 30-file full-ladder tier dump byte-identical, 318 tests green, emitframe mt4 and mt8 byte-deterministic on json and dll32 at l10, l11 and l12 in 12 of 12, and the dll100 sizes and wall above.

### Attempts diet

The attempts diet, landed on 2026-10-01, halves the row band's budget on narrow alphabets. The band's json cells sat at x1.44-1.64 with libzstd-parity attempts while carrying 4.8% to 16% byte leads over zstd at the same level, and the blanket halving both calibrations above refused stays refused as a static row change because text and dll pay ratio they do not owe. The separating evidence is the frame head's sampled alphabet, the small-src verdict's own calibration: json 38-39 and skewed 16 sit below a bar of 48, text 66-79, dll 108-213 and random 251-256 above it. The budget therefore became a per-frame verdict through `RowAttempts::{Stock,Light}` in `params.rs`, resolved at the frame's first matching entry from `sampled_distinct` over the first 8 KiB. The discipline keeps pure `(level, shape)` queries on stock bytes, dictionary frames never resolve because `load_dictionary` cancels the pending verdict, and an MT job samples its own strip head so the result is deterministic per job grid. The light budget is 2/3/5/8 at rows 5-8 and 12/32/32 at rows 10-12. The greedy row converts worst per halving at json.l5 -5% time for the first and -4% for the second, and lazy2 converts best at l11 -29% total. The rungs' H, rowLog and lazy family are untouched, so the ladder stays monotone in density, with json sizes 5.73, 5.06, 4.97, 4.68, 4.67, 4.63 and 4.63 MB at l5-8 and l10-12. The balanced twin's dll class took its own arm on 2026-11-06, the storage verdict's follow-up lever (see the [balanced storage swap](#balanced-storage-swap)): the wide-head class the verdict substitutes resolves Light from the same head sample at the twin's reduced budget of 8, with the row band's budgets untouched.

Results on 32 MiB interleaved against zstd at the same numeric level: json reads x1.44, 1.53, 1.64 and 1.47 at l5-8 and 1.61, 1.63 and 1.58 at l10-12 before the diet, and 1.29, 1.26, 1.27 and 1.23 plus 1.25, 1.19 and 1.25 after. Sizes grow +2.7%, +4.1%, +4.1% and +0.9% and +0.9%, +0.4% and +0.4% against leads of -4.8%, -13.1%, -13.5% and -16.4% and -16.0%, -16.2% and -16.1% against zstd. Ratios read 5.86, 6.63, 6.75, 7.16, 7.18, 7.25 and 7.25 against zstd's 5.57, 5.76, 5.84, 5.99, 6.03, 6.08 and 6.08, so every row is double-digit denser except l5 at 5.2%. Small json payloads lose 8% to 27% speed at parity or better against zstd at 64K and 1M, with 1M l7 -11% bytes, and the 4K band adds 10 bytes or less inside the pre-existing small-payload trade class of the accepted l1-l3 band, with speed flat there.

Every other corpus is byte-identical. Text, skewed, random, zeros, dll32 and dll100 are md5-equal to the stock build at every retuned row, and skewed's parse is attempts-insensitive because its rows sit at 2.00 whatever the budget, so the narrow verdict costs it nothing. Text's ladder x reproduces the base build in the clean-window guard matrix at l5, l7, l10 and l12 with 0.63, 0.52, 0.49 and 0.37 against the base's 0.61, 0.53, 0.49 and 0.37, and one interfered window read both sides down 2x to 3x with ±0.1 spreads and was discarded. The earlier snapshot's "rows 10-12 lose to row 9" flag is attribution rather than a parameter inversion, because the rows are strictly denser than row 9 on json at 7.24, 7.28 and 7.28 against 7.20. The 4x to 8x search volume from 31-63 attempts against the chain row's depth-8 walk over an LDM-fed W26 window is what bought that +0.5% to +1.1% density, and the diet converts the excess into speed while l7 and l8 still parse slower than l9 by design. Gates were a 120-cell tier sweep and full-ladder corpus dump byte-identical outside json, json single-thread, MT and stream frames at l5, l7, l10 and l12 roundtripping through the libzstd CLI, green debug, release and no-default-features tests, and a clean corruption smoke. The budget stays a per-frame constant by measurement: R79's per-block oracle bound found a real 3-15% iso-size time headroom spread over json, dll32 and dll100 rows, while every live search statistic correlates at 0.01-0.41 with the per-block profitable budget, so a feedback ladder has no signal to follow. The record is in the [matcher negative results](../negative/matchers.md).

### The head table one step under libzstd (R137)

Rows 10-12 carried libzstd's own head-table logs (H22/H22/H23) over 16, 16 and 32 MiB of entries, and the row's candidate collection is what the tier's wall pays: 31/63/63 attempts, each one a row mask scan and a verify over the collected tags. One head-log step down keeps the row width and the attempts, so the candidate set loses only what the doubled per-row churn evicts, while the table the scan walks moves into a smaller cache class.

The sweep ran as a same-binary interleaved A/B against the stock row through a throwaway `ZSTDX_ROW_HASH` override in `params.rs` that was deleted with the landing. 32 MiB payloads, `--parallel 1`, three rounds a side, x is our time over libzstd's at the same numeric level in the same run, and speed is the pair's `stock_x / knob_x - 1`:

<!-- prettier-ignore -->
| cell | stock H | knob H | stock x | knob x | speed | size delta |
|---|---|---:|---:|---:|---:|---:|
| json.l10 | 22 | 21 | 1.200 | 1.013 | +18.5% | -0.005% |
| json.l11 | 22 | 21 | 1.085 | 0.978 | +10.9% | -0.018% |
| json.l12 | 23 | 22 | 1.158 | 0.938 | +23.5% | -0.010% |
| text.l10 | 22 | 21 | 1.078 | 0.981 | +9.9% | +0.129% |
| text.l11 | 22 | 21 | 1.057 | 0.958 | +10.3% | +0.140% |
| text.l12 | 23 | 22 | 0.884 | 0.807 | +9.5% | +0.049% |
| dll32.l10 | 22 | 21 | 1.184 | 1.032 | +14.7% | +0.116% |
| dll32.l11 | 22 | 21 | 1.108 | 1.032 | +7.4% | +0.113% |
| dll32.l12 | 23 | 22 | 1.133 | 0.831 | +36.3% | +0.025% |
| skewed.l10-l12 | 22/22/23 | 21/21/22 | | | | byte-identical |

The landing is rows 10-12 one head log under libzstd: `row(21, 5, 1 << 22, 32, 2)`, `row(21, 6, 1 << 22, 64, 2)` and `row(22, 6, 1 << 22, 64, 2)`. The deeper points measure larger on json and pay text's size: H20 at row 11 moves json's x 1.117 to 0.926 at -0.027% size and H19 at row 12 moves it 1.105 to 0.718 at -0.180%, while text pays +0.48% and +0.53% there, past the tier's bar. Json and text re-read on the landed binary at json.l10 1.046, json.l11 1.054, json.l12 1.032, text.l10 1.011, text.l11 0.977 and text.l12 0.824; dll32's l12 row is the landed reading against the A/B session's stock x.

The table geometry moved the compile-time pin: `LADDER_ROW_COLLISIONS` reads 3840 (3 x 1280) from 2520 (3 x 840), because the new head logs put more row-level pairs on the same row count at different head spans. That is exactly the `resize_tables` rows-kept `rehead` branch the pin guards, and the branch moves the split and the row-head bytes together in both directions.

Gates: the 120-cell `ratio` sweep reads geo-mean +4.03% against the recorded +4.02% with the six sweep tiers outside the edit, the skewed rows 10-12 are byte-identical, the rows 10-12 matrix cells read on json, text, skewed and dll32, and the debug, release, no-default-features and paranoid suites pass.

### The narrow head's smaller table on rows 5-8 (R137)

Rows 5-8 keep libzstd's logs (H19/H19/H20/H20), and the level row cannot take one step down there: the negative record's R137 sweep prices one step at json +3.6 to +13.6 percent of wall for -0.047 to -0.095 percent of size and text +0.9 to +4.5 percent for +1.0 to +1.9 percent of size, so it misses the bar and charges the wide classes a percent of size. The class that carries the win is the attempts diet's own narrow-alphabet verdict, so the boxed `RowAttempts::Light` class now also drops two head-log steps at rows 5-8 (`row_light_head_steps`): json takes H17/H17/H18/H18, and every wide-alphabet single-threaded frame (text, jsonreal, textreal, dll, random) keeps its stock log and its bytes exactly.

The two-step table was priced as a same-binary interleaved A/B through a throwaway `ZSTDX_ROW_HASH` override that was deleted with the landing, forcing the steps on every shape: 32 MiB payloads, `--parallel 1`, three rounds a side, x is our time over libzstd's at the same numeric level in the same run, and speed is the pair's `stock_x / arm_x - 1`:

<!-- prettier-ignore -->
| cell | stock H | arm H | stock x | arm x | speed | size delta |
|---|---|---:|---:|---:|---:|---:|
| json.l5 | 19 | 17 | 1.302 | 1.104 | +17.9% | -0.618% |
| json.l6 | 19 | 17 | 1.288 | 1.107 | +16.4% | -0.596% |
| json.l7 | 20 | 18 | 1.274 | 1.145 | +11.3% | -0.018% |
| json.l8 | 20 | 18 | 1.210 | 1.094 | +10.6% | -0.095% |
| text.l5 | 19 | 17 | 1.126 | 1.105 | +1.9% | +3.895% |
| text.l6 | 19 | 17 | 1.204 | 1.159 | +3.9% | +4.801% |
| text.l7 | 20 | 18 | 1.208 | 1.134 | +6.5% | +3.231% |
| text.l8 | 20 | 18 | 1.225 | 1.132 | +8.2% | +3.217% |
| jsonreal.l5-l8 | 19/19/20/20 | 17/17/18/18 | 1.06-1.12 | 1.00-1.02 | +6.6% to +9.9% | +1.432% to +5.801% |
| textreal.l5-l8 | 19/19/20/20 | 17/17/18/18 | 1.16-1.24 | 1.13-1.16 | +2.8% to +10.3% | +3.855% to +5.123% |
| dll32.l5-l8 | 19/19/20/20 | 17/17/18/18 | 1.15-1.19 | 1.44-2.12 | -42% to -46% | +110% to +133% |
| dll100.l5-l8 | 19/19/20/20 | 17/17/18/18 | 1.12-1.18 | 1.44-1.47 | -20% to -22% | +44.4% to +50.6% |
| skewed.l5-l8 | 19/19/20/20 | 17/17/18/18 | | | | byte-identical |

The table is what the class gate buys. The json rows clear the round's bar at +10.6 to +17.9 percent of wall for -0.02 to -0.62 percent of size, and the wide classes would pay 44 to 133 percent of their frame on dll, 3.2 to 5.8 percent on jsonreal and textreal, and 3.9 to 4.8 percent on text. The landed binary re-read the json single-threaded cells at x 1.115, 1.101, 1.133 and 1.081 against the stock arm's 1.289, 1.288, 1.289 and 1.232, with sizes 0.618, 0.596, 0.018 and 0.095 percent smaller, and the text cells at x 1.138, 1.217, 1.222 and 1.252 against 1.138, 1.218, 1.223 and 1.241 on unchanged bytes.

The verdict is per frame state resolved before the tables are sized. The single-threaded entries resolve it at the frame's first matching entry, where the window holds the frame head and the scan has not written the tables; the multithreaded job paths resolve it over the job's own strip head in `compress_job_blocks_inner`, before the strip prefill, because the Light class's resize would otherwise drop the fill. The job strip is the sample, so one narrow mid-frame strip takes the class for its job alone: textreal's bulk-mt4 and stream-mt4 l5-l8 cells move +0.334 to +0.493 percent of size, skewed's move -0.004 to -0.002 percent, and their wall reads -1.5, 0.0, +1.1 and -1.4 percent on textreal (three rounds a side, ten on l6 and l7).

Gates: the bulk single-threaded differential moved exactly {json.raw.l5-l8}, the bulk mt4 differential adds {skewed, textreal l5-l8}, and the stream grid moved the json cells on all four modes plus the skewed and textreal mt4 cells. The ratio sweep reads geo-mean +4.03%, its recorded value, because the six sweep tiers lie outside the edit. The compile-time pin moved `LADDER_ROW_COLLISIONS` from 3840 (3 x 1280) to 2808 (3 x 936), the rows 5-8 Light class's narrower head span leaving fewer row-level pairs on one row count. The debug, release, no-default-features and paranoid suites pass, with `row_light_head_log_separates_head_classes`, `row_light_head_log_is_per_frame` and `row_light_head_log_job_verdict_is_per_job` pinning the class split and the per-frame reset.

## Chain rows

### Selection and storage

The chain tier prices lazy positions on `ml*4 - highbit(offset+1)`, with reps priced at zero, instead of raw length. A rep0 probe rides each step at `mlRep*3/4`, and the walk advances while improving, with one second-chance probe at depth-2 margins (+7). Pure-length comparison kept far chain candidates whose offset exponent cost more than the length saved, which was the root of the text.Balanced deficit. Json moved 6.08 to 6.55 (+13.8% against zstd-6) and text 361.4 to 366.3 (deficit -2.35% to -1.05%), with json sequences down 11%. The second-chance search costs about 30% more matcher instructions on rep-dense json at 149 to 120 MiB/s. The depth-2 margin is load-bearing because depth-1-only collapses json to 6.18 and text to 361.5, and the depth-0 rep bias stays `ml+3 > best_len`, more rep-biased than C.

The lazy walk prices displaced literals at the fed-back code lengths of the first four bytes, which every candidate has because it is at least MIN_MATCH long, clamped to 6 bits. The clamp matters because the walk is a local selection, and uncapped 11-bit prices let cap-priced bytes dominate whole walks. A clamp sweep on balanced bulk single-thread measured json at 4726875, 4701990, 4697420 and 4725425 and text at 91243, 91232, 91200 and 91140 for no clamp, 8, 6 and 5 bits, and the json swing dwarfs the text one at every step. At default lengths both formulas reduce bit-for-bit. Cheap-reject gain caps at 6 bits per byte skip the gathers when the best case cannot beat the incumbent. Json.balanced moved 6.66 to 7.14 (+15.7% to +24.1% against zstd-6), text stayed flat at 368.07 to 367.92, and 104 other ratio cells stayed bit-identical. Better pricing accepts more walk steps on json, costing 13% more matcher instructions and moving json wall from 119 to about 106 MiB/s, still 1.72x ahead of zstd-6.

The store gate prices the literals a match displaces. The block encoder feeds each block's Huffman code lengths back to the matcher through `Matcher::note_literal_costs`, with a per-frame and per-job reset that keeps MT output content-deterministic. The chain stores a match only if the displaced literals, priced at those lengths with uncovered bytes at the 11-bit cap, cost more than `highbit(offset) + 7`. The flat 4-bit constant traded json against text monotonically, with json 6.21 and 6.55 and text 368.1 and 366.3 at offsets +4 and +7. The whole swing is 5-byte matches at 8-32 KiB offsets, whose displaced bytes are nearly absent from text's residual literal stream, where average residual entropy is about 0.2 bits per byte against 3.3 on json and anti-predicts the desired direction. Text.balanced moved 366.3 to 368.1 and json.balanced 6.55 to 6.66 in one move. Skewed, with a flat 4-bit alphabet, and random, with no Huffman blocks, reduce to the static gate bit-for-bit. Only the chain levels consume this feedback, and the fast and dfast seed gates keep the static +7.

A single `ChainMatcher` reuses the emit, extend and repcode logic, with hash log, chain log, depth, lazy and window parameterized. Two pitfalls shaped it: repcode backward extension must keep at least one literal, and the position pos == anchor must probe the repcode, otherwise the row loses to its own Fastest by 8x, as recorded in the [encoding pitfalls](../pitfalls/encoding/matcher.md).

Miss-run acceleration climbs in steps over long literal runs, keeping random at about 2.1 GiB/s at every level and Best faster than zstd-12's 918 MiB/s. The reach-equals-window principle follows from the chain table being position-indexed, so chainLog is the match reach. A reach below the window, as in C18, C19 and C17, collapsed on skewed because long-distance repeats were lost, matches shortened and position-by-position scanning slowed. Balanced settled at W20 plus C20, the same 9 MB table but better everywhere, and the change eliminated high-cost offset encodings above 1 MB.

### Broken chains, entry width and window

The broken-chain fix addressed a major defect. Insert used window indices while the walk used absolute positions, so once the window base advanced, walks ran over truncated and garbled chains with an effective depth of 2 to 5. Balanced and Best's earlier speed lead was an artifact of burning fewer probes, and their ratio was off too. The 4x collapse of streaming Best at 18 against 74 MiB/s bulk shared the same root. The whole ladder was retuned on real chains with a beat check, a 4-byte compare on candidates that avoids full extension.

The Best core swap followed from depth cost: depth 16 to 64 bought only 0.9% ratio for a 2.7x speed difference. Best switched to a low-config optimal parser at 16 compares and targetLength 32, and json Best moved 5.77 to 6.88, overtaking zstd-12's 6.14, while text moved to 270.8, overtaking 256.1.

Chain entries store the low 32 bits of `abs+1`, with 0 as the unwritten sentinel. The high bits are rebuilt from the scan position on read, wrapping on a 4 GiB period, and stale entries are covered by window-domain validation plus byte verification. The working set halved from 16 to 8 MiB on Balanced, aligned with libzstd, and json.Balanced gained 18% with text +20%. The epoch mechanism retired, while the opt parser keeps its u64 epoch. A Fastest comparison showed no effect with the 2^15 table resident in L2, so entry width is a lever only when the table exceeds L2.

Widening the window to 2 MiB (W21, 2026-09-12) with the chain table at 2^20 lets positions beyond 1 MiB alias in the position-indexed links exactly like libzstd's cLog-below-wLog chains. Libzstd's L6 runs wLog 21 against cLog 18, an 8x aliasing, while the head table's newest-wins probe still serves candidates across the full window. Ratio at W21: json.balanced 5516920 to 4711529 (-14.6%, +23.7% against zstd-6 because json's tile repeats live at 1-2 MiB distances), text 92833 to 91200, dll 40.41 MB to 28.22 MB (-30%, 7.6% denser than zstd-6), and skewed, random and zeros unchanged. Speed moved dll +17% at 72 to 84 MiB/s, skewed +9% and random +30%. Json lost 14% solo at 107 to 92 MiB/s because far candidates are colder, with L1 misses moving 1.57 to 1.77 per byte and instructions up only 3.5%, and text lost 10% in the interleaved matrix. Json now reads x2.10 against zstd-6 with a 23.7% density lead. A C21 setting with an 8 MB chain table and no aliasing bought back only 5 MiB/s on json at dll-equal speed and cost 4 MB of footprint per encoder, times MT workers, so it was rejected. The earlier reach-equals-window principle was corrected: W4M on the 32 MiB corpus was the wrong test shape, and what W21 needed was a corpus whose redundancy sits at 1-2 MiB.

### Chain search and emission

The chain scan inlined its search and resolved distances in u32 entry space on 2026-09-13. The `search` closure sat outlined at its two call sites, the scan loop and the lazy walk, and its calling convention was the tier's top hotspot: 66% of json.balanced cycles paid seven closure-environment loads, about 12 stack round-trips and a per-call runtime mask rebuild, on top of hashing and reading the head twice per position. A module-level `#[inline(always)] chain_search` now takes the entry from the caller, which hashes and reads the head once and passes the result into the insert block, and nothing writes the table in between. The walk resolves entries as `dist = pos - entry + 1` with wrapping, and `dist - 1 < reach` admits exactly [1, reach], replacing the `unpack_pos` option and the separate candidate-floor compare. One correctness trap: a stale pooled-table slot can hold `pack_pos(pos)` of the current position, which gives distance 0, byte-compares the candidate against itself and panics in `(idx-cand).ilog2()`. The rejection restores the old wrap check's behavior, as recorded in the [encoding pitfalls](../pitfalls/encoding/memory-safety.md). Cumulative with the mask drop, gungraun measured balanced json 134.6M to 109.9M (-18.4%), text 64.3M to 52.9M (-17.8%) and skewed -1.8%, with the change alone at -13.0%, -12.7% and -1.3%, and fast and fastest instructions bit-identical to the mask commit. Wall moved json.balanced 80 to 87 MiB/s (x1.50 to 1.40) and text.balanced 2637 to 2818 (x0.63 to 0.59), while dll solo stayed flat at 96-97. After the change the outlined symbol is gone and `start_matching_codes` owns 94% with everything inlined.

`emit_chain` also became `inline(always)` on 2026-09-16. At plain `#[inline]` LLVM outlined the chain scan's only emit call, and 10.9% of dll100 balanced cycles and 14.2% of its L1 data-cache miss samples sat in that body paying the ten-argument calling convention per sequence, 3.39M sequences per 100 MB. Dll100 balanced moved 89 to 95-99 MiB/s (+7% to 10%, x1.70 to about x1.55), matrix json.balanced moved 140 to 159 (x0.86 to 0.758), and text.balanced stayed flat at about 496 against a 505 band. The walk is latency-bound on dll, with L1 miss samples tracking cycles at 65.4% against 64.9%, yet the emit convention cost was real wall because per-sequence straight-line work between walks does not hide under the chase latency.

Covered-fill stride 4 on long matches is a deliberate speed trade. `emit_chain` indexes the match interior at stride 1 up to 64 match bytes and every fourth position beyond, while libzstd's lazy rows index every interior position. The grid bounds the fill work of huge same-hash runs at a quarter of the interior candidate density, and those runs buy mostly same-bucket chain depth the gain-gated walk rarely consumes. Chain-band ratio on match-interior-heavy shapes is where this shows by design, so a chain row's ratio regression should look at the stride threshold and step first.

### Chain head coordinates

The chain heads' u32 entries are origin-shifted by `pack_pos(pos) + head_origin`. This is the opt tables' monotone-coordinate invalidation applied to the 8 MiB H21 table, so MT jobs stop clearing it. The clear measured 33-41% of zeros.balanced's summed job time, with mechanism and walls in [mt-stream](mt-stream.md). The walk resolves in the u64 domain with `q = pos + origin + 1` per search and `dist = q - entry` per read, one subtraction below the origin-free form's sub and add. The origin stays under the live-entry horizon so the empty sentinel dies by arithmetic. The per-step codegen matches the origin-free form, and a u32-domain variant with an explicit sentinel check cost json 3.94% more instructions, recorded in the [MT negative results](../negative/mt-stream.md). Single-threaded frames never advance the origin below the roll bar, so the don't-clear residue semantics stay bit-exact. Bulk single-thread walls stayed at parity with json +0.0%, text +0.3% and zeros -0.9%, over seven interleaved pairs, and gungraun instructions moved json +0.87% and text +1.10%.

The chain heads' coordinate epoch rolls at 3.5 GiB, the chain twin of the fast-row fix. The resolve needs a live entry's `pos + origin + 1 < 2^32`, and single-threaded frames never advance the origin, so past 4 GiB every in-window entry wraps and `dist` inflates by 2^32. The admission then rejects the whole table and the stream degrades to repcode-only: a 6-GiB token replay on Balanced single-thread produced 2,805,502,436 bytes broken against 895,766,890 fixed, a 3.13x gap, and the fixed figure matches Fast's 896,799,404 because the payload is matcher-agnostic below the collapse.

The roll folds the epoch into the existing `head_origin` scalar. `CHAIN_EPOCH_ROLL = 2^32 - 2^29`, and the half-GiB margin covers block extent, window and strip-fill slack between per-block trigger checks. A strip fill whose entries would pack at or past the bar, or below a rolled origin's negated floor, rolls first: `chain_epoch_roll` clears the head table, sets `origin = -floor` and `floor = base.min(win_base)`, which subsumes the advance's invalidation. The scan-side twin triggers per block at `pos + origin >= bar` with floor `win_base`, covering the single-frame windows of streaming and borrowed bulk. A rolled origin is a wrapped negative and every field arithmetic wraps. The hot loops are untouched because the scalar's value differs only past the bar, so there is no codegen re-roll. Pre-roll stale entries resolve with distances inflated past every reach. The empty sentinel dies by `q-1 = pos-floor >= reach` because the floor is at or below `win_base` at both floors. `reset` squares a rolled origin away because fresh-frame positions would resolve below the ended frame's floor, while un-rolled origins keep the don't-clear residue bit-exact.

The MT picture splits. Streaming jobs slice buffer-relative coordinates and never enter the regime, so a roll-disabled build stays byte-identical through the 6-GiB probe at 895,838,866 bytes, parity with single-thread, and the giant test's MT cells pin strip-path parity. Bulk MT runs absolute slice coordinates on pooled states whose origin accumulates the per-job strip high-waters and grows quadratically in the job count, and the old 2^30 cap had already re-degraded into a per-job real clear from about 100 MiB absolute rather than the 1 GiB once claimed. There the roll replaces the cap's clears with fewer floor-relative ones and stays exact at any size. The u32-domain resolve with its per-read sentinel check stays falsified at json.balanced +3.94% instructions. Gates were translational invariance extended to Balanced under the real strip flows' window-before-fill ordering, a floor-relative resolve, sentinel and reset unit test, the 6-GiB replay extended to Balanced single-thread plus Fastest and Balanced MT under a 2 GiB bar with the single-thread cell failing on the base at 2.8 GB, a full-ladder dump byte-identical in 30 of 30, a 120-cell ratio geo-mean unchanged at +8.69%, and green suites at 304, 10 and 20. A prerequisite fixed `ldm_quiet`'s u8 count, which kept incrementing past the LDM_QUIET latch even though token replay never LDM-wins so the canary never revives, and 256 quiet blocks overflowed in debug. The ignored giant test had been red at about 32 MiB since the LDM arming changes.

### Scan loop scheduling

A two-phase seeded and steady split of the chain scan loop on 2026-09-13 mirrors the fast and dfast macro split. The job-start state (`seed_offset`, `seed_hits`, `seed_budget`, `rep_pending`) only winds down, so the steady instantiation constant-folds all four values and the rep-gate branches out of the body. The split is byte-identical and cut gungraun instructions by 0.38%, 0.78% and 0.44% on balanced json, text and skewed, with random and zeros unchanged. Wall stayed flat: json solo 86-88 MiB/s, text 2981-3218, skewed 1933-1961, dll100 106-107, interleaved 87 at x1.395 and 2826 at x0.598, at parity with the recorded 87 and 2818. Gungraun's 1 MiB slice under-measures the chain and opt tiers because their 2 MiB window never fills, so walk depth and the far-candidate memory regime barely appear: json.balanced measures about 100 instructions per byte on the slice against about 463 on the full 32 MiB file, a 4.6x difference measured 2026-09-13. Instruction deltas on those tiers validate instruction-count changes only, and wall conclusions need the full corpus through `prof` or `matrix`, as described in [benchmark methodology](../bench/methodology.md). The chain-walk rework's -18% instructions bought 87 against 80 MiB/s json wall, and the split's -0.4% to -0.8% bought nothing, because the conversion rate was set by the slice-to-full-file regime gap.

The split falsified the spill-relief theory. The four live values were supposed to be why the walk's parameters of `win_base`, `pos_abs`, `reach`, `depth` and `mask` sat in stack operands, but removing them only reshuffled allocation. Profiling closed the model: cycles and L1 miss samples concentrate in the same two steady walk copies, 82% of cycles and 93% of L1 misses on json 32 MiB, the instruction profile is flat with the hottest single instruction at 2.5%, and about 66 cycles per walk step matches one serialized L3-class load. The walk is a latency-bound chain-link chase over a 4 MiB chain table with beat-check reads at 1-2 MiB candidate distances. Per-step stack operands hide under the load latency, so instruction-side work on this loop no longer converts and the remaining levers are latency-side.

Cross-position pipelining issues the pos+1 hash and head read before the incumbent walk on 2026-09-14, the dfast ip0 and ip1 pattern. The lazy walk consumes the pre-read at its first search and refreshes for the next under the walk's shadow. Two invariants carry correctness: no table writes happen inside the lazy walk, so a pre-read cannot go stale, and every path to the next search steps exactly one position, so the refresh is always the right one and its guard equals the next attempt's break condition. The scan-body insert's newest-wins write is the one exception and is fixed up on a slot collision where `ph == h` by storing `pack_pos(pos)`, while the depth-0 rep probe advancing pos to a first search at pos+2 and the block tail fall back to a fresh compute.

Issue placement is load-bearing. The same pre-reads issued after the incumbent walk, gated on the lazy walk running to kill long-match waste, kept only 0.5% on dll and flipped json to -2%, because loads placed after a loop whose exit branch predicts poorly decode behind it and lose the shadow. A dual pre-read of pos+1 and pos+2, covering the rep-advance case, took dll +4.5% and json +2% but cost text 2.5% wall from the scan-body code presence alone, and gating the waste off did not recover it. The landed single pre-read keeps dll +4.5% at 105-107 to 110-113 solo, json +1.5% to +2% at 89 to 90 and text +1.4% at 3251 to 3295 in a six-pair solo and +2.5% in the interleaved matrix, while skewed pays 2% for wasted loads on long-match iterations at +18% RAM hits and +0.5% instructions. Instructions rose 2.6% on json and text because the issued-early loads are the cost and the hidden latency the pay. Output is byte-identical.

### Row 9 cold start

Row 9's frames parse the first `HEAD_LIMIT` (1.125 MiB, nine blocks) through the btlazy2 driver before the chain takes over. This closes the text.Balanced deficit, which lived entirely in the first cold-start tile where the chain's newest-first selection accepts nearer, shorter candidates, ml 15 at offset 212 against the tree's 18 at 809. The head runs the btlazy bridge at `bt_knobs(4, 20)` with an H20 heads table of 24 MiB pooled across frames. The handoff sets `gap_start` to the frame start so `catch_up_insertions` dense-indexes the whole head region into its tables before the next scan probes, and later blocks match into the head at full resolution with no grid sparsity.

Three gates keep the head where it wins. It runs only at genuine frame starts, either a reset or an MT job zero's empty strip, so `prefill_window` disarms it and dictionary frames and strip-warm jobs never run one. It runs only for declared or unknown lengths of 4 MiB and above, because a smaller input would be all head and small payloads keep the chain parse that json-class selection favors. It runs only on an alphabet of at least 48 distinct bytes in the first parsed block. That gate matters twice: small-symbol data collapses the tree's batch sort at any search depth, and in-corpus json is 39 distinct bytes, so both stay on the pure chain parse byte-identically in every mode.

Knob data on text bulk single-thread against zstd-9: search depth is the whole value. S4 moved -0.32% to +0.70% at 768 KiB, S3 gave -0.32%, S2 -1.97% and S1 -4.36%, worse than no head because a shallow tree parses worse and hands the chain a worse rep history. A span of nine blocks at S4 gave +2.24%, denser than the full-DUBT row's +0.45% because the chain tail beats the tree tail on tiled repeats. Text.balanced moved -2.49% to +2.24% and +2.26% in the single-thread modes, with MT cells moving -2.73% to +8.82% and +8.83% because job zero's head covers the entire per-frame deficit and strip-warm jobs were already at parity. Json at +19.46% and +19.06% and skewed at +8.83% and +8.77% stayed byte-identical to the chain-only build, dll100 cost 0.07% size at parity speed because binary cold starts mildly prefer the chain's literal-aware selection, and the full 120-cell ratio gate read geo-mean +3.71% with no losing cell outside the pre-existing list, worst json.opt at -0.31%. The head is a bounded per-frame cost: text interleaved moved 1324 to 531 MiB/s (x1.10 to x2.74 against zstd-9) at about 22 ms of DUBT parse plus 6 ms of handoff re-index per 32 MiB frame, amortizing on larger files, with text solo 1305 to about 505, while json 91 at x1.341, skewed about 2010 and dll100 106-108 were untouched. Text at 531 MiB/s remains an order above the best tier's slow shapes. The 2026-09-17 probe cuts made the head parse once per frame, because the keep and shrink parses previously re-ran it for three btlazy parses per text frame at about 40 of the 61 ms machinery, and a shrunk frame never runs it, leaving text.balanced at 867 single-thread and 701 mt8 MiB/s at unchanged output.

### Shape-adaptive reach

Row 9's stock reach W22 serves the dll class, whose dense 1-4 MiB distance class is chain territory, while near-local shapes such as json logs and tiled structured data pay twice: the far-walking chain takes 2.3 times longer, and its far matches displace nearer ones whose repcode history the following positions would reuse. The regenerated corpus's json is monotone in reach, with W12 optimal at 4.69 MB against W22's 5.22 MB and 174 against 77 MiB/s solo. No static reach serves both classes, so `encoding/reach_probe.rs` decides from the frame's own head. Before the first block is matched, the first 2 MiB are parsed twice through the row's own pipeline, with the DUBT head riding its alphabet gate and LDM its size gate, and only the reach differing. The cheaper parse wins the frame. The model is a pre-entropy cost of order-0 literal entropy plus 15 bits per sequence plus packed add bits, which separates the classes by 8% at a 0% noise floor, with text and skewed prefixes byte-identical at every reach. A shrink needs a 2% edge.

Engagement is limited to row 9 with its stock reach unclamped by the frame's shape, declared lengths of 8 MiB or more because the two parses cost a fixed 36 ms, and entry points that see the frame's head before the first block. Bulk single-thread and MT both probe, and because the probe decides the MT strip and overlap, bulk single-thread and MT stay byte-consistent from the same decision. The streaming single-thread core stages its head the same way: the declared-length arms at the probe's 2 MiB span, and the open hint-less arm holds its staged blocks until 8 MiB have streamed (the R104 landing below).

The stream-MT core landed on 2026-09-16 as a deferred staging gate. A pledged stream decides at construction because the pledge is the head, while an open-ended one holds jobs until the frame holds 8 MiB and probes that span. A flush or finish before the gate keeps the stock reach, and after a Shrink the Fixed schedule re-grids against the shrunk overlap through `job_size_for`. A pledged Balanced stream on a shrink-class head stays byte-identical to bulk MT through the shared strip, job floor and reach, and kept frames keep the stream core's whole-window strip.

The single-threaded core's open streams joined the same rule on 2026-11-08, closing todo 32 and the storage verdict's open-stream scope line. A hint-less stream at the balanced row holds its staged blocks until `PROBE_MIN_FRAME` bytes have streamed, then stages the head and resolves both verdicts exactly as the pledged core's staging gate does: the storage swap's size bar clears with the streamed span, and the probe runs the caller-size-gated entry (`Matcher::consider_reach_probe_staged`) because the frame's shape carries no length. A flush or finish below the gate cancels to the stock bytes, the mt core's rule verbatim, and an open stream's first output moves from the first block to the gate plus the probe span, the withholding shape the fast rows' far screen already stages on open streams (`fast_row_screen_pending`'s open arm). The verdicts' subject rule, the pooled-core re-declaration and the substituted frame's Keep re-declaration stay the probe's own, and the arm adds exactly the hint-less open cells: the hinted, pledged, mt and bulk entries keep the arms they already had. The one standing cost is latency: the record's original exclusion kept an open stream's blocks flowing at block size for small-pull consumers, and the operator contract is that this arm trades that first-output delay for the cells' walls.

The locked position-balanced interleaved A/B, eight rounds per side at a 1000 ms cell budget, moved json.balanced stream ST from 85 to 161 MiB/s at x1.225 to x0.647, above the pledged twin's own recorded band, text.balanced stream from 1370 to 1518 at x1.167 to x1.054 on byte-identical frames, and dll100.balanced stream from 118 to 148 at x1.151 to x0.913, every spread non-overlapping. The json, text and dll100 stream-mt8 cells stayed flat, the fast rows' stream cells that share the staging gate's machinery read flat at 0.996 to 1.011, and the bulk-st controls read flat at 0.990 to 1.003.

The armed class's own costs sit on the remaining open balanced cells, the same verdicts' costs their bulk cells already carry: skewed's stream solo reads 2076 to the 1738-1779 band, the probe's Keep tax landing the cell at its bulk cell's own 1767-class wall, zeros reads 5904 to 4846 through the probe's degenerate-parse overhead, and random reads 766 to 744 at the row twin's own wall on byte-identical frames. Two sessions reproduced every reading.
Gates were the full-ladder bulk and stream corpus dumps moving exactly the json open l9 cell at the measured class, with the armed open cell byte-identical to the bulk cell outright, the `--owned` and `--nt-read` stream dumps at byte parity with the plain cells on both builds, the 120-cell sweep moving exactly json.balanced stream-st from 4,707,627 to the bulk cell's own 4,661,008 at geo-mean +8.69 to +8.70%, the dll100 and dll32 open stream frames inside the swap's and diet's byte classes (19,741,915 to 19,589,681 and 4,271,178 to 4,215,506 at the open window's LDM domain the one sanctioned divergence), green debug, release, no-default-features and paranoid suites, and the three new gate tests: `open_balanced_flush_before_gate_keeps_stock_bytes`, `open_balanced_finish_before_gate_keeps_stock_bytes` and `open_balanced_armed_frame_leaves_no_residue_on_the_pooled_core`, plus `open_balanced_head_verdicts_are_chunk_independent` over the gate-crossing chunkings.

The deferral's determinism surfaced the chain walk's last landmine. The stream pool's persistent worker threads reuse their `CompressState` across jobs of one frame, and the rep1 covered fill's link-less head inserts let a walk read a previous job's chain slot, so the job bytes varied with the worker-claim order. Every chain-strategy covered insert now writes its link, recorded in the [encoding pitfalls](../pitfalls/encoding/memory-safety.md). Json moved -1.14% single-thread and -1.39% MT size, solo 76 to 140 MiB/s, and matrix json.balanced x1.34 to x0.86 against zstd-9, ahead at +21% density, while dll32, dll100, skewed, text, zeros and random stayed byte-identical everywhere and dll100 moved 106 to 101 MiB/s for about a 5% probe tax on 100 MB. The full 120-cell ratio gate moved no cell outside the known residue list. In-loop far and near discriminators are falsified, including near-twin displacement counting and far-search frequency, so only a real second parse measures the trade, at the price of skewed solo 2010 to 1703 MiB/s.

The probe tax was dismantled on 2026-09-17 in three cuts, with output byte-identical across the full-ladder dump, the 120-cell sweep and emitframe cross-checks at four and eight workers. A shrunk frame no longer runs the DUBT head, because the shrink class is the chain-selection class and json's 39-symbol gate already kept it headless. The head inside the shrink parse was the most expensive item on text at 18.6 of the 26.7 ms shrink parse, since a W12-domain tree parses slower and its worse matches rescan more. `parse_cost` now calls `skip_if_incompressible` between the uniform check and the parse, because the missing call made random pay two ungated 2 MiB parses per frame. Its 2026-09-16 regression from 2317 to 1220 was repaid at 951 to 2076 MiB/s interleaved. Bulk single-thread now parses the first span blocks through the real pipeline, with feedback, LDM and gate, while the matcher accumulates cost off the parse in `probe_stats`, and bulk MT hands the same state and encoded prefix to job zero. A donated continuation must skip the strip prefill because it clears the tables the donation built, which skewed's emitframe showed as a -4 byte divergence before the fix. Only a Shrink verdict re-parses, through `restart_shrunk` and `reset_slice_state`, because the keep parse's same-bytes table residue would alias a fresh parse, while cross-frame pool residue is byte-verify-arbitrated.

The verdict's feedback calibration reconstructs the flat comparison the margin was calibrated on, because the donated keep cost carries the entropy feedback worth -4.75% on json's model cost, more than double the shrink margin. `decide_donated` keeps degenerate ties with bit-identical costs outright, as on skewed, random and zeros. A shrink already ahead of the true keep cost is contained in the flat verdict, and a landslide of +25% keeps. The contested band converts the true keep cost back to the flat scale through the feedback gain measured on a twice-parsed 512 KiB prefix, with Shannon lengths standing in for the encoder's tables, and the approximation reproduced json's full-span gain within 0.4%.

Reach flips do not reallocate. `apply_level` re-derives tables only on table-shaping changes of strategy, logs or window, because sizes are reach-independent, and the reach flips three times per probing frame at keep, shrink and executed. Each flip had been a 12 MiB realloc plus first touch. The flip sites clear residue explicitly through `clear_parse_tables` in the probe and `restart_shrunk` on the frame state.

Results on 32 MiB: text.balanced bulk single-thread moved 499 to 867 MiB/s (x3.47 to 2.0, n=65), mt8 444 to 701 (x2.81 to 1.81, n=48), skewed solo about 1390 to 1750-1850 against a 2040 no-probe ceiling because the shrink-side parse and model overhead cost about 2 ms and the second parse is the probe's irreducible core, random 951 to 2076, zeros about 9.3k to 17k, dll100 +3% because the probe amortizes over 100 MB, and json single-thread -5% because a shrink-class frame pays the donated keep parse it then discards, while it is ahead at x0.62 MT and x0.9 single-thread regardless. The single-thread stream core keeps the stock two-measurement probe because its cross-frame-carried entropy tables cannot be mirrored by an in-place shrink restart, and its two parses now run concurrently.

The stream-MT core donates. At its staging gate the pump posts the keep and shrink parses to two pool workers concurrently, and the verdict is consumed lazily where the schedule first needs it, with mechanism, kit pool and falsified variants in [mt-stream](mt-stream.md). Text.balanced stream-mt8 moved 366 to 445 MiB/s (x3.28 to 2.16) at json ratio parity of x0.33, with byte-identical output. The cell's residual against its about 700 MiB/s bulk ceiling is not the probe: an unpledged row-9 stream posts nothing during write because the growing grid's epoch 0 spans 512 MiB at the whole-window strip, so at finish eight tail jobs prefill strips [0,4), [0,8) through [0,28) MiB, 243 ms summed and about 50 ms critical on the last job, against bulk's flat 4 MiB strips. Those strips carry the cross-job LDM far class and are load-bearing for bytes, so the lever is fill speed or a worker-state pool. A no-probe toggle build measures a 549 MiB/s and 58 ms floor.

The shrink-side landslide early abort removed the remaining text cost. The shrink parse ran the full 2 MiB span on every probing frame, but its verdict is decided once the shrink side has lost badly enough: `decide_donated`'s landslide branch keeps at 1.25 times keep or more and the plain `decide` keeps at keep or more. `parse_cost_with` now takes an `abort_cap` and tracks a running lower bound of the final shrink cost, each completed block's own order-0 literal bits, which are never above the merged histogram's cost by entropy concavity, plus the additive sequence bits. It checks at block boundaries, and crossing the cap returns the partial cost, which the verdict's branch structure maps to the same choice the full parse would reach because full cost is at least the bound and the bound is at least the cap. Measured margins are text 6.15 times, with the crossing mid-span past the first 839 KiB tile period, dll32 1.21 times in the contested band and never aborting, json 1.01 times and never aborting, and skewed and zeros degenerate. The stream-MT shrink donation stays uncapped because it runs concurrently with the keep donation on a second worker, so the cap is unknown when it starts and waiting would serialize the pair. Text.balanced bulk single-thread moved 867 to 1168 MiB/s (x2.0 to 1.48, n=82), bulk-mt8 701 to 845 (x1.81 to 1.53) and stream-mt8 445 to 484 (x2.16 to 2.05), while json, skewed and dll32 stayed flat because the per-block check never fires. What remains of the cell is the DUBT head parse itself, with `find_best` at 30% and the btlazy driver at 9% of the frame, plus the chain body.

The shrink side now parses under the keep donation. Jobdecomp re-attributed the donated probe's serial span at 30.5-32.5 ms of text.balanced bulk-mt8's 42-45 ms wall (72%), 58-60 of json's 103-109 (55%) and 101-108 of dll32's 222-242 (45%): the shrink measurement re-parsed the span after the keep donation on the calling thread while every job worker idled, though the stream-MT core had posted its two parses to pool workers since 2026-09-17. `reach_probe::measure_shrink_concurrent` runs the shrink on a scope thread under the keep side at both donation entries, bulk MT's `donate_job_zero_prefix` and bulk single-thread's `compress_with_state_donated`, with a serial capped fallback for no_std. The probe costs its longer side instead of the sum. The concurrent shrink cannot know the keep cost, so it parses the full span with no abort cap, which is verdict-identical by the cap's own proof, and it moves the calling thread's pooled probe driver across and back because `MatchGeneratorDriver` is Send by the MT jobs' raw-window discipline. Gates were a 30-file all-levels dump, 20 balanced MT frames across json, text and skewed at w4, w8 and w16 in bulk and pledged-stream forms plus dll32 and dll100 at w8, all byte-identical, run-to-run deterministic three times, and the 120-cell sweep identical at +8.69%. Walls moved text.balanced bulk-mt8 1035 to 1155 MiB/s (x1.14 to 1.03), mt16 1010 to 1158 (x1.175 to 1.018, parity with zstd MT), json.balanced mt8 372 to 428 (x0.54 to 0.47), mt16 445 to 540 (x0.45 to 0.375), skewed mt8 +5.6%, dll32 bulk-mt8 -15% at 237 to 202 ms and dll100 -2% at 614 to 600. Donated single-thread cells moved json 147 to 156 (x0.814 to 0.776), text 1287 to 1348-1566 inside its 3-8% band, skewed 1718 to 1836, random 2172 to 2297, zeros 31123 to 32634 and dll32 134 to 143, so every probe-eligible shape's shrink parse was pure serial tax. The probe span halves everywhere, with dll32 at 102-106 to 85-88 ms, and the keep parse is now the probe's floor, including the DUBT head inside it.

The stock probe's own two measurements also parse concurrently. The last serial entry was `probe_staged`, used by the stream single-thread cores' staged heads (the pledged core at its staging gate, the open core at its streamed-span gate since R104) and the below-gate bulk-MT fallback for an 8-16 MiB frame whose job size falls under the span. The keep measurement stays on the thread's pooled driver while a scope thread parses the shrink on the donation kit's `DONATION_KIT`, full span and no cap, and the verdict is identical by the cap proof. No_std keeps the serial capped form. Pledged stream single-thread cells moved json -4.5% at 785 to 750 ms per three-frame repetition and text about -2%, inside its emitframe noise band because its aborted shrink was already the short side. Gates were 13 stream frames across json, text and skewed at w1, w4, w16 and pledged-w1 plus dll32 w1, all byte-identical, the all-levels dump identical, the 120-cell sweep identical at +8.69%, run-to-run determinism and green suites.

The shrink residue's apply gate keys on the probe's subject rule. The gate in `apply_level` was a value check on `chain_reach == Some(KEEP_REACH)`, and the btlazy rows 13-15 and opt row 16 ride `chain_reach` at exactly KEEP_REACH as their tree search domain without being probe subjects, because `reach_probe_eligible` is chain-only by design. A pooled single-threaded stream core never re-declares `reach_choice` across frames, the contract that keeps a frame's probe verdict alive through resets, so a row-9 Shrink verdict from an earlier frame on the same pooled driver collapsed a later Best-tier frame's 4 MiB tree domain to SHRINK_REACH. Json 32 MiB l13 stream-pledged read 4,639,754 bytes against bulk's 5,361,624, 13.5% denser and decode-valid, with median offset 524 against 324K and rep share 44.4% against 11.3%, and the leak artifact is not a lever. The gate now requires `Strategy::Chain` alongside the value. The l17 and l19 single-thread pledged splits are inherent rather than leaks, because a fresh-process single-thread parse reproduces the dump cell exactly, as json l17 fresh reads 4,481,380. Gates changed only json l13 stream single-thread open and pledged to the bulk bytes 5,361,624 and 5,361,627, with the 120-cell ratio sweep byte-identical at +8.69%, unchanged matrix walls because the matrix order never triggers the leak, green suites four times, and a test `shrink_residue_spares_non_subject_rows` that drives the choice at the parse level.

### Balanced storage swap

The balanced row's storage became a per-frame verdict on 2026-10-30, closing the tier's latency wall. The chain walk is latency-bound at about 66 cycles per link step over the 12 MiB H21-plus-C20 working set, and enc-dll-gap.md measured the tier at instruction parity with libzstd's L9 yet x1.31 the wall on dll100: the gap is the link chase itself, and libzstd's L9 runs row storage. `BalancedStore::{Chain,Row,RowHead}` in `params.rs` now decides the row's candidate storage from the frame head's sampled alphabet, at the same 8 KiB span the small-src and attempts verdicts sample. Narrow heads below 48 sampled distinct keep the stock chain row with its reach probe, so json and skewed frames keep their bytes exactly, and every pure `(level, shape)` query plus every MT job stays on the chain row. Wide heads on frame-continuous single-threaded frames of at least the probe's 8 MiB size bar take the row twin `row(21, 4, W26, 15 attempts, lazy2)` with LDM and the search domain at W24: libzstd's own L9 geometry at this ladder's far window, the domain capped one step under the row entry's 24-bit position wrap so older entries cannot rebuild as phantom candidates, with LDM owning the classes beyond the cap through the generate-side retain bar. The verdict resolves at the entry points that hold the head before the first block parses, the bulk slice path and the stream single-thread core's staging gates (a pledged frame at the probe's span, an open hint-less frame at the 8 MiB streamed gate since R104), and the reach probe stands down on a substituted frame because the probe is a chain-row experiment.

The cold-start DUBT head rides only the narrower wide class. A second bar at 96 sampled distinct splits it: text heads read 66-79 and take the head with the row (`RowHead`), dll heads read 108-213 and keep the bare row (`Row`). The head is the text lever — the row shares the chain's newest-first cold-start deficit, and without the head the row read text 89,436 bytes at 375.18 against the chain-with-head's 87,231 at 384.66, while with it the row's text frame is byte-identical to the chain's, because text's parse is head-dominated and the tail matcher choice moves nothing on that shape. On dll the head's btlazy parse of the first 1.125 MiB is pure wall cost at dll's tree speeds, measured at about 4% of the dll100 frame for a +0.07% size loss, so the dll class skips it. The LDM segment machinery the chain scan carries was ported into the row scan for the substitution: the gap-parse model with every bound retargeted at the segment end, the wholesale emission with its backward extension and catch-up fill through the plain row insert, and the bounded rep1 continuation, whose emitted length now clamps at its bound exactly like `rep1_chain`'s.

The geometry came from a frontier sweep against the chain at level 9 on bulk single-thread. The landed row reads dll100 at 134 MiB/s and ratio 5.37 against the chain's 114 and 5.31 and libzstd's 149 and 4.62, so the cell moves from x1.30 to x1.12 while going 1.1% denser, and dll32 reads 196 MiB/s at 7.98 against libzstd's 207 and 6.36, from the chain's 4,272,388 bytes to 4,205,309. Text reads 1856 MiB/s at 384.66 against libzstd's 1726 and 378.41, so the cell is ahead on both axes, from the chain's 1560 MiB/s at x1.11. The locked position-alternating wall A/B against the base build held every round: json flat at x0.77, text 1560 to 1856 and dll100 114 to 134 with no overlapping spreads. Json keeps the chain at x0.77 and 7.20 exactly, and the row on a json head measured x1.73, which is why the verdict's narrow class exists: the row's per-search scan volume is real work on dense near-repeats, the same evidence the attempts diet calibrates on. A rowLog 5 twin at 31 attempts was measured and refused: it bought text 378.68 and dll100 5.41 in size but read dll100 at 71 MiB/s, below the chain, because 31 verifies per position over dll's dense candidate rows are pure volume while the dll class's density already sits at LDM's far classes; the record lives in the negative notes.

Gates were the full-ladder bulk and stream corpus dumps byte-identical to the base build, the 120-cell ratio sweep, green debug, release, no-default-features and paranoid suites, dll100 and dll32 emitframes roundtripping through the libzstd CLI, and the tests pinning the verdict's class separation, the driver's substitution and the pooled-state contract. The ladder's collision pin moved to 3228 with the verdict axis added to the compile-time grid. The scope line stays open by design: MT jobs keep the chain parse, because the LDM capture lattice over MT strips is chain-shaped machinery that deserves its own round, and frames under the 8 MiB bar keep the chain, aligned with the probe's own surface. Since 2026-10-30 the verdict's head classification scopes the bulk MT dispatch's probe donation: a wide head predicts the Keep verdict and stands the donation down, with the mechanism, the dll-class byte effect and the measured walls in [mt-stream](mt-stream.md). The dll cell's residual x1.12 against libzstd is the W26-plus-LDM density lead's price at 16% denser than libzstd, and an attempts diet for the dll class inside the verdict is the follow-up lever.

The diet landed on 2026-11-06. The dll class the bare row serves resolves `RowAttempts::Light` from the same 8 KiB head sample the storage verdict reads, and `params_for_row` applies the twin's reduced budget of 8 candidates (`BALANCED_ROW_LIGHT_ATTEMPTS`) against the stock 16, 15 at the width-minus-one cap, while the text class resolves Stock behind its cold-start head and every narrow class, pure query, MT job and frame under the 8 MiB bar keeps the stock bytes; the verdict is static per frame, the R79 oracle bound's own discipline, and a resolved Light never reaches the stock chain row, so the plain narrow-class row 9 stays immune to a stray verdict off a pooled driver.

The calibration, the small-src swap's own form with sizes through `zstdx -c` and solo speeds over dll100 and dll32 balanced bulk single-thread at attempts 12, 8 and 4 against the stock 15, priced the class's own conversion rate: dll100 reads 143, 150 and 157 MiB/s at +0.101, +0.363 and +1.030 percent size against the stock 136 MiB/s and 19,518,767 bytes, and dll32 reads 215, 224 and 230 at +0.059, +0.242 and +0.742 against 204 and 4,205,312. The knee sits at 8, the 8-to-4 marginal exchange collapsing to 7.6 percent speed per percent size on dll100 against 21 over 12-to-8 and 49 over 15-to-12, so the twin lands at 8: dll100 reads 150 MiB/s at 19,589,682 bytes, +10.3 percent wall for +0.363 percent size, the density lead over libzstd at 15.7 percent against its 13 percent floor, and dll32 reads 224 MiB/s at 4,215,496 bytes, +9.8 percent for +0.242 percent, the lead at 24.5 against 23. Random's dll-class head reads byte-identical at either budget, so the diet moves exactly the two target cells' bytes. Gates were the full-ladder bulk, stream and mt corpus dumps byte-identical, the 120-cell sweep at identical sizes on all 120 cells with the geo-mean unchanged at +8.69%, dll100 and dll32 roundtripping through the libzstd CLI in both directions, green debug, release, paranoid and no-default-features suites, the class-separation and per-frame-state unit tests, and the locked position-balanced interleaved A/B, eight rounds per side, on dll100 and dll32 balanced single-thread with text, skewed, json and every mt control flat. The compile-time grid's collision pin moved to 4148 with the reachable Light-times-Row states added.

### Real-corpus scan diet

The real-corpus axes landed on 2026-11-24 with the row twin's own instruction attribution. Both jsonreal and textreal heads read wide (63 and 77 sampled distinct) under the storage verdict, so both balanced cells run `RowHead` and the row scan owns 88% of textreal.l9 and 81% of jsonreal.l9 encode — the cold-start DUBT head sits at 5-6%. Callgrind reads our textreal.l9 encode at 9.467G instructions against libzstd 1.5.7's 7.08G at IPC parity of 3.1 on both sides, and the split localizes the excess: the search closure (mask, collect, verify, extend) runs at parity with C's `ZSTD_RowFindBestMatch` at about 5.7G against its 5.84G, while the scan body carries about 2.1G over C's lazy2 driver at 0.65G. The body's overhead is per-iteration guard arithmetic, not selection semantics: the loop bars recomputed `end.saturating_sub(pos) >= hash_read` per iteration and per walk step, the post-match prefetch guard recomputed its own saturate per emit, and the verify loop recomputed `best_len.saturating_sub(3)` over all 107.5M candidate iterations per frame.

The diet is three byte-identical transforms in `parse_row.rs`. The segment computes `bar = end - HASH_READ + 1` once (0 below a sub-HASH_READ segment, so `pos < bar` stays exact at the frame-head corner a bare form would wrap into), and both loop bars and the walk's break guard compare against it; the walk's second guard and the post-match prefetch guard spell plain `p2 + hash_read`/`next + hash_read` end compares, which stay exact in the same corner. The verify loop carries the beat-check probe instead of recomputing it: it stays 0 until the first improvement, where the matched read4 at probe 0 guarantees ml >= 4, and every later update sits behind `ml > best_len >= 4`, so the update is a plain `ml - 3`. Callgrind moved textreal.l9 9.467G to 8.805G instructions (-7.0%) and jsonreal.l9 2.532G to 2.404G (-5.0%). The locked interleaved wall A/B against the base build, six iterations per round, read textreal.l9 at 3.53, 3.47 and 3.49 against 3.42, 3.42 and 3.43 s (-2%) and jsonreal.l9 at 0.976, 0.968 and 0.990 against 0.960, 0.967 and 0.957 s (-1.7%); the same-session matrix read jsonreal.balanced x1.141 to x1.097 and textreal.balanced x1.350 to x1.318 at unchanged sizes. Text and skewed balanced controls sat inside noise, and the synthetic json cell keeps the chain parse the file never touches. Gates were the all-levels dump byte-identical in 42 of 42 cells and green release, paranoid and no-default-features suites.

The attribution prices one follow-up lever for the same cells. The packed-tag mask scan pays about 24 instructions per search over 31.8M searches per textreal.l9 frame, about 330M instructions or 3.5% of the encode, against libzstd's broadcast, one 16-byte row load, one `pcmpeqb` and one `pmovmskb` at about 9, because its tags sit in a dedicated byte row; the packed form's saved second line on the 92M insert and covered-fill stores prices at roughly a third of that in instructions, so a dedicated tag row or a wide-SIMD mask variant was the open candidate on real shapes. Both arms were probed on 2026-11-26 and died on instructions, the giveback and the dispatch boundary eating the rowLog 4 mask saving on the target cells while the rowLog 5/6 rows cut at -2.3 to -4.9 percent; the record with the tables is in [negative matchers](../negative/matchers.md). The walk's pricing and rep-probe Option machinery stay the row's semantic differentiation and were left untouched.

R129 then priced whole-strategy substitutions rather than another candidate filter: the existing chain, dfast and level-8 configurations at API level 9 over both real and synthetic text/json cells. Chain loses speed on every real cell and fails textreal's density bar; dfast and the level-8 row fail the required libzstd density bars wherever they buy speed. No deterministic frame-head selection cleared the joint gates, so the shipped verdict stays unchanged. Exact sizes and the locked chain A/B are in [negative matchers](../negative/matchers.md#whole-strategy-lighter-row-pareto).

## Tree rows

### DUBT structure

The tree tier uses a faithful port of libzstd's doubly-unsorted binary tree in `dubt.rs`, covering `ZSTD_updateDUBT`, `ZSTD_insertDUBT1` and `ZSTD_DUBT_findBestMatch`, replacing the retired shallow-insert architecture. The fill pays three stores per position, a hash-head update, a chain link to the previous head and an unsorted mark, with zero compares. Sorting amortizes into searches: a search walks its bucket's unsorted chain while reversing slot 1 into a backtrack link, nullifies the chain's far end as libzstd's deliberate ratio-for-speed cut, batch-sorts the walked nodes oldest to newest with one budgeted descent each, then descends the sorted tree collecting strictly improving candidates. C returns one best, while our literal-aware selection consumes the whole improving set, worth about 0.5% over zstd-13 at equal knobs. Match interiors and stepped-over positions never pay beyond the fill, which is the entire speed point over a fill-time-sort tree.

Slot discipline carries soundness. Slot 0 is the chain link while unsorted and the smaller child once sorted, and slot 1 is the mark and then the larger child. Children are always older than their parent, and every sorted node's slots were written by a completed descent, so a descent never crosses an unsorted node. The `UNSORTED` sentinel is 1, which is position 1's own stored form, the same ambiguity libzstd documents in `ZSTD_insertDUBT1`. A child pointer to it misreads as unsorted and costs at most one extra re-sort, which is bounded and byte-verified. Entries are raw u32 positions with no epoch tag, and a restart clears the heads only because the ring needs no clear at all, and the MT job-start clear is likewise deferred to the first searching block.

The collection cap must be block-scale. An early exit at `sufficient_len` 32 stops the descent's threading with the walk, and the tree starves on match-rich data: the tiny-vocab ladder synthetic collapsed to 28110 bytes against L9's 24142. Moving the cap to `OPT_NUM` 4096, like the optimal parser's own walk, gave 19390 bytes, past even the old Keep-retention rescue at 22761, and json moved 5472046 to 5364906 on the same edit.

The lazy2 selection loop is a port of `ZSTD_compressBlock_btlazy2`. Each position's repcode and tree candidates compete on value minus offset price. A two-deep lazy walk chases a better start under libzstd's alternating margins, rep times 3 plus 1 plus 4 and then rep times 4 plus 1 plus 7. Literal-offset matches backward-extend into the pending literals, and an offset-2 chain follows every emission. This replaced the tier's earlier low-config optimal-parser rows, which read json x4.22 and skewed x6.22, an algorithm-class mismatch. Displaced literals price at the previous block's fed-back Huffman code lengths through `lit_value`, clamped to 6 bits per byte, with flat 4 bits before the first feedback, which is libzstd's raw `ml*4` scale bit-for-bit.

The DUBT port retired the 2026-09-13 shallow-insert architecture: the opt tree with a split `insert_log` budget, `FillTerm::Keep` link retention and the STALE/taint recount machinery. The DUBT tree beats the rescue outright at 19390 against 22761 bytes on the synthetic. The one measured loss is json's retention edge, ratio 6.27 to 6.25, traded for 24% to 52% tier speed. Rows 13, 14 and 15 ship C's exact S4, S5 and S6 ladder at H22, H23 and H23. The old json edge of the Keep tree at +2.2% over zstd-13 was retention-only and is deliberately not ported: S5 deepening buys no json ratio at 5472469, flat, for 24% less speed, and keeping frontier links on budget exhaustion buys +0.05% for -12%.

### u32 entries and selection

The stubborn skewed.best cell at x2.87 was a memory-footprint artifact. Taint-free attribution on the 32 MiB corpus put 83% of cycles inside `find_all_matches` at IPC 0.44, with 200M L1 data-cache and 100M dTLB load misses per pass over a 96 MiB ring and heads working set. The u64 entry form doubled libzstd's 48 MiB, which is U32 `chainTable` plus U32 `hashTable`. Per pass, the event table read 19.4M searches, 14.1M filled, 12.5M chain-walk steps and batch sorts with 26.4M sort descents, 49.8M sorted-descent steps and 76.2M `count_from` calls averaging 4.5 verified bytes, about 460 cycles per tree visit, a serialized DRAM-latency load per step while the compares are trivial because 16-symbol data makes every 5-gram bucket about 14 entries deep.

The port truncates positions to u32 and rebuilds them against the scanning position, because candidates are window-bounded and the high bits are implied. A stale entry from an earlier 4 GiB period rebuilds as an in-window phantom that dies on the range check or the byte verify, the same accepted class as the chain tables, while the null link is a separate case: its stored 0 rebuilds as a live in-window distance above any 4 GiB boundary the window reaches across, and the byte verify does not reject it because the boundary position is real window memory. The admission therefore rejects the null link by its stored form (`PackedPos::admit`). `POS_BIAS` stays 0, so position 0 reads as the null link and 1 as the unsorted mark, the identical sentinel collisions the u64 form carried, and the full-ladder dump stays byte-identical. A +2 bias, libzstd's `ZSTD_WINDOW_START_INDEX` reservation, measured +543, +97 and -224 bytes on json, text and skewed and was not taken. Footprint halves to 48 MiB per encoder, times MT workers. Solo perf stat on skewed moved cycles 41.2G to 26.3G and dTLB misses 99M to 62M. The matrix moved skewed.best x2.865 to x2.16-2.22, json.best 1.627 to 1.38-1.50, and text.best 1.184 to 0.82-0.94, ahead of libzstd for the first time.

A json level 13 comparison against libzstd measured the remaining gap as events for density plus per-event codegen. Ours runs 6.75G cycles and 8.93G instructions at IPC 1.33, and libzstd runs 5.07G and 5.99G at IPC 1.17, with L1 data-cache and branch misses at parity at 1.08x and 1.04x. The instruction excess splits 1.20x times 1.41x: we run 6.83M `find_best` calls against libzstd's 5.67M `ZSTD_DUBT_findBestMatch`, the wider parse that makes json.best 2.5% and dll100.best 12.8% denser than zstd-13, and pay 1053 instructions per call against its 757. The per-event count is about 94M sorted-descent steps, 85M batch-sort descent steps, 49M unsorted-walk steps and 179M `count_from` calls, one per descent or sort step. C's count is a compare ladder from 4-byte to 2-byte to 1-byte with no tzcnt at comparable instructions per call, and its loop bookkeeping is similarly stack-spilled, so the per-event spread is many 2-3-instruction licks from the u32 rebuild, the second bound of the range check, `at_end` and pricing. The 2026-09-21 diet of const-mls monomorphization, fused span checks and noalias fill took 100M instructions off the pass, giving text.best +5% because it is fill-dominated and json and skewed +1% to 2%. What remains is structural: cutting events means cutting the density mechanism, and the per-event residue is distributed. Skewed amplifies both factors at 15.1G instructions against C's 9.7G, 19.4M calls and IPC 0.54 against 0.74, the same instruction stream on a latency-bound walk.

Literal-scale hoisting split the per-position price from the per-candidate price. Every candidate of one search prices its length against the same four `lit_lens` bytes, but `lazy_value` re-gathered them per candidate behind the matches-array loop and LLVM did not hoist that. Splitting into `lit_scale` per position and `scale_value` per candidate moved driver instructions 4.50G to 3.48G on skewed (-23%, against libzstd's 1.12G for the same events, the remainder being the literal-aware pricing itself), and whole-encode instructions -8.2%. Output is byte-identical.

Selection is fused into `find_best`. The walk no longer collects the improving set into a shared matches array: the descent prices each strictly improving candidate where it is found, value minus offset price against the position's literal scale, and returns the two argmaxes the lazy loop consumes through `Found`, the longest repcode at price 0 and the best non-rep by score. Reps precede tree candidates in collection order, so the driver's tie rule `rep_v >= cand_score` keeps the rep and reproduces the array loop's first-strict-max argmax bit-for-bit. The driver drops its per-candidate loops and three of its four per-position `lit_scale` gathers, and a per-block clamped price table of `min(len,6)` folded once makes `lit_scale` four L1 loads and three adds. The x4 lazy arm folds its `/4`s away because `v*4/4 == v` exactly. Output is byte-identical, and whole-encode instructions moved json 9.58G to 8.85G (-7.6%) and skewed 3.48G to 3.05G. Wall moved json.best x1.450 to x1.380-1.392 over 9-16 interleaved rounds in quiet windows, with a co-tenant window re-measuring x1.45 at ±0.04, while text and skewed stayed flat.

The remaining json.best gap is per-event codegen plus event volume. Instrumented counters on json 32 MiB measured ours against C at 6.84M against 5.67M searches, 26.8M against 27.9M fills, 12.5M against 6.1M unsorted-walk steps, 33.0M against 25.9M batch-sort steps, 53.3M against 31.1M sorted-descent steps and 77.8M against 57.6M count calls. Events run 1.2x to 2.1x C because the denser parse searches 21% more positions and walks deeper bucket backlogs, yet instructions run about 4x at 8.9G against 2.2G on the CLI at IPC 1.29 against 0.46. Our loop is throughput-bound and C's is latency-bound, so instruction cuts convert about 1:1 for us and hardly at all for C. The per-node differential is 64-bit unpack arithmetic plus register pressure, and two restructurings to close it regressed, so the index form LLVM lowers today is a local optimum. Cutting events would cut the +2.5% density itself, so no safe lever is identified and about 1.2x to 1.3x is the shape's ceiling short of an event-side rethink.

A measurement pitfall this uncovered: `callgrind --toggle-collect` under-collects this function family. The earlier 2.4G-instruction pricing attribution came from a toggle-limited view that missed most of the inlined finder body, and the array round trip the fusion removed was really 0.7G of a 9.6G encode. Cross-implementation cost models need whole-program callgrind or perf-stat instruction counts.

The skewed.best gap decomposed the same way on 2026-11-01, at true same-level pairing. The `job_trace` compare counters read per 32 MiB pass at L13: skewed 79.8M compares averaging 5 B (0.34 GiB matched), json 77.7M at 17 B, dll32 23.2M at 96 B — skewed carries the shortest compares of the corpus, because the deep frame-continuous tree's sort depth prunes candidates within a few bytes even on a 16-symbol alphabet, so the long-compare kernel's switch point is never reached and the feedback gate correctly holds the shape on the scalar loop. Callgrind on the 1 MiB slices against libzstd-13 measured ours at 330.5M against 216.0M Ir (1.53x) on skewed and 290.2M against 162.5M (1.79x) on json, at equal cache traffic on skewed (D1 reads missed 2.07M against 2.06M, LL 0.60M against 0.66M). The event mix explains the instruction excess: C runs 749K searches against our 595K (0.79x) at about 160 Ir per search against our 381 — C's lazy2 searches nearly every position with a bare tree call, ours searches fewer positions and pays the rep block, the pricing and the deeper bucket backlog per search. Skewed's wall gap exceeding its instruction gap (x1.85 against 1.53x) is the 80M-step walk's DRAM-latency regime; the excess itself is per-search fixed machinery plus event volume, both byte-locked or at the documented codegen local optimum.

### R87 Track A per-search decomposition

The best tier's per-search volume decomposed by exclusive per-line callgrind on the 1 MiB gungraun slices (raw `fl=`/cost-line aggregation, callsite-inclusive rows skipped). Whole-encode file shares: the finder's `dubt.rs` source carries 45.1% of skewed.best and 42.5% of json.best, the `btlazy.rs` driver 15.2% and 6.8%, and `opt.rs` — which for this tier is essentially the compare kernels — 4.0% on skewed against 21.5% on json. That contrast is the json instruction excess in one number: json's compares average 17 B against skewed's 5, and the kernel's cost tracks the compare length while the walk's does not.

Inside the finder's line-attributed Ir, the buckets split by shape: skewed pays the rep block 37% against the sorted descent's 14.7% and the batch sort's 3.9% (its searches find rep candidates and prune the tree fast), json pays the sorted descent 41.3% with the batch sort at 17.5% and the rep block 18.5% (deeper bucket backlogs to thread). The count machinery's own share — `opt.rs` plus the finder's line-zero asm entries — sits near 19% on skewed and 36% on json, which is what motivated the first-word peel falsified in the [matcher negative results](../negative/matchers.md): the kernel's per-call entry cost is real, but the saving only exists in the first-word-mismatch regime, and the opt family's common-prefix starts make the peel overhead there.

### Driver rep0 re-probe skip

The driver's depth-0 rep0 probe is dead whenever it re-derives the search's own rep0 candidate: when the anchor is not flush, the probe runs at `pos` itself, where `find_best`'s rep block already probed rep0 under the same count bound (both start at `min_match` 4) and the same literal scale, so the merged incumbent already holds the longest rep at price 0 and an equal score cannot pass the probe's strict `>`. C's lazy2 never pays this duplicate — its only depth-0 rep check sits at `ip+1` unconditionally, while the same-position rep probing is our wider selection's own mechanism; the driver-side repeat was port residue. The skip's soundness condition is one register compare, `rep0 <= max_window`: inside the tree domain the candidate resolves either at or above the search's floor (probed identically) or below the window base (both skip it), and only a longer-than-domain rep0 — an LDM-class far offset, reachable only on LDM-armed rows — leaves a band the search floors away but the probe, bounded at the window base, accepts. The first form computed the floor per position (`pos - max_window` clamped, `checked_sub`, compare) and lost skewed.best +0.92% Ir: the predicate ran at every probed position while the covered probes it removed did not pay for it, so a skip's own arithmetic is part of its budget. The register-compare form landed: gungraun read best json -0.34%, text -1.08% and skewed -0.57%, every other tier bit-identical, and output is byte-identical across the full-ladder bulk and stream dumps.

### Frame fixed costs on RLE frames

The 2026-09-16 matrix showed zeros regressions of 2.9x and 5.1x, with encode single-thread throughput falling from 46,548 to 16,080 MiB/s and from 43,534 to 8,515. The suspected rep1 covered-fill linking was exonerated because `insert_covered` long-match fills insert two anchors regardless and a link-less revert moved nothing. An RLE-class frame's encode is O(1) per block, one `is_uniform` scan at about 40 GB/s plus an RLE block header, so any per-frame O(tables) cost dominates it while amortizing invisibly on real shapes.

Three costs were found and landed on 2026-09-15 and 2026-09-16. The DUBT rows' eager per-reset clear zeroed both tables, 48 MiB at l13, every frame because u32 entries carry no origin. `dubt_stale` now defers the clear to the frame's first searching btlazy block, so all-RLE and all-raw frames pay nothing while every frame that searches sees exactly the same clean tables. Zeros.best moved 9,984 to 41,143 solo with the clear toggled off, and the matrix moved 8,515 to 42,918. The row-9 head's arm-time clear also drops its ring fill the same way, and `fill_window_grid`'s BtLazy arm defers its heads clear to the first searching block because nothing between the prefill and it reads the heads.

The reach probe's same-size table re-zero came from `apply_level` keying its table realloc on `params != self.params`, so the probe's Keep and Shrink `chain_reach` alternation, a walk bound rather than a table size, re-dropped and re-zeroed the chain family on every parse. The realloc now keys on table lengths, and kept tables carry the previous parse's position-guarded, byte-verified entries. With the probe disabled solo, 18,112 moved to 40,312, and the post-fix matrix moved 16,080 to 41,768, with the remaining 10% against 09-14 being the probe's by-design two 2 MiB head parses.

The third cost was the LDM alphabet gate dropping the pooled `LdmState`. On shapes below 128 symbols the gate's `self.ldm = None` freed a 2 MiB table every frame and `apply_level` re-allocated it, paying a calloc memset, `restart`'s eager 2 MiB fill and kernel fault churn, and a trace counted three new and restart cycles in three iterations at l13. The gate now parks the state beside the pool, and `restart` defers its table clear to the first `fill` or `generate`. Zeros opt and ultra moved 30,874 and 29,958 to 41,208 and 39,633, and best carries the same win. Gates were a byte-identical full-ladder dump and 120-cell sweep including zeros, with the probe's Shrink edge and every parse decision unchanged, and `pooled_state_reuse_is_output_neutral` green. The lesson is that the limited-update family is not only about insert volume: every per-frame O(tables) fixed cost is a hidden RLE-shape tax, and deferring clears to first use keeps their determinism contract byte-intact because clear-before-first-read equals clear-at-reset when nothing reads in between.

### The RLE gate's vector kernel (R145)

The uniform-run gate `encoding::util::is_uniform` is the whole cost of a zeros-class frame. `perf record -F 2000` over `prof enc 1 400 bench/corpus/zeros.raw` puts 92.4 percent of the cell's cycles in it, the file's remaining 7 percent spread over the checksum, the frame header and kernel fault churn, and `perf stat` reads 12.07M instructions and 5.29M branches per 32 MiB encode, 0.36 Ir/byte for a shape that runs no scan at all. `prof enc` reads 43,965 MiB/s on that payload against libzstd's 9,994, so the ladder's zeros.fastest x0.20 is a 4.7x win and the gate is a pure wall term on a won cell.

The shipped body compared four u64 words per 32-byte batch. LLVM lowered the xor/or fold into four `cmp` plus four `jne` there, so the gate was branch-bound at 11 instructions and 5 branches per 32 bytes, and the 5.29M branches are that lowering rather than the data. The kernel is now one 64-byte AVX-512 mask compare per block (`vpcmpneqd` + `kortestw` + `jne`, 6 instructions and 2 branches per 64 bytes) behind one `SimdTier::Avx512` clamp check and one `is_x86_feature_detected!`, with the former body kept as `is_uniform_portable`. The early exit is unchanged, because the compare runs per block and returns on the first mismatch, which is what every non-uniform frame pays. `avx512bw` is required in both the `target_feature` and the runtime detect: with `avx512f` alone the byte-compare intrinsic stays an out-of-line call that spills the broadcast to the stack and reloads it every block, so the `avx512bw` feature and detect are both load-bearing.

Six interleaved position-balanced rounds a side, `matrix --mode enc-st --parallel 1 --budget-ms 200`, medians: zeros.fastest 49,003 to 62,382 MiB/s (x0.204 to 0.161, +27.3 percent), zeros.fast 48,414 to 62,636 (x0.176 to 0.137, +29.4), zeros.balanced 31,213 to 35,386 (x0.056 to 0.049, +13.4), and json.fastest -0.4, json.fast -1.5, json.balanced -0.6, text.fastest -1.2, text.fast -0.2, text.balanced +0.3, random.fastest -0.2, random.fast +0.1 and random.balanced -0.4 percent. The non-uniform cells are the gate's early-exit arm, one 64-byte load against the portable body's one 8-byte compare, so their readings are the host's own spread.

The ceiling is the read stream, not the compare. The portable body reads 59,812 MiB/s on 256 KiB, 55,216 on 1 MiB, 58,674 on 4 MiB and 47,461 on 32 MiB, so it is instruction-bound inside L2 at 13.3 B/cycle and loses 21 percent to L3 at 32 MiB. The vector kernel lands the 32 MiB cell at 61,687, past the portable body's own 4 MiB figure, so further kernel width has nothing left to win and the remaining term is the 32 MiB streaming read, tracked as todograph item `r145-rle-gate-stream-form`.

`match_generator::gates::strip_is_uniform` was the same predicate with a second copy of the same AVX-512 body, used by the strategy grid's strip prefill and span gate. Its five call sites and the adopters now call `util::is_uniform`, so one kernel serves the block encoder, the checksum backend and the strip prefill, and the strip's portable fallback moves from a byte-at-a-time loop to the same word batching.

Gates: `dump --all-levels` and `dump --stream --all-levels` at `--parallel 2` from the base binary and the patched one, 70 bulk and 280 streaming frames over the five synthetic shapes and every covered row, both `diff -r` empty.

### The RLE gate's block loop (R146)

R145 left the gate's kernel at six instructions and two branches per 64-byte block, a mask compare plus `kortestw` plus the loop branch, and named the 32 MiB stream as the remaining term: the kernel reads 61,687 MiB/s there against 58,674 at 4 MiB and 59,812 at 256 KiB through the portable body. This lane cut the loop's branch density and priced the round's three memory-side forms on the same cell.

The loop now folds four blocks into one branch. Four 64-byte loads feed four `vpcmpneqd` byte compares, three `kand`s keep the masks in k-registers, and one `ktest`/branch per 256 bytes resolves the group, so the body is about 3.25 instructions per 64 bytes against six, with four independent loads in flight ahead of the branch. The verdict is exact and identical to the portable body's: a mismatch anywhere in the group returns false, and the early exit resolves one 512-byte round late instead of at the first block. A new unit test, `uniform_gate_matches_portable_reference`, plants a mismatch at every 64-byte boundary, group boundary and frame tail across 15 lengths and requires the vector verdict to equal `is_uniform_portable`'s.

Cell medians, six interleaved position-balanced rounds a side of `matrix --mode enc-st --parallel 1 --budget-ms 200`. The table is a throughput ratio, candidate over base, so values above one are faster; the harness's own `x` is the per-round time ratio `a/b` that `AbReport::print` emits, so `x` below one points the same way as a ratio above one, and `matrix`'s `x` is that time ratio against libzstd.

<!-- prettier-ignore -->
| 32 MiB, cell | base MiB/s | candidate MiB/s | candidate/base |
|---|---:|---:|---:|
| zeros.fastest | 57,907 | 61,764 | 1.067 |
| zeros.fast | 57,521 | 60,960 | 1.060 |
| zeros.balanced | 33,763 | 35,452 | 1.050 |
| json.fastest (early-exit control) | 674 | 674 | 1.001 |
| json.fast | 436 | 439 | 1.008 |
| json.balanced | 154 | 152 | 0.990 |
| text.fastest (early-exit control) | 334 | 335 | 1.004 |
| text.fast | 328 | 329 | 1.002 |
| text.balanced | 862 | 863 | 1.001 |

Size sweep of the gate path, `prof enc 1 <iters>` over truncated `zeros.raw` payloads pinned to one core, 6 interleaved rounds a side, medians. The gate holds 87.2 percent of a zeros frame's cycles (`perf record -F 3000 -g` over `prof enc 1 300`), so this is the gate's own size response with the frame's other 12.8 percent folded in.

<!-- prettier-ignore -->
| payload | base MiB/s | candidate MiB/s | candidate/base |
|---|---:|---:|---:|
| 256 KiB | 94,414 | 113,440 | 1.202 |
| 1 MiB | 89,449 | 101,110 | 1.130 |
| 4 MiB | 95,200 | 111,418 | 1.170 |
| 16 MiB | 94,198 | 106,598 | 1.132 |
| 32 MiB | 62,744 | 65,547 | 1.045 |

The scaling loss survives the cut. Between 4 MiB and 32 MiB the candidate loses 41 percent while the in-cache sizes gain 13 to 20 percent, and the residue is the read stream, not the loop. `perf stat` reads one gate pass per 32 MiB frame on both builds: 3.31M instructions, 0.0987 Ir/byte, on the R145 loop and 1.55M, 0.046 Ir/byte, on the landed one, which is each loop's per-byte rate, and the block gate is entered 256 times per frame, one per 128 KiB block, so the per-call prologue is 0.2 percent of the cell. Instructions per byte and L1 load misses per line are identical at 16 and 32 MiB on the same binary, while the 32 MiB frame runs 1.8 times the cycles, so the extra cycles are stalls on the caller's 32 MiB frame buffer and not trip count or pointer arithmetic. An ignored in-crate sweep that scans one reused 32 MiB buffer back to back read the base kernel at 91.5 GiB/s at every size from 256 KiB to 32 MiB, where the base frame path reads 62.7 at 32 MiB: the loop has no size term of its own, and what the frame path adds is the cache state of the frame's own bytes between calls. Three memory-side spellings price that term below.

The refusals are in [negative](../negative/matchers.md#the-rle-gates-memory-side-forms-r146).

### Frame-start clear and head-load hoist

The frame-start clear diet made the clear heads-only and the ring clear provenance-based. Every btlazy2 frame start cleared both DUBT tables, 48 MiB of zeroing at H22 and bt22 before the first searching block, and the MT job path paid it twice over through the eager `fill_window_grid` heads clear plus the deferred `dubt_stale` clear of both. The ring clear is redundant because every ring read is reached through a link whose value names a position the current parse already filled: entry points are the heads and fill-time chain links, both zeroed or this-parse, and followed links were written by this parse's fills or descents. The fill rewrites both ring slots of every position it covers, so stale ring slots are unreachable and not merely range-checked, with a provenance note in `dubt.rs`. Effects over interleaved and solo A/B with cycles at equal instructions: dll100.best bulk moved 25 to 27-28 MiB/s at -10.2% cycles and identical instructions because the 32 MiB ring fill was evicting the whole L3 before the parse, so the win is cache-side rather than memset-side, text.best bulk +4%, text.balanced bulk +5% from the head's 12 MiB fill, and text.best stream +2% on top of the pool. NT stores at the frame-start site are falsified because the plain fill's L3-warm lines serve the first fill and search pass. Gates were a byte-identical full-ladder dump and 120-cell sweep and a green suite.

The head-load hoist moved `find_best`'s walk entry, the `hash_main` computation plus the head-slot read, above the rep-probe block. A rep hit runs `count`'s equal-run scan as one long inner loop, and uops allocate ROB slots in program order, so the descent's first table load could not issue until the count loop drained decode. `get_all_matches` hoists the same pair above its rep and hash3 phases, where the opt tier's head read sat after both. The move is value-identical because nothing writes `table` between the early read and the walk's own head store: the rep probes read only the window and write locals, the unsorted-chain reversal, nullify and batch-sort write only bt ring slots, `find_hash3` touches only the hash3 table, and every early-exit path writes the head after the read and returns. Output is byte-identical across the full-ladder dump, `dump --stream --all-levels` in single-thread and MT modes, and the debug and paranoid suites. Interleaved solo A/B moved l13 skewed 17.73 to 17.02 seconds (-4.0%), json 4.53 to 4.36 (-3.6%) and dll100 12.94 to 12.74 (-1.5%), and l19 moved skewed -1.1%, json -0.7% and dll100 -0.8%, with all six cells' samples fully separated. L9 and l3 stayed flat because they are different families with no placement spillover. The opt tier's smaller take is its shape: the DP amortizes the one head miss over deeper walks and rep-gated positions skip the block. This is the harvestable twin of the falsified descent prefetch, recorded in the [matcher negative results](../negative/matchers.md). The descent's branch form is load-bearing the same way: the ordering compare of both descents lowers to a branch and the child load issues on the predicted path past it, while a forced select form of the same pick, which puts the load's address on the compare result, measured json.best +4.56% instructions at byte-identical output, recorded with the audit of every remaining cmov in the [matcher negative results](../negative/matchers.md).

### Best-row cold head

The text.best cell sat 0.15% to 0.23% behind, and the whole deficit was the first 448 KiB. Localization with `seqstats --ref-frame` plus a per-64 KiB band diff of positioned triples showed +1,262 literal bytes against zstd-13, with body and zero tail at parity, ten head literal runs above 50 bytes against the reference's four, 673 missed reference matches worth 6,278 bytes, and short ml 5-9 matches at offsets from 2^5 to 2^12. The lazy loop's miss path stepped with the fast and chain ramp `1 + miss>>2`, where miss counts consecutive no-candidate searches, while libzstd's whole lazy family steps `1 + (ip - anchor)>>8` with `kSearchStrength` 8, so a literal run under 256 bytes searches every position. The ramp engages after four misses and mid-run positions were skipped, and in a cold head no indexed history can recover them later, so each skipped matchable position is a permanent literal. Past the head the parse is match-dense at average literal length 1.02 and the ramp never engages, which is why the deficit ended at the head.

The ungated C-step measured the other side's cost: json.best +590 bytes and skewed.best +2,011 bytes, because the ramp's skipping is a ratio win on rep-dense shapes. The landed fix is `LazyStep` in `encoding/btlazy.rs`: the frame's first four blocks, 512 KiB under `BT_DENSE_LIMIT`, parse at libzstd's exact step. It arms only at genuine frame starts, meaning a reset or MT job zero's empty strip, so strip and dictionary-warm starts never arm, and it is gated at the frame's first searching block by the same 48-symbol alphabet bar as the row-9 head, so json's 39 and skewed's 16 keep the ramp. Row 9's DUBT-head bridge keeps the ramp because its calibrated parse stays frozen.

Results: text.best bulk single-thread moved 87,149 to 86,842 bytes (-0.35%, reference 86,951), head literals 25,410 to 24,172 against the reference's 24,148, and missed reference matches 673 to 326. Dll100, dll32 and dll16 l13 emitframes each shrank by 4,108 bytes from job zero's head. The full-ladder dump differs only at text.l13. The 120-cell sweep, diffed against a baseline-worktree sweep, moved exactly the four text.best cells from -0.15%, -0.22%, -0.22% and -0.23% to +0.20%, +0.13%, +0.13% and +0.12% in stream single-thread, bulk single-thread, stream MT and bulk MT forms. The sweep geo-mean is +8.67% with the worst cell at the pre-existing json.fast.bulk-mt -0.14%, and mt4 equals mt8 deterministically. Speeds stay in band at text.best x0.81-0.83, json.best x1.42-1.43 and skewed.best x2.12-2.14, because the head's extra searches are bounded to 512 KiB per frame.

### u64 SIMD compare for MT jobs

The dll100 MT best-tier collapse at stream-mt8 x14.27, measured on 2026-10-02, was not scheduling. Job decomposition put 94.9% of job time inside `find_best` at about 1.15x the single-thread search count but 28x the compared bytes. The MT jobs' freshly filled 4 MiB strip trees are shallow, with budgeted sort and orphaned subtrees, so their `common_smaller/larger` start offsets stay low and dll's multi-KiB twin regions get re-compared full-length per candidate: 4084 bytes per call against the single-threaded 144, about 624 GB of byte compares per 100 MB against 18 GB, while the deep single-threaded tree's sort depth is what skips them.

`count_from_long` is `count_from`'s pure-function twin that switches to a 64 or 32 byte-per-step masked byte-compare kernel, AVX-512BW `_mm512_cmpneq_epi8_mask` or AVX2 movemask, once a compare is still running at 64 bytes. It sits under the `common::simd` runtime tier clamp and `ZSTDX_SIMD_FORCE`, byte-exact across tiers by construction. Selection is compile-time: `DubtFinder<MLS, LONG>` and the btlazy parse monomorphize over `LONG`, armed from the driver's `LdmArming` context so jobs get it, and single-threaded rows kept the scalar loop at this point because json.best pays about 15.2M sub-64-byte calls per MiB where the long form's phase-one cap is a per-call tax. The ST rows later armed the same form by parse feedback, one section down. Gates were a byte-identical 120-cell ratio sweep, byte-identical forced scalar, AVX2 and AVX-512 tiers, gungraun encode instructions for best json, text and skewed at -1.2%, +0.2% and -1.2% against the pre-change build, all other rows within ±0.15% or identical, and a green full suite including no-default-features because the kernels are `std+x86_64` gated and the MT job machinery they serve is std-only. Effects over locked interleaved A/B: dll100 stream-mt8 best moved 6 to 15-16 MiB/s (x14.27 to x5.4) and bulk-mt8 best ceiling 13 to 29, with opt, ultra and single-thread rows flat because their compares never reach the switch point. The residual x5.4 is the twin-compare regime itself at SIMD speed, because the shallow-tree re-compares are the byte-identity contract rather than a bug.

### Repcode-probe liveness verdict

The finder's repcode block descends from the optimal parser's candidate set: three repcode probes per search, the {rep1, rep2, rep0-minus-1} form at ll0, where C's btlazy2 probes one repcode per position and never inside the search. Counter builds over the corpus put the set's value and its cost on opposite shapes. Json's probes find candidates at one search in eight with 525K rep1/rep2 wins per 32 MiB and repcode sequences at 11.3 percent of the output, dll32 reads 33.8 percent, while skewed's 16 symbols keep the repeated-offset history permanently pointing at non-matching bytes: 58.3M probes per 32 MiB produce 681 hits, three candidate window loads per search paid alongside the miss stream the tree walk waits on. The probes' offsets are near, so their loads mostly hit cache and the cost is instruction-side, which is why the wall converts at the latency-bound shape's discount.

The landed form is a per-block verdict with the LongCompare pattern: `RepProbes` in the driver, `Full` by frame-start default, and a block with at least 256 emitted sequences whose repcode share, wire off-codes 0 and 1, sits under one in 64 parses its next block with the set cut to rep0 at ll0-0 searches and nothing at ll0-1. The cut rides a `const REPS` monomorphization of `DubtFinder`, twelve `go!` arms in the block dispatch, so the full form compiles source-identical, and rep0 stays probed under the dead form, which is the one code alive on every measured shape and the re-arm evidence: the verdict reads the block's own emitted sequences at the bridge, outside the search path, and a frame whose rep field comes alive flips back one block later. Sparse blocks, text's hundred sequences among them, leave the verdict untouched, and skewed's single-block small frames keep their bytes because the verdict only ever takes effect from the second block on. Skewed reads one repcode sequence per 22,600 against the bar's one in 64, a factor 350 below it, with json seven times above. The dispatch and evidence forms that lost are in the [matcher negative results](../negative/matchers.md).

Gates and results: gungraun over the 1 MiB slices reads skewed.best 327,758,901 to 275,435,487 instructions, minus 15.96 percent, moving the cell against libzstd 1.5.7 from x1.64 to x1.38, with json.best at +0.04 and text.best at +0.12 percent and random and zeros exactly unchanged. The locked interleaved A/B moved skewed l13 at 0.976x over eight rounds with disjoint per-round ranges, and a hard-cut probe behind an environment knob measured the mechanism first at minus 11.3 percent Ir and minus 3 percent wall. The full-ladder bulk, stream and mt4 dumps move exactly the skewed l13 cells and nothing else — four stream grid cells, one bulk file, one mt file — with 72 emitframe cells covering the interrupted dump tail at byte equality, and the focused best-tier ratio sweep reads the four skewed cells 4.1 KB apiece denser with the other sixteen byte-identical. Cutting the driver-side rep0 probe and the offset-2 chain as well measured nothing beyond the finder cut in interleaved rounds, 0.972x against 0.971x on skewed, so they stay stock. Suites green at 489 debug, 285 no-default-features and 489 paranoid.


### ST long-compare arming by parse feedback

The single-threaded rows kept the scalar compare on the premise that the frame-continuous deep tree's prefix offsets keep compares short. Instrumented compare-length histograms at L13 split that premise by shape. dll100 single-thread runs 132.9M `count_from` calls per pass whose lengths are bimodal: 99.1% of calls end under 64 B, but the 1.23M longer ones carry about 17.3 GB of the 19.0 GB compared-byte total, roughly 14 KB per long call, because the deep tree's sort depth skips the twins' heads and then verifies their full multi-KiB bodies one candidate at a time. Json and skewed hold the premise exactly, with zero calls reaching 64 B over 32 MiB: json's mass sits at 8-63 B and skewed's under 16 B.

Forcing the long form onto every ST row measured both directions under the lock. dll100 L13 moved 28 to 31 MiB/s, +10.7%, at instructions 73.3G to 48.7G per two passes, -33.6%. Text.best read +0.8%, skewed and random flat, dll100 at L15 flat, and json -5%: where no compare ever reaches the switch point, `count_from_long`'s phase-one cap arithmetic is a per-call tax on the sub-64-byte call mass. The instruction-to-wall conversion on dll100 is one cycle in seven, 51.6G to 48.1G at -6.8%, because the walk is memory-latency-bound at 770M L1 load misses per pass and the scalar compare's instructions were issuing under the walk's misses.

The landed arming is `LongCompare` on the driver, feedback from the parse itself: a block that emits a match of `LONG_COMPARE_ML` (64) bytes or more has verified a compare of that length, which is exactly the kernel's switch regime. Frame rows start `Short`, so a frame's first searching block keeps the stock compare, and the first long emission arms `Long` from the next block on. Job rows start `Long` as before, derived alongside the arming context at `set_ldm_arming` and re-derived at the per-frame strategy phase reset, and the driver image carries the verdict for the pooled-state takes. The bridge scans the block's appended `SeqWord`s through `decode_packed` and short-circuits on the first long match, which is the whole cost on short-compare shapes. The verdict never shapes output, because both compare forms are pure functions of the window bytes. The signal correlates on the corpus: dll100's first searching block emits 38 matches of 64 B or more against json's and skewed's zero over 32 MiB, and tiled text arms in block one.

Gates were a byte-identical `dump --all-levels` and `dump --stream --all-levels`, the paranoid suite, and a locked two-binary interleaved A/B against the base build. dll100.best bulk single-thread moved 31 to 33 MiB/s, +6.5%, with the matrix cell at 32 against libzstd-13's 40 for x1.215 from x1.26, and json, skewed and text all read flat at their base speeds. The landed build's dll100 whole-encode instructions read 36.7G to 24.3G per pass, -33.8%, matching the forced form's -33.6%. The gate's own cost on the short-compare shapes is the per-block seq scan alone, invisible at wall level in the A/B.

### The opt rows' strip crossing on the long compare

R95 (2026-11-04) landed the opt family's insert-side share of the same kernel, the piece the falsified whole-finder port left open (see the [matcher negative results](../negative/matchers.md)): a strip parse's first fill crosses its whole adopted strip in one sweep against a freshly filled, shallow tree, and those insert descents re-verify the strip's duplicated regions full length, the R88 windowed form's wall class. The landed form is a split sweep rather than a per-call verdict: `run_once` arms `Finder::update_tree_strip` ahead of the parse loop when `strip_top` names a strip the job adopted and the fill cursor sits below the block, with a window-floor guard proving the split starts where the stock crossing would, and the sweep runs `insert_bt1` monomorphized over `count_from_long`. Frame-continuous parses never arm, so their scalar loop keeps its own code path, and a guard placed per parse instead of per call was the load-bearing choice: the first form, a `long_inserts` branch inside `update_tree`, cost +0.6 to +0.8% Ir on json, text and skewed opt at ST through two predicted instructions per fill call plus the re-rolled inlined bodies.

Gates were the four dump ladders byte-identical against the base (bulk st and mt4, stream at w4 and w8), the suites at debug, release, no-default-features and paranoid, `strip_crossing_split_matches_stock` pinning the split sweep's tree against one stock call, and gungraun encode Ir with opt at json -0.15%, text -0.18%, skewed -0.09% and dll -0.03% and ultra inside +0.063%. On the stock schedule the port reads as engagement without a stock win: dll100 ultra bulk-mt8 keeps the identical traced compare volume, 790,108,528 calls summing 7.77 GiB on both builds, `update_tree_strip` holds 10.8% of perf samples with `count_from_avx512` live at 0.13%, and whole-encode instructions stay at 154 G, because the admission floor's fills average 11 B per call and the mass past the 64 B switch point is small. The buyer is the widened window class, the falsified feed form's 16.34 GiB of insert compares that held its wall at 1.71x, which the widened adoption re-attempts on top of this kernel.

As first landed that reach was narrower than this wording: the arm's window-floor guard over-floored the sweep at `(win_base + block_end) - max_window`, a window-base coordinate mixed into an absolute one, and the seed-rewound cursor every bulk ultra job presents at its first block fails it past the frame's first window — dll100's jobs 8-12 ran those crossings back on the scalar compare, silently, the bytes being identical either way. The R1 follow-up floored the guard at the sweep's own target (`block_start - max_window`, the first search position, held with equality by every seed-rewound cursor), a one-directional relaxation whose instrumented A/B counted exactly six new arm sites on dll100 — the five first blocks above and the stream path's job-one crossing on its stock 8 MiB domain, an LDM-unarmed shape — against an otherwise identical fire set. The dll100 and dll32 opt and ultra emitframes stayed byte-equal at w4 and w8 on both paths, and the locked interleaved A/B, four rounds a side, read the buyer cell dll100 ultra bulk-mt8 at 29-31 MiB/s on the base build against 30-33 with the fix, the stream-mt8 cells flat (the stream arm set moves only at that one job-one crossing), dll32 flat at both levels, and the corpus opt and ultra single-threaded cells, which never arm, flat or faster.

### The compare run's word prime

The R131 lane B decomposition of the real-corpus tree rows put the compare primitive's fixed cost above the descent's own code. Whole-program callgrind on 8 MiB slices of `bench/corpus/textreal.raw` and `jsonreal.raw` at level 13, plus counter builds on the same pass against libzstd 1.6.0's `ZSTD_DUBT_findBestMatch` pair, read the two trees' event counts at parity and their instructions at x1.65:

<!-- prettier-ignore -->
| event (8 MiB textreal, l13) | zstdx | libzstd | |
|---|---|---|---|
| positions filled | 5,801,989 | 5,699,643 | +1.8% |
| `find_best` calls | 2,582,627 | 2,687,820 | -3.9% |
| descent steps | 13,263,448 | 12,690,558 | +4.5% |
| batch-sort steps | 21,793,342 | 19,945,702 | +9.2% |
| compares | 35,102,578 | 32,689,936 | +7.4% |
| compared bytes | 280,592,859 | 260,069,604 | +7.9% |
| mean compare | 8.00 B from a 3.66 B prefix | 7.96 B from 3.54 B | |
| whole-encode Ir | 4,431,369,973 | 2,683,455,273 | +65% |

The split by region then named one site. The compare bodies carried 1.084G Ir, 24.5% of the encode, against libzstd's `ZSTD_count` body at 0.393G and 14.7%: 31 instructions per compare against 11, because the mean compare resolves inside a single word while `count_from`/`count_from_long` paid the two-phase entry arithmetic, `count_run`'s `cap < 8` gate and the asm stub's indirect entry to reach it. The finder body itself read at or under libzstd's per-step cost (its batch sort 0.36G against C's 0.79G), the fill and emit sat at C's, and cache behaviour was neutral: cache-misses 184.6M against 134.8M and dTLB 43.8M against 30.5M at 32 MiB, but IPC 0.78 against 0.69 and the 32 MiB cycle ratio 1.46 tracking the instruction ratio 1.44. So the residue is instruction volume inside a latency-tolerant loop, not a miss or scheduling term, and no event-volume lever exists: the trees walk the same events.

The landed form is `mismatch_in_word`, one word prime at the top of both `count_from` and `count_from_long` under the caller's own `start + 8 <= room` bound. A mismatch resolves there at about 11 Ir and the equal case advances `start` by a word, so the run never re-reads it. This is not the R87 `count_first_word` peel, which sat above a loop that re-read the same word and inverted json.best by +6.21% for exactly that reason; that form's reopening condition stays unspent. Whole-encode Ir fell 4.431G to 3.826G on the 8 MiB textreal slice (-13.7%) and 1.489G to 1.407G on jsonreal (-5.5%), the compare body 1.084G to 0.399G, which is 11.4 instructions per compare, libzstd parity. Perf stat over the full 32 MiB textreal cell read instructions 19.64G to 16.34G (-16.8%) at cycles 25.18G to 23.93G (-5.0%) with miss counts unchanged, one cycle per 2.6 removed instructions: the removed entry instructions were issuing under the walk's loads, which is the conversion rate any further cut in this loop inherits.

The locked position-balanced A/B, six rounds a side, three-iteration solo passes, medians: textreal.best 4580.9 to 4405.6 ms (-3.83%), jsonreal.best 895.1 to 848.8 (-5.17%), with the controls flat, textreal.balanced 583.3 to 582.8 (-0.1%), jsonreal.balanced 177.1 to 174.3 (-1.6%), textreal.opt 5047 to 5042 (-0.1%) and jsonreal.opt 1978 to 1972 (-0.3%), and the per-round ranges disjoint on both landed cells. The matrix cells move jsonreal.best x1.215 to 1.173 and textreal.best x2.078 to 2.023 over four rounds a side at a 250 ms budget. Output is byte-identical by construction and measured: `dump --all-levels` over 42 frames and `dump --stream --all-levels` over 168, `diff -r` empty, and `count_from_prime_matches_the_scalar_reference` pins both forms against `count_from_scalar` for a mismatch planted at every offset at starts on and off the word grid. Suites green at 596 debug, 591 release, 596 paranoid and 324 no-default-features. The remaining per-step codegen is tracked as todograph item `tree-row-descent-codegen`.

### The real-corpus tree rows' per-step decomposition

R131 lane F re-derived the residue the compare prime left, with both trees instrumented at the same sites. Both sides counted the same events in a throwaway counter build (relaxed atomics per event, printed after one pass) and both were attributed by whole-program callgrind (`--dump-instr=yes`, one `prof enc 13 1` pass per binary) on 8 MiB slices of `bench/corpus/textreal.raw` and `jsonreal.raw` at level 13; the libzstd side is 1.6.0 built from the `zstd-sys` 2.2.0 sources at `-O2 -g` behind a five-line `ZSTD_compressCCtx` harness, so both runs are one fresh-context one-shot encode of the same bytes.

<!-- prettier-ignore -->
| event, 8 MiB l13 | textreal zstdx | textreal libzstd | jsonreal zstdx | jsonreal libzstd |
|---|---:|---:|---:|---:|
| descent-loop checks | 15,823,697 | 14,814,445 | 3,444,700 | 3,597,462 |
| `find_best` calls | 2,585,804 | 2,687,879 | 787,249 | 952,668 |
| batch-sort calls (unsorted nodes) | 6,660,419 | 6,530,209 | 2,165,712 | 2,265,042 |
| sort-descent steps | 25,556,446 | 19.95M | 7,104,202 | n/a |
| compares | 35,102,578 | 32,689,442 | 8,576,719 | 8,411,727 |
| compares reaching 64 B | 60,053 (0.17%) | 45,702 (0.14%) | 639,166 (7.45%) | 548,235 (6.52%) |
| compares reaching 128 B | 20,506 | 17,716 | 374,957 | 340,487 |

The loop checks are executions of the loop condition, so one per step plus the terminating check; subtracting the `find_best` calls, one per descent, gives the 13.24M textreal and 2.66M jsonreal descent steps behind the recorded +4.5% and +9.2%. The libzstd sort-descent is the lane B table's 1.6.0 row, the one class the new counters did not stamp.

<!-- prettier-ignore -->
| 8 MiB, l13 | textreal zstdx | textreal libzstd | jsonreal zstdx | jsonreal libzstd |
|---|---:|---:|---:|---:|
| whole encode Ir | 3,793,655,719 | 2,908,786,402 (+30.4%) | 1,392,207,483 | 1,492,611,452 (-6.7%) |
| tree finder (`find_best` plus count) | 3,196,854,470 | 2,395,622,455 (+33.4%) | 1,004,530,704 | 1,177,198,720 (-14.7%) |
| driver plus fill | 479,655,847 | 309,760,635 (+54.8%) | 220,502,714 | 233,325,891 (-5.5%) |
| entropy emit (`encode_sequences`) | 67,167,433 | 77,954,428 | 18,074,191 | n/a |
| output bytes | 2,540,822 | 2,558,802 | 844,214 | 882,647 |

Two facts reframe the open item. First, the real-corpus instruction residue is textreal-only: jsonreal encodes 6.7% fewer instructions than libzstd while emitting 4.4% fewer bytes, so jsonreal.best's x1.30 wall gap is not per-step codegen at all (its finder is 14.7% cheaper than C's), where textreal.best's x2.02 is a real +30.4%. Second, per step the textreal finder is 1.13x and the split inside it lands against the descent bodies: at 45.46M steps against 38.61M, the per-step cost is 70.4 against 62.1 Ir, but the compare is *below* C's at 11.4 against 16.0 Ir per compare, so the excess is the step bodies' non-count volume at 61.6 against 48.6 Ir per step, and inside that the source-attributed lines read 22.5 Ir for a descent step, 14.8 for a sort-descent step and 13.3 for an unsorted-walk step against C's 54.9, 35.5 and 12.1 on the same lines (the `core` inline rows carry a part of both sides' arith, so the line split is indicative and the symbol totals above are the measured ones).

The line split then names the class: across the textreal finder, the Rust-level auxiliary rows read `core::cmp` 188.6M, `ptr::mut_ptr` 178.4M, `ptr::mod` 84.3M, `const_ptr` 51.4M, `iter::range` 47.8M, `option` 19.4M and `hash` 10.8M against C's `mem.h` 79.3M and `bits.h` 55.6M, because C carries one `U32 matchIndex` and addresses `base + matchIndex` while the port carries a packed low-32 slot and rebuilds the absolute position plus the window index on every step. That is the falsified index-domain class, not a new lever; the recorded reopenings (`per-event descent restructurings`, `fused descent asm kernel`, `branch versus select`, `K-way interleaving`, `profile-guided layout`) each died of the same register re-roll or of the walk's miss stream.

The driver's 0.23G is not redundant re-derivation either, and the in-file lines price what it is: `lit_scale`'s four clamped literal lookups 52.4M (1.4% of the encode, the literal-aware lazy margins that are a ratio feature), the `pays_for_offset_lit` store gate 22.0M, the driver's own rep probe 20.2M, the packed-sequence push 14.9M, the ordering and clamp compares 13.1M, the `LazyStep`/`RepProbes`/`LongCompare` dispatch under 2M, and its own loop line 10.9M. Against C's `ZSTD_compressBlock_btlazy2` at 147.0M plus `ZSTD_updateDUBT` at 162.8M, the port's 479.7M driver-plus-fill is +54.8% spread across those items rather than any single term, and the fill half is cheaper than C's.

### The tree descent's distance-domain resolve

The lane F decomposition left the descent bodies' non-count volume as the textreal residue and named the carrier: every step rebuilt the candidate's absolute position from the packed low-32 slot (two u64 wrapping subs) and then its window index (a third), because C addresses `base + matchIndex` off one stored u32. The entry domain also carries the tree's sentinel collisions, the null link as position 0's stored form and `UNSORTED` as position 1's, so any change of the stored form moves bytes at some base; the landed form keeps the store side untouched and moves only the resolve.

The packed slot is the scanning position's truncated low 32 bits, so `d = pos_low - slot` is the candidate's true distance for any window-bounded candidate, which is the chain tables' own resolve domain. `floor < cand < pos` then folds into `d - 1 < span_d - 1` with `span_d = pos - floor`, the window index is `idx - d`, the off-base is `d + 3`, the ring pruning bound `cand <= bt_low` is `d >= ring_half`, and `cand + ml` is rebuilt only on the improving branch. No absolute position is reconstructed in the descent, and the same transformation covers `insert_dubt1` (the batch-sort descent) with `span_d = curr_idx - floor_idx` and `unsort_d = curr - unsort_limit`.

Whole-encode Ir on the lane F slices, one `prof enc 13 1` pass per build: textreal 3,826,458,279 to 3,551,556,134 (-7.18%) and jsonreal 1,407,420,282 to 1,328,219,451 (-5.62%). The finder-attributed total moves 3,238,592,227 to 2,963,581,453 (-8.49%), and the source groups split:

<!-- prettier-ignore -->
| finder group, textreal 8 MiB l13 | base | dist |
|---|---:|---:|
| `dubt.rs` self | 1,746,626,209 | 1,607,392,124 |
| `num/uint_macros.rs` (the `wrapping_sub` chain) | 424,432,410 | 237,288,488 |
| `opt.rs` (the compare primitives) | 496,601,934 | 502,557,866 |
| `ptr/mut_ptr.rs` | 162,561,269 | 196,677,848 |
| `core/cmp.rs` | 139,529,920 | 154,813,687 |
| `ptr/const_ptr.rs`, `ptr/mod.rs` | 122,041,252 | 122,033,796 |
| `iter/range.rs`, `option.rs`, `hash.rs` | 80,142,927 | 80,539,185 |
| total | 3,238,592,227 | 2,963,581,453 |

The removed 187M is the resolve's own wrapping-sub row, and the +34M on `ptr::mut_ptr` and +15M on `core::cmp` are the ring and order arithmetic restated on the lines the removal exposed, so the step bodies now pay one u32 subtract and one compare where they paid three 64-bit subtracts plus two address rebuilds. Events stay pinned: the output is byte-identical on the 42-frame bulk and 168-frame stream ladders, and the call counts read the same 2,053,025 + 476,473 + 56,306 `find_best` calls, 98,878 `count_from` calls, 37,103 `count_from_avx2` calls and bit-identical compare self Ir (2,344,430 and 1,126,861) on both builds.

Locked position-alternating A/B, four rounds a side on one pinned core, `prof enc` at three iterations, medians: textreal.best 13.187 to 12.885 s (-2.29%), jsonreal.best 2.571 to 2.485 s (-3.32%), with textreal.balanced 1.661 to 1.658 (-0.2%), jsonreal.balanced 0.479 to 0.474 (-1.0%), textreal.opt 4.921 to 4.946 (+0.5%) and jsonreal.opt 1.912 to 1.919 (+0.3%) over six rounds a side. Gates were the empty `diff -r` on both ladders, and the suites green at 596 debug, 591 release, 596 paranoid and 324 no-default-features. The finder's remaining textreal lines are the compare primitives 502.6M, `dubt.rs` self 1,607.4M, `ptr::mut_ptr` 196.7M and `core::cmp` 154.8M, tracked as todograph item `tree-row-descent-codegen`.

### The tree descent's entry-domain admission (R132)

The lane H landing left the descent's per-step non-count volume on the two sites that still rebuilt the resolve under the check: `admit` computed the candidate's distance only to test it (`d.wrapping_sub(1) >= span_d.wrapping_sub(1)` in the u64 domain, 159.8M Ir at 8 MiB l13 on textreal) and the `insert_dubt1` sort descent re-derived its span per call from `curr_idx - floor_idx` (40.8M over 4.08M calls) and its prune bound from `curr - unsort_limit`. Both are the entry encoding's job: the stored form is the candidate's absolute position, so the range test and the window index resolve in that same domain and no distance lives across the step. `Admit` now carries the loop-invariant window `[pos_low - (span_d - 1), pos_low)` and tests the raw slot value with one u32 subtract and one compare (`v != 0 && v.wrapping_sub(lo) < span_d - 1`, equal to `1 <= pos_low - v <= span_d - 1` by arithmetic, so the null link's 4 GiB phantom band stays rejected by its stored form alone), the window index is `v - win_base`, and the two prune bounds are window-index compares: `cidx <= idx - ring_half` in the sorted descent and `cidx <= unsort_idx` in the sort descent, which is why `insert_dubt1` takes indices instead of an absolute position.

Whole-encode Ir on the R131 slices, one `prof enc 13 1` pass per build: textreal 3,741,231,717 to 3,586,465,196 (-4.14%) and jsonreal 1,380,238,921 to 1,335,217,737 (-3.26%). Events are pinned: the same 2,053,025 + 476,473 + 56,306 `find_best` calls, the same 98,878 `count_from` calls and the same output bytes, and the per-site lines move:

<!-- prettier-ignore -->
| line, textreal 8 MiB l13 | base | entry domain |
|---|---:|---:|
| admission test (was `d.wrapping_sub(1) >= span_d.wrapping_sub(1)`) | 159,765,735 | 153,576,248 |
| `2 * (self.0 as usize & bt_mask)` (`ring_base`, `own`, batch sort) | 65,133,049 | 37,246,562 |
| `insert_dubt1` loop vertex (`while nb > 0`) | 54,510,876 | 34,181,162 |
| `insert_dubt1` span (was `(curr_idx - floor_idx) as u64` per call) | 40,777,920 | 0 |
| `insert_dubt1` window index (was `curr_idx - d as usize`) | 26,003,692 | 0 |
| batch-sort walk vertex (`while m != PackedPos::NULL`) | 16,449,986 | 6,231,020 |
| improving candidate's end (`pos - d + ml`) | 22,148,520 | 17,081,571 |
| improving candidate's off-base (was `d as u32 + 3`) | 4,259,241 | 12,777,723 |
| `dubt.rs` self `<5,true>` | 1,577,401,192 | 1,348,479,411 |
| `opt.rs` (count primitives) | 411,481,764 | 349,338,265 |
| `dubt.rs` self `<5,true,false>` | 327,376,146 | 299,569,744 |
| `core::num::uint_macros` / `core::cmp` / `ptr::mut_ptr` | 119.7M / 113.3M / 154.0M | 222.8M / 150.0M / 138.1M |
| total | 3,741,231,717 | 3,586,465,196 |

The two core rows rise because the entry-domain subtract and compare are `wrapping_sub` and `<` on raw u32s, which callgrind attributes to the Rust-core lines rather than to the `dubt.rs` statement the distance form sat on; the net is -154.8M Ir over the two rows' +139.8M. The single regression is the improving candidate's off-base: with no distance live it is `idx - cidx` where the distance form read the register it had just computed, +8.5M at 4.26M executions. The finder's remaining textreal lines are the compare primitives 349.3M, `dubt.rs` self 1,348.5M, the entry-domain subtract row 222.8M and the order arithmetic, tracked as todograph item `tree-row-descent-codegen`.

Gates: the 42-cell bulk ladder, the 168-cell stream ladder and the 42-cell bulk-mt4 grid are all `diff -r` empty against the base binary, and the suites are green at 601 debug, 596 release, 601 paranoid and 326 no-default-features. The locked position-alternating A/B on one pinned core, `prof enc` at three iterations (two on dll100), medians over six rounds a side on a quiet host: textreal.best 13.692 to 13.538 s (-1.1%), jsonreal.best 2.634 to 2.615 (-0.8%), textreal.balanced 1.605 to 1.599 (-0.4%), jsonreal.balanced 0.450 to 0.450 (flat), textreal.opt 16.504 to 16.342 (-1.0%), the jsonreal.fastest control 0.131 to 0.129 (-1.2%) and the dll100.best control 6.258 to 6.142 (-1.8%). Two earlier sessions read the same direction but wider: a four-round session read textreal.best -3.35% and jsonreal.best -0.7%, and a five-round session under co-tenant load swung the deep cells +4.6% and +6.0% on both sides of the pair with every light control flat, so the wall claim is the quiet session's -0.8% to -1.1% on the two landed cells at a -4.14%/-3.26% instruction cut, which is the compare prime's one-cycle-per-2.6-removed conversion.

### R32 phase-proof count loop

The 2026-10-25 pass found dll100.best single-thread at minus 10 percent, bulk 31 to 28 MiB/s and stream 32 to 28, at byte-identical output and a flat MT ceiling. A bisect against the v0.2.1 release pinned the first bad commit to the nbSeq emit fix `93c84b22`, and perf stat read the disturbed build at plus 12.9 percent cycles with identical instruction, branch and miss counts, IPC 2.16 to 1.91. The disassembly showed the two builds' `find_best` byte-identical apart from a uniform 0x20 shift: the emit fix grew `FrameCompressor::compress` by 44 bytes and shrank `encode_staged_block` by 18, and the net 0x20 after alignment moved every dubt instantiation, rolling the inlined count loop's 16-byte-aligned head from phase 16 to phase 48 modulo 64 so that the 24-to-27-byte loop straddled a 64-byte I-cache and uop-cache line. This is the same mechanism as the dfast extend chase recorded in the [workflow pitfalls](../pitfalls/workflow/measurement.md), arrived at through an unrelated function's code growth rather than a wrapper.

The fix ports the phase-proof two-copy pattern to the count loop. `count_from` and `count_from_long` now share `count_run`, which carries the R32 entry stub and two identical 27-byte loop copies spaced exactly 32 bytes, `extend_match_aligned`'s form: the stub computes `lea 1f(%rip); mov; and $32; add; jmp *r`, so whichever copy's head sits at a line phase of 31 or less executes. The body is `cmp len,lim; ja out; two 8B loads; add $8,len; cmp; je loop; xor; jmp` with the same early-out register discipline as the extend loop, a byte tail for sub-8 remainders, and the `cap < 8` gate around the asm. The portable body stays as the non-x86_64 path and the differential test's reference, and `count_from_long` keeps its SIMD kernel gate unchanged on top of phase 1's `count_run` call.

The stub cost measured zero on long compares, the one analytical worry because dll's average compare runs 144 bytes: a three-way `prof` A/B at level 13 on dll100 read the fix at 16.1 to 16.3 seconds against the good build's 16.0 to 16.2. Interleaved matrix cells read dll100.best bulk 28 to 31 MiB/s, stream 28 to 31 and the bulk-mt8 best ceiling 28 to 29, with every other dll tier and the json, text and skewed spot cells at parity, and outputs byte-identical at ruz 19589826. Gungraun's 30-row encode suite read zero regressions against the pre-change baseline. Gates were a byte-identical `dump --all-levels` and `dump --stream --all-levels`, the debug, no-default-features, release and paranoid suites, and `count_run_asm_matches_portable`, which plants a mismatch at every byte offset of the first two u64s plus nonzero starts, cap cuts and sub-8 caps.

The transferable lesson extends the pitfall page's: any hot loop of 32 bytes or less is a one-in-four placement lottery per instantiation, and code-size growth in any caller above it re-rolls the dice silently, so a loop that has already lost this lottery once is a candidate for the two-copy stub at the next disturbance rather than after a full bisect.

### PGO attribution of the walk floor

The 2026-11-03 round ran the profile-guided build this tree had never carried, to split the deep-tier walk gap into a layout-and-scheduling share and a volume share. The bench binary came out of one commit three ways: plain release, a `-Cprofile-generate` build trained through `prof enc` on skewed and json at L13 and L19, and a `-Cprofile-use` build over the toolchain `llvm-profdata` merge of the training runs. The plain and PGO binaries emit md5-identical frames on skewed, json and text at l13, on json at l19, and on dll32 at l13 and l17, with equal sizes on dll100 at l13 and l17.

The same session's perf stat decomposition, ours against the zstd CLI at level 13 on one pinned core, fixed the floor's shape first. Skewed reads 16.71G against 9.87G instructions per pass at 1.69x and 22.76G against 13.66G cycles at 1.67x, at IPC parity of 0.73 against 0.72: the machine retires both instruction streams at the same rate, so the cycle ratio tracks the instruction ratio and the walk's memory stalls sit inside both sides. Skewed's branch volume runs 2.09x at 1.13x misses, L1d misses 1.30x at 199M against 153M, and L2 misses 1.34x at 172M against 128M. Json reads 1.50x instructions at IPC 1.64 against 1.27, with branch and L2 misses at parity. The one axis ours dominates is dTLB, at 66K load misses per pass against the CLI's 64M on skewed, the hugepage-backed tables' standing win.

The locked wall A/B held the bench lock over six position-alternating rounds per side. Medians per pass:

| Cell | plain | PGO | zstd CLI | gap recovered |
|---|---:|---:|---:|---:|
| skewed l13 | 4.369 s | 4.211 s | 2.338 s | 7.8% |
| json l13 | 1.153 s | 1.142 s | 0.995 s | 7.0% |
| dll100 l17 | 7.097 s | 7.559 s | 9.771 s | -17.3% |

PGO relaid the code massively and recovered little. `run_block_lazy`, which holds the whole inlined block loop and the fused search, shrank from 63.6 KB to 48.0 KB, a standalone 257-byte `count_from` outline appeared, `fill_to` gained per-instantiation outlines, and the outlined `find_best` copies grew about 6 percent. Per-pass instructions moved -0.5 percent on skewed and +2.6 percent on json at identical output, so the 3.6 percent skewed wall gain is a placement roll inside the documented lottery, and dll100 l17 paid the same lottery at a 6.5 percent regression. A shippable lever needed half the gap before layout earned the lever-class name, and the measured ceiling of the whole class sits below 8 percent on its most favorable cell.

The verdict is volume-class. The walk floor is event volume times per-event codegen, with both sides retiring instructions at parity on the latency-bound shape, and the only reopening condition was the asm-descent class of per-event codegen itself, later built and falsified by the R93-F kernel prototype. The falsification record and the probe recipe are in the [matcher negative results](../negative/matchers.md).

### The per-event lick table against libzstd

The 2026-11-03 R93-D pass read the reopening condition literally and diffed one tree event instruction by instruction: our `DubtFinder<5>::find_best` sorted descent in the release bench binary against `ZSTD_DUBT_findBestMatch.constprop.0` inside the zstd 1.5.7 CLI, both at the non-improving, smaller-arm, first-word-mismatch path. Ours runs 67 instructions per event against C's 41, and the +26 decomposes as follows.

| lick | ours | C | delta |
|---|---|---|---:|
| count entry: R32 phase stub (`lea`/`mov`/`and`/`add`/`jmp *r`) plus the `cap < 8` gate | 7 | room compare and branch, 2 | +5 |
| count exit: mismatch test, branch, `add $-8` fixup | 3 | the 4/2/1 ladder resolves inline | +3 |
| spills and reloads around the count call (candidate spill and reload, `idx`, `win_base`, a match-end register swap, `nb` as a stack decrement) | ~7 | none, the count is inline so there is no allocation boundary | +7 |
| the u32 rebuild (`lea` pos, 32-bit sub, 64-bit sub) plus the span range check's sub before its compare | 4 + 3 | one `cmp windowLow` and branch | +4 |
| the common-prefix pair's spill cycle, two loads plus a store per event | 3 | both live in registers | +3 |
| `best_len` compared out of its stack slot | 1 | register | +1 |
| register shuffles under the 20-plus live values | ~3 | none | +3 |

The count machinery is half the excess, and it is not a lick in the removable sense. The stub is the R32 icache insurance whose removal is falsified at minus 10 percent wall on dll100, and the boundary spills are LLVM's response to `count_run`'s inline asm: an asm block clobbers every allocatable register, so every loop value live across it pays a spill and reload pair that C's plain inline ladder never has. The candidate-rebuild and range-check group is the falsified u32 idx-space class. The remainder, the commons cycle, `best_len` and the shuffles, is register pressure that only fewer live values or a fused kernel can remove, and the four Rust-level restructurings that tried are falsified in the [matcher negative results](../negative/matchers.md): the price arithmetic, the packed-candidate liveness, and two argmax-register forms each rolled json, skewed or text the wrong way at deterministic instruction counts. The improving-candidate path carries one further asymmetry, the `Found` return slot's Option tag test, score load and four stores per accepted candidate against C's single `offBase` load and store, and the register-resident argmax that removes it buys json -1.1 percent Ir at skewed +0.7 percent of pure pressure cost, the same trade every restructure took.

The conclusion closes the door the PGO verdict left ajar. The per-event excess is real but each of its components is either load-bearing for a documented wall property, a falsified index-domain change, or register-allocation slack whose Rust-level removal re-rolls the finder's allocation and loses more than it saves on at least one flagship shape. The remaining form of the lever was a gated asm kernel fusing the count with the ordering byte and child load so the descent carries no allocation boundary at all. The R93-F prototype built that kernel, proved it byte-exact over captured real event streams, and measured its instruction saving as real while per-event cycles stayed within 2.5 percent, so the lever is spent; the falsification with the replay numbers is in the [matcher negative results](../negative/matchers.md).

### The best rows' ladder anomaly: store gate and per-frame tree domain

The 2026-11-24 calibration's ladder anomaly read the best tier 8.5 percent sparser than the balanced tier on jsonreal and 15 percent on json, with two root causes. First, the btlazy2 port's selection accepted the longest DUBT tree candidate unconditionally, libzstd parity, where the chain family gates literal-offset candidates through `pays_for_offset_lit`: json-class frames flooded with five-to-seven-byte matches at far offsets, paying 14.78 offset add-bits per sequence against the balanced row's 4.39. `OptKnobs::pays_gate` arms rows 13-15 with the chain store gate verbatim, consumed at the depth-0 argmax in `block_lazy_segments` — every candidate at one position shares the literal scale, so gating the argmax decides the position — while the row-9 DUBT head, the small-src swap rows and the optimal parser keep the stock acceptance (`pays_gate` false).

Second, the rows' static 4 MiB tree domain over-searched the json class, because the balanced row adapts its search domain per frame: narrow heads (json's 38-39 sampled symbols) keep the chain store with the reach probe's 4 KiB shrink reach, wide heads (jsonreal's and textreal's 66) take the row-storage twin with its 16 MiB domain. `BtDomain` gives the btlazy rows the same per-frame head verdict as `balanced_store`, the same 48-symbol sampled-alphabet bar over the frame head's first 8 KiB (`bt_domain_near`): a `Near` head shrinks the tree ring and search domain to `SHRINK_REACH` (4 KiB, measured optimal for the json class), while the other heads carry the wide-class geometry — a 16 MiB ring and chain reach (bt_log 24, one step under the opt rows' cap and the footprint rows 20-22 already hold) — because jsonreal's 4-16 MiB distance class covers 8 percent of its matched bytes at the balanced twin and text's 839 KiB tile period pins the floor. Dictionary frames never resolve a verdict and keep the Far row; MT jobs carry the frame's resolved class (`set_bt_domain`, never a strip-keyed resolve of their own — see the follow-up below).

The sweep reads json l13 5,361,624 to 4,635,399 bytes (-13.5 percent), jsonreal l13 3,067,899 to 2,749,269 (-10.4, now 2.8 percent denser than its l9 cell at 2,828,338), skewed l13 18,190,086 to 16,786,739 (-7.7), textreal l13 10,032,413 to 9,746,816 (-2.8), text +81 bytes, random and zeros unchanged, and every l9 cell byte-identical. The const geometry grid gained the `BtDomain` axis: `VARIANTS` doubles from 10 to 20 and the pinned collision count doubles exactly, `LADDER_ROW_COLLISIONS` 4148 to 8296, because the axis doubles the grid without touching row-strategy geometry — the Near substitution rewrites only `Strategy::BtLazy` knobs and `chain_reach`, so every base collision appears once per domain copy. The enc-st A/B against the stock rows corrects this round's earlier wall-neutral attribution of the domain change: the widened Far ring is itself a wall cost, jsonreal.best reading 49 to 37 MiB/s (-24 percent, x0.919 to x1.224 against the same-session libzstd) traded for the ratio above, while the near verdict reads json.best 27 to 78 MiB/s (+190 percent) and the two-shape aggregate 31 percent faster. The trade is accepted at the best tier, where density is the product, and the open lever — a per-frame ring-width verdict for the Far class, the `BtDomain` family's own shape — is tracked as todo 43, later closed through `BtDomain::Dense` (the ring-width verdict, recorded in the todo deleted-numbers table). The debug, no-default-features, release and paranoid suites are green.

The follow-up round closed two defects the landing shipped with. The first was the verdict's resolution site: the ST paths resolved at the first matching entry over the window head, but every MT job resolved at its own first matching entry over the window the job adopts — whose head is the job's strip, not the frame's. A job whose 8 KiB strip tail samples narrow flipped itself to the 4 KiB domain, and the flip also disarmed LDM (a shrunk frame abandons the far domain), so the job lost its whole [4K, 16M) class. The open stream grid made it structural: jsonreal's growing-grid jobs cut at 8 MiB, and the second job's strip tail (the frame's bytes around 8 MiB) samples 46 distinct symbols, below the 48 bar, while the frame head reads 63. jsonreal.best.stream-mt read 3,910,629 bytes against the bulk-mt class at 2,749,273, a 27.35 percent regression from the store-gate commit, with every other best-row cell already at its target; forcing every job to the frame head's class read 2,754,923 at both ring widths, isolating the strip-keyed resolve as the whole delta. The jobs now carry the frame's resolved class through `set_bt_domain`, threaded from the bulk dispatch's head sample and the stream core's own frame-head resolve exactly like the balanced row's `bal_head` (c9605c7a's pattern), and the ST paths keep the first-matching-entry resolve — the btlazy rows run no pre-split, so the ST entry's first block and the caller's head sample are the same 128 KiB span. The pinned lattice follows the class: `strip_for_choice` maps a near frame to the default row's strip (the strip still carries the LDM's within-job history, and the near-class MT bytes stay on their pins) while the dense class below re-keys both the strip and the pinned `btlazy_job_size` grid. The regression pin is `mt_job_bt_domain_pin_spares_the_far_class` (a strip-keyed control loses a 6 MiB twin the pinned frame keeps), with the class scan and geometry pins beside it in the matcher tests.

The second defect was the Far ring's cost on the binary class, the open lever todo 43 named but mispriced: the 16 MiB ring on the concatenated-ELF head multiplies the DUBT compare volume ~27x over the stock domain for +1.25 percent density. dll100.best collapsed to 0.6 MiB/s bulk single-thread (171 s per 100 MiB iteration, 28 GiB of compares at the traced parse) against the R111 release's 27 MiB/s at x1.13, in every mode; forcing the ring back to the stock W22 with the store gate kept restored 32-33 MiB/s at 19,565,858 bytes against the wide ring's 19,321,629 — the same +1.3 percent the release-pass ledger had already measured, at 27x the wall. `BtDomain` gained the third class `Dense`: a wide head whose sampled block carries long-prefix twins at a density that makes the wide ring's compare volume the parse's own wall keeps the stock ladder domain — the v0.7.1 ring and reach, bt_log 22 at 4 MiB. The scan is a pure function of the frame head (`bt_domain_dense`): an 8-byte-key latest-wins table over the first 128 KiB, one sample per 64 bytes, counting hits whose forward common length reaches 512 bytes, `Dense` at 1/128 of the samples. The bar separates every measured class with an order of margin on both sides: dll100 and dll32 read 1.9 percent of samples, jsonreal 0.24, textreal, text and every narrow head 0, zeros 99.7 (the alphabet bar takes Near first). The const grid's `VARIANTS` grows to 30 and the collision count triples exactly, 8296 to 12444.

The gates: the 120-cell core-five sweep is byte-identical to the pre-fix build at geo-mean +9.51 percent, the real-axis sweep moves exactly one cell (jsonreal.best.stream-mt 3,910,629 to 2,754,919, +13.51 percent against libzstd's 3,127,129), the bulk `dump --all-levels` ladder is byte-identical, and the stream ladder differs in exactly that one file. dll100's best cells return to the R111 class in every mode — bulk-st 32-33 MiB/s, open stream-st 32, bulk-mt8 and stream-mt8 about 49-52 against the R111 recording of 27/28/55/52 — at 19,565,858 bulk bytes (the +1.25 percent the wide ring bought is returned), with the mt job grid back at the pinned 16 MiB jobs of the stock strip and the traced compare volume back at the 4.5 GiB class. The near verdict's speed wins hold and are worth the record: json.best bulk-st reads 74-77 MiB/s at x0.472 against R111's x1.41 (the +190 percent already noted), and skewed.best — a 16-symbol head, uniformly near — reads 544-569 MiB/s at x0.021 against R111's x1.53, about a 25-70x win from the same 4 KiB domain, with its bytes byte-identical at 16,786,739. json.best stream-mt8 reads 335 MiB/s at x0.152 on the same-session matrix. The jsonreal open-versus-bulk residue (+5,650 bytes on 2.75 MB) is the sanctioned unknown-length window clamp plus the growing-grid job split, the json class's own +5 bytes; the balanced row's open stream-mt gap on jsonreal (+4.1 percent over its own bulk-mt) is the un-ported stream-side storage substitution, a separate open item recorded in [mt-stream](mt-stream.md), untouched here.

## Optimal parser

The opt tier is a full port of libzstd's `zstd_opt.c`. Match collection uses a lazily filled binary tree through `insertBt1` and `insertBtAndGetAllMatches` with epoch-tagged absolute positions, and the parse runs a forward dynamic program over stretches with fixed-point fractional bit prices at a scale of 256, using highbit plus linear interpolation to approximate `-log2(p)`. Cross-block frequency adaptation uses `rescaleFreqs` decay plus `updateStats`, btultra rechecks each match plus one literal, and two-pass first-block statistics seed the frame, with the epoch bump invalidating the pass-1 tree.

Three correctness details are load-bearing. `ZSTD_count` returns a pointer difference, so continuing a count must replace the stored count. Rep history is updated once per series by the path traversal, and per-sequence updates on the emission side are the decoder-equivalent alternative, but one must be chosen. Tree-insertion counting is capped at 4096 inside the DP window, because regions skipped by the parser would otherwise be recounted from stale heads, which cost text 45 to 313 MiB/s.

Results at landing: json Opt ratio 7.57 overtakes zstd-16's 7.28, json Ultra 7.52 against zstd-19's 7.49 with a same-window 1 MiB comparison at 7.53, and text Opt 271.5 against 272.0. Speed was json Opt about zstd-16 and text Opt 313 against about 440 MiB/s.

### Windows, rings and footprint

Windows widened from W20 to W22 and W23 on 2026-09-12. Best takes libzstd's L16 row at W22, H22 and C22, while Opt and Ultra take the L17-L19 rows minus the ring slack at W23, H22 and C23, with Ultra's hash3 staying at 2^17. On dll100, Best moved 37.06 to 21.57 MB (-41.8%, 8.5% denser than zstd-12, 2% faster), Opt 36.93 to 20.91 MB (-43.4%, 4.0% denser than zstd-16, 16% faster) and Ultra 35.60 to 20.03 MB (-43.7%, 7.7% sparser than zstd-19, 1% faster).

On near-repeat corpora the reach pays for nothing. Json solo Opt moved 3.77 to 7.44 seconds (-50%) for -0.02% size, Ultra cost 43% for +0.28% size, and Best cost 29% for +1.23% size. The far-candidate offCode handicap penalizes exactly json's 1-2 MiB tile repeats, and the tier's json margins against libzstd stayed +11%, +5% and 0%. The price model needed no change because `match_price` is an exact port of `ZSTD_getMatchPrice` including the `offCode >= 20` handicap, so libzstd's own L16 and L19 wide-window semantics apply. A 32 MiB corpus sweep left text, skewed, random and zeros near-identical. The one real casualty was json.ultra.bulk-mt at 4.50 to 4.61 MB, from per-job `opt_state` resets over 8 MiB strips, described in [mt-stream](mt-stream.md). Opt at W22 collapses the tier into Best on dll at 21.43 against 21.57 MB because the 2-4 MiB reach is Opt's product. Ultra at C24 is byte-identical to C23 on dll because ring slots beyond the window floor can never resolve, so libzstd's L19 C24 slack is dead weight. Footprints are 96 MiB for Best and Opt and 160 MiB for Ultra per encoder, times MT workers, and `alloc_zeroed` keeps gated and small-input paths untouched at a 4 KiB ultra call of 0.15 ms. A 1 MiB random ultra call pays the first-block parse over sparser tables at 41 to 58 ms.

The Opt ring shrank from C23 to C22 while the window stayed W23, as the speed half of the probe above. Json solo moved 7.52 to 6.05 seconds per iteration (-19.6%), skewed 20.2 to 15.8 (-22%), text 440 to 457 MiB/s (+4%), and dll100 cost 10% time for +0.16% size at 20.909 to 20.942 MB, still 3.9% denser than zstd-16. The 32 MiB sweep read json.opt -0.04% denser because the offCode handicap already priced those far candidates wrong, text and skewed within 0.02%, and the geo-mean over 120 cells at +9.02%, with the worst cell still the pre-existing text.balanced.bulk-mt at -2.79%. Ultra at C22 measured -18.6% on json for +0.22% on dll and was not taken because Ultra is the density flagship, recorded in the [matcher negative results](../negative/matchers.md). Footprint moved 160 to 96 MiB.

### Fill-lag clamp

Instrumented event counters against instrumented C, with `zstd_opt.c` temporarily built with matching counters, decomposed the opt row exactly. On json 4 MiB the two sides' events are identical to the last digit: 2,183,659 fills, 33,867,570 fill walk steps, 1,930,043 searches, 4,191,082 DP positions, 9,939 series and 136,500 emissions. The DP fixed costs of price updates, rep loop, emit and per-block resets are at parity, and json's whole x1.3 gap is per-event codegen.

On text the search events are identical but the fill diverges 45 times. `next_update = match_end - 8` wrote the last improving candidate's end, which on block-tiled data sits exactly one 128 KiB block back, so every block's first search re-indexed the entire previous block through the tree. That was 17.4M inserts, 52% of the file, 397M count bytes against C's 46M, fill at 60.7% of cycles and `ins_cnt_bytes` at 8.6 times C. C never pays this because `ZSTD_buildSeqStore` carries a limited-update clamp after a very long match: when `curr > nextToUpdate + 384`, it sets `nextToUpdate = curr - min(192, lag - 384)`. The port had silently dropped it.

The clamp now runs in `opt::run_block` at the real parse's end, so it applies at the next block's start. It has three gates, each backed by a falsified ungated form. It runs only on the alphabet-gated population, because the unconditional form kept -0.65% of dll100's size when a far class is in play. It never runs on job or dictionary strip parses, because job-restart parses measurably use the lagged candidates and stream-MT text cells regressed by 15-16 bytes. It never runs on the ultra seeding parse, whose cursor is reset right after and which C's `initStats_ultra` also bypasses. Output is byte-identical everywhere across the 120-cell ratio sweep, full-ladder dump and dll100, dll32 and dll16 single-thread and MT emits. Text solo moved l17 0.249 to 0.145 seconds per iteration (x1.72 interleaved) and l19 0.299 to 0.185 (x1.62). Matrix text.opt moved x1.4 to x0.622 at 733 against 456 MiB/s, 1.6x ahead of libzstd-17 with the known -0.33% density residue, and text.ultra reads x0.706 at 383 against 270, with json, dll and skewed untouched.

Attribution notes for the record: the lag histogram separates the shapes only coarsely, with text at 131 of 135 blocks in the 16K-128K lag band and dll100 at 319 of 800 in the same bucket, so no threshold splits them and the LDM-arming identity is the discriminator that works. The clamp placed at `run_once`'s tail cost json -3% wall from layout lottery, while placed in `run_block` after the real parse it is layout-neutral.

### u32 tree entries

The u64 tables put a 96 MiB working set behind every opt job, 32 MiB of H22 heads plus 64 MiB of C22 ring, with ultra at 160 MiB, the same memory-latency-bound class the Best tier's u32 conversion halved. Opt entries are now `(position + origin + 1) mod 2^32` on per-state monotone coordinates. `opt_origin` advances past every position the state has written at each invalidation point, the per-frame and per-job reset adds `last_pos + 1`, and ultra's frame-start pass-1 adds `block_end + 1`. This replaces the u64 form's 16-bit epoch with O(1) invalidation and no clears. A stale entry rebuilds as `cand = q - advance < 0` and dies below the window floor, while live entries rebuild exactly because the true distance sits far below 2^32. Output is independent of the origin value, so worker scheduling cannot leak through.

A 1-bit parity tag was tried first and falsified. The MT job path resets each pooled state twice through `take_slice_state` and `run_job_with`, which is invisible to a monotone epoch but neutralizes a two-period tag, reviving the previous job's entries wherever adjacent jobs' windows overlap, costing dll32 l16 mt4 332 bytes, recorded in the [MT negative results](../negative/mt-stream.md). Past 4 GiB of cumulative positions on one pooled state, the wrapped advance can resurface an old entry as a byte-verify-arbitrated phantom, the same class the u32 chain and fast tables carry. Footprint halves to 48 MiB for Opt and 80.5 MiB for Ultra, times MT workers. Output is byte-identical across the full-ladder dump of 30 files, the 120-cell ratio sweep, and dll100, dll32 and dll16 emitframes at l16-19 in mt4, st and mt8 modes. Fill rates and walls are in [mt-stream](mt-stream.md).

### Far-class floor widening

The dll100 opt and ultra density gap to `zstd -19 --long=26` was mis-attributed. C's printed geometry at that setting is `wlog=26,clog=24,hlog=22,slog=7,mml=3`, and the tree ring is cLog minus one, 2^23 positions or a 64 MiB `chainTable`, exactly our bt_log 23. `adjustCParams` never grows chainLog to a forced windowLog, so the assumed 128 MiB tree does not exist. What C has and we lacked is a descent lower bound of `windowLow`, the windowLog at 64 MiB: candidates between the ring's btLow and the window are priced as the head-named terminal step of each descent branch, with link threading breaking at btLow after pricing exactly our `ca <= bt_low` break, and repcode probes are windowLow-bounded too. Our `chain_reach` floor rejected everything beyond the 4 or 8 MiB domain.

`start_matching_opt` now lifts `max_window` to the declared window on frames whose LDM stayed armed, meaning `ldm.is_some()` at parse time after both the size and alphabet gates, so json, text and skewed keep the stock domain and their bytes. Ring, fill floor, strips and the LDM retain filter stay keyed to the stock domain, and MT jobs stay inert because their per-job `win_base` binds the floor. Results on dll100 bulk single-thread: l16 18,717,890 to 17,376,701 (-7.2%), l17 18,590,731 to 17,361,153 (-6.6%), l18 17,821,924 to 16,615,155 (-6.8%) and l19 17,790,351 to 16,587,043 (-6.8%), with l19 1.4% denser than `zstd -19 --long=26` at 16,821,475 and l17 4.5% denser than `-17` at 18,182,360. Dll32 moved -0.8% to -1.3% and bulk mt4 -0.07% to -0.13% because jobs are window-bound. Speed moved dll100 solo l17 13.4 to 13.0 seconds and l19 13.5 to 12.9, because longer matches shrink the DP. Gates were a 30-file full-ladder dump byte-identical, a 120-cell sweep identical, green debug, release and no-default-features tests, run-to-run deterministic dll100 and dll32 mt4 and mt8 emitframes, and frames roundtripping through the libzstd CLI.

### optLdm

Rows 16-19 take the far class through a port of libzstd's optLdm. The frame window widens to W26, C's `--long` shape, while the tree keeps its stock search domain through `chain_reach` at W22 and W23. The split pass's beyond-domain candidates are retained by `retain(offset > reach)` and feed both match-collection sites through a one-active-span cursor modeled on `ZSTD_optLdm_t`: a position inside a span is offered the remaining length, and positions ascend so one cursor serves the DP and the outer loop. `LdmSeq` carries the generate-measured span length for this, while the chain consumer keeps its live re-derivation. Ultra's seed parse consumes the same sequences with absolute positions, so job-boundary seeds are naturally unreachable.

The arming and gating population widens accordingly. The alphabet gate applies to opt and btlazy rows at every window, so a json above 32 MiB does not pay the split pass for nothing. Skipped blocks fill for the non-chain rows. The MT job strip is the tree domain through `stream_overlap_for`, because a full-window job floor would starve parallelism for reach the per-job restart loses anyway. `reach_probe_eligible` stays chain-only because row 16's W22 domain equals `KEEP_REACH`. Results: dll100 bulk single-thread moved opt 20,941,888 to 18,780,148 (-10.3%) and ultra 20,029,304 to 17,932,355 (-10.5%, flipping ultra from 0.8% sparser to 9.8% denser than zstd-19). Dll32 single-thread moved -14.9% and -15.0%, and bulk MT gained only the strip plus own-span class with opt mt4 at -3.3% and dll32 MT frozen at the Job bar. Speed stayed neutral on dll100, dll32 and json.opt because the alphabet gate holds the far-less shapes. `zstd -19 --long=26` still makes 16,821,475 bytes, about 6% ahead of us there. The 120-cell sweep is byte-identical, and l16 and l19 dumps differ only in the window descriptor byte.

### dll100 decomposition and the compare verdict

The tier's dll100 single-thread residue is decomposed on the [dll gap page](../bench/enc-dll-gap.md): at l17 and l19 the DP driver and the entropy side sit at parity or ahead of libzstd, the excess lives in the tree search and fill as the far-class density's own event volume, and the compare lump was measured at under one percent of the encode. The btlazy parse's `LongCompare` SIMD verdict was ported onto the opt family and falsified with instruction counts, the record in the [matcher negative results](../negative/matchers.md): the DP's descents start at common-prefix offsets, so the count mass stays under the kernel's switch point and the opt rows keep the scalar compare.

### Price-table mirrors

The DP's price lookups used to recompute `WEIGHT(freq)` on every call: each literal fix prices two literal-length codes through `ll_inc_price`, and each match variant prices an offset and a match-length code, at three to five instructions of log-and-shift arithmetic per lookup. `OptState` now carries four flat price mirrors in the shape of mzstd's `PriceTables`, rebuilt whole on every rescale and maintained entry-wise in `update_stats`, which touches four symbols per emitted sequence. `lit_weight` holds the literal weights and the price clamp stays at lookup because the base price moves per series, while `ll_price`, `ml_price` and `off_price` hold each code's extra-bit cost minus its weight with the match surcharge and the non-ultra long-offset handicap folded in. A lookup is one masked read plus the base price. Each table is a power of two past the widest code its index function returns, so the mask is a no-op in range that kills the bounds check.

Entry arithmetic wraps like C's u32 where a code with no extra bits carries a nonzero weight, and the base-price add at lookup wraps the entry back to the true price, which stays representable because the base is the weight of a sum at or above every frequency. The identity between mirrors and the scalar C form is pinned by `price_mirrors_match_scalar_formulas` across rescales, emitted sequences and both `ULTRA` instantiations, including the handicap band at offCode 20 and above.

The bulk rebuild takes weights through the f32 bit pattern: for `stat + 1 < 2^24` the conversion is exact, the exponent field reads `highbit32(stat + 1) + 127` and the top mantissa bits carry the fraction, so `bits >> 23` and `bits >> 15` give the whole-bit and fractional weights up to a constant in a loop with no integer log, which the compiler vectorizes. A `seen` guard redoes any table holding a statistic of 2^24 or above with the wrapping integer form, matching what the scalar path does there.

Gungraun encode Ir against main at 1 MiB: opt moved json -4.12%, text -4.33%, skewed -3.93% and dll -4.30%, ultra json -9.84%, text -16.99%, skewed -7.17% and dll -10.86%. Ultra takes twice opt's cut because `frac_weight` costs more per scalar lookup than `bit_weight`. Random and zeros moved +0.17% and +0.67% on million-instruction cells where the DP never runs and the per-block rebuild is the whole cost. The full-ladder dump and `dump --stream --all-levels` are byte-identical, and the paranoid and workspace suites are green.

### Head-cell prefetch at ip+4

Every opt search's first table access is the head cell at `hash_main(idx)`, a load off the window-sized tables that the head-load hoist already proved gates the walk's issue. The finder now hints the head cells of `idx + 4` at both per-position sites, `insert_bt1` and `get_all_matches`, in mzstd's `prefetch_ahead` shape: the parse and the fill advance almost position by position, the bytes at `idx + 4` are cached on the sequential input stream, so the next-next hash is cheap to compute here and its cell load hides behind this position's own walk. The mls-3 rows hint the 3-byte table's cell too, and the hint is dropped at the block tail where the lookahead's hash bytes end past the block.

The site is outside the falsified prefetch classes. The DUBT descent prefetch chased a dependent walk's children, loads speculation already issues, and the chain fills' head slots are independent per-iteration loads the load queue already overlaps. Here the search at `idx + 4` is conditionally reached only after the DP stretch at `idx` resolves, so no speculation can issue its head load early, while the address is computable immediately from cached input bytes.

Output is byte-identical across the full-ladder dump and `dump --stream --all-levels`, and the paranoid and workspace suites are green. The instruction bill against the price-mirror state, gungraun encode Ir at 1 MiB: opt json +0.74%, text +1.97%, skewed +2.46% and dll +2.39%, ultra json -0.59%, text +0.80%, skewed +1.01% and dll +0.98%, the roughly ten instructions of hash plus hint per searched and filled position. Skewed reads the highest ratio because its dense short matches make per-position work smallest. Gungraun's cache model cannot score the latency the hint overlaps, so the verdict came from a locked, order-swapped interleaved wall A/B of the two builds. On dll100 at level 17 the median round reads 23.2 s against 20.5 s with the hint, 11.6% faster, and at level 19 it reads 35.8 s against 33.9 s, 5.3% faster, while json reads flat at both levels, 14.0 s and 30.6 s against 30.3 s. Both sites stay.

### The opt fill budget

Rows 16-17 thread the tree fill one compare below the search depth: `fill_knobs` in `params.rs` builds the row's `OptKnobs` with `insert_log = search_log - 1`, 16 compares at row 17 where the search walks 32, against `zstd_opt.c`, which budgets both descents at searchLog. The fill threads exactly the positions the parser itself never searches — price-skip gaps, emission advances, jump interiors — and their threading depth is density the tier spends nowhere else. Event probes put the pool at row 17: json runs 18.1M fill inserts to 268M fill walk steps against 14.8M searches to 203M search steps, with 28% of the fill steps past a 16-compare budget, and dll100 runs 28.9M inserts to 239M fill steps against 209M search steps with 10% past the budget. The cut pays at both sides: the fill walks shorten 35% on json and 16% on dll100, and the searches shorten a further 19% and 10% through the shallower tree — json searches 164.1M steps where it searched 202.8M — with the DP itself untouched (stretch iterations within 0.004%). The candidate set shrinks with it (json saves fall 13.4%), which is the size cost.

Walls, locked and order-swapped medians: json 17 bulk ST 9.11 to 7.76 s per two passes, -14.8%; dll100 17 ST 6.78 to 6.34 s, -6.5%; text 17 ST 0.729 to 0.698 s, -4.2%; json 17 bulk-mt8 1978 to 1615 ms, -18.3%, the strip crossing walking the same cut; dll100 17 bulk-mt8 2151 to 1975 ms, -8.2%. Sizes: json.opt +0.119 to +0.126% across its four mode cells, text.opt +0.341 to +0.342%, dll100 17 +0.25% and dll32 +0.09%, skewed.opt byte-identical at every mode, inside the +0.5% bar. The json 16 cell moves denser, -3.24%: sufficient_len 48 turns its mid-length matches into jump triggers, the shallower tree finds fewer of them, and the DP prices past the premature jumps — the same class as the mid targetLength falsification in [negative](../negative/matchers.md). The knee measured one compare deeper: `insert_log - 2` reads text 17 +1.70% and dll100 17 +0.95%, outside the bar, so the one-compare cut is the landed point.

The scope holds everywhere the tier does not need the depth. The ultra rows keep C's budget (their fills carry 6% of the walk volume at parity density, and every ultra cell reads 0.000%), and the small-source and dictionary rows keep C's geometry through their own row definitions, so the ladder's small-payload and dict tiers are untouched. The dump ladder's diff scope at the landed knob reads json.raw.l17 and text.raw.l17 differing in bulk and in every stream form with every other file byte-identical — skewed.l17 included, whose walks average 6 compares and never reach the budget. Gungraun's 1 MiB slices, where the full rows still engage, read the cut deterministically: opt json -15.59% Ir, text -4.66% and dll -2.35%, with skewed, random, zeros and every ultra cell unchanged to the single instruction — the rows above the tier and the tier's own shallow-walk shapes pay nothing. The 120-cell sweep is green and the four zstdx suites pass.

### The walk against libzstd, condition by condition

The R1 event-volume hunt audited every break, budget, cap and early-out in `ZSTD_insertBtAndGetAllMatches`, `ZSTD_insertBt1` and the DP loop against the port. Verdict: no C condition is missing. The search budget (bt compare count 32 at row 17), the matchLength-lumped budget carries, the candidate save rules with the sufficient_len inner break, the `ml > prev` same-side closure of the smaller and larger walks, the `matchLength < minMatch` head skip, the rep probes, the block-end save guard, the DP's stretch traversal, price writes and jump triggers all exist in the port at parity; the port's additions are the MT rep-invalidation gate (`rep_gated`), the 4096-insertion window cap, the admission strides and the prefetch above, and the fill budget on rows 16-17. Three candidate cuts came out of the audit falsified or dead, with the data in [negative](../negative/matchers.md): the port's unconditional outer block-end break in the search walk (0 hits in every probe cell), the sufficient_len descent-tail cut (a pool of 0.04% of steps on dll100 and none elsewhere), and branch-and-bound over the price table (structurally impossible: the walk writes unconditional MAX_PRICE slots, the immediate-encoding jump triggers on length alone, and a position's longest match is knowable only by the walk that the bound would have to skip).

### Tree-walk per-compare diet

The per-compare fixed overhead of the two opt walks was the tier's largest codegen lump (the search descent holds 45-84% of cycles; `resolve` alone up to 9.3% of the symbol on skewed). Three cuts landed, all output-byte-identical and hunk-bisected with gungraun Ir because this tier is placement-sensitive.

The search walk hoists the scan position's stored form out of the per-step resolve (`resolve_q`, the caller passes `pack(pos).0` computed once per call), so each step's admission drops two adds. The stronger form — driving the walk on the raw link slot with the fused admission `dist - 1 < reach`, the chain-row form from `tables::chain_search` — was built on both walks and falsified by placement: the u32 and u64 dist forms both cost json ultra +2.5% Ir while rewriting the descent's register allocation, and the insert walk's weaker `resolve_q`-only hoist still regressed every opt-row shape (+0.1 to +0.4% Ir). Only the search walk's hoist converts: json ultra -1.23%, text -0.09%, skewed -0.07%, dll -0.08%; opt json -0.53%, text -0.24%, dll -0.02%. EMPTY keeps its explicit test on opt rows because the origin can wrap arbitrarily, so the sentinel cannot die on the admission arithmetic there, unlike the chain rows.

Both walks then took the dubt.rs raw-pointer discipline, the tier's last checked-indexing walk: bt and win bases pinned as pointer locals, ring slots masked by construction and debug-pinned at each raw site, the ordering byte reads unchecked behind the equal-tail break, the match store through a raw cursor under the strictly-increasing best_len ladder, and the child-link address computed before the count so it is ready under the compare's latency (libzstd computes `nextPtr` before `ZSTD_count`; the checked form paid the ring arithmetic after it). Gungraun Ir against the hoist state: ultra json -2.24%, text -2.83%, skewed -4.09%, dll -3.30%; opt json -4.07%, text -4.07%, skewed -3.52%, dll -3.64%.

The count kernel's switch-point dispatch dropped its OnceLock fast path (two branches plus the relaxed load per call) for a plain AtomicUsize function-pointer cell read with one relaxed load and filled by the same cold selector on first use, halving the cost of the long-compare walks' rare 64 B-crossing compares. Ir is noise-level everywhere on the corpus (the gate is only reached by compares still running at 64 B).

Gates per commit: full-ladder bulk and stream dumps byte-identical against main, the paranoid suite green, and the negative results (the fused-admission form, the insert-side hoist) recorded here rather than in [negative](../negative/matchers.md) because they are placement refusals of otherwise-sound arithmetic.
### The DP core diet

The DP parse loop is the second-biggest l19 lump after the tree search (profiled at 21.2% of json cycles, 41.8% of text and 12.1% of skewed), and five per-position overheads landed as five commits, each byte-identical by construction and gated per commit on the full-ladder bulk and streaming dumps plus the paranoid suite. The per-commit gungraun Ir against main at the ultra tier, cumulative:

| commit | json | text | skewed | dll |
|---|---|---|---|---|
| hoist the match-invariant price terms out of the mlen scans | -4.01% | -6.75% | -2.00% | -3.67% |
| write only the live fields of DP variant entries | -4.04% | -6.80% | -2.07% | -3.74% |
| strip the bounds checks from the DP core | -3.97% | -8.02% | -0.98% | -3.95% |
| run the literal-fix sums in u32 wrapping arithmetic | -4.21% | -8.31% | -1.11% | -4.23% |
| rotate the repcode history in new_rep directly | -4.57% | -8.97% | -1.11% | -4.90% |

The hoist split `match_price` into an offset half (`off_base.ilog2()`, the offset-code mirror read, the offset and ML base prices — all invariant across one match's length variants) and a length half, so the variant loops pay the offset half once per match instead of once per enumerated mlen, and the ll-0 price left the per-position block as a series invariant. The split sums bit for bit because the adds wrap mod 2^32. The entry slim writes the four live fields instead of a 28-byte struct whose `rep: [1, 4, 8]` placeholder is dead: a `litlen == 0` entry's rep is rewritten by the match-end history step at its own iteration, before any rep consumer, and nothing downstream reads the rep a shortest-path store copies. The unchecked pass carries the proofs as debug pins (scratch geometry, `cur + longest < OPT_NUM` from the jump guards, the literal reads at or below the block's last byte); it cost +1.1% Ir on skewed relative to its predecessor — a placement effect, the numbers only ever validated hunk by hunk — and still nets the row ahead of main. The u32 pass folds `ll_inc_price`'s sign at i32 compares (every total lives inside (-2^31, 2^31); bitcost prices below 2^16, the MAX_PRICE marker at 2^30 the largest term), keeping the fix block's sums in one register width. The `new_rep` pass replaced the decoder's select-chain `do_offset_history` with the encoder's plain three-branch rotation, saturating the rep0-minus-1 case.

Wall l19 serial medians (x, interleaved A/B against libzstd, `--parallel 1`): json 1.037 to 0.998 and text 0.603 to 0.580, both at the Ir-derived expectation once the DP's cycle share is applied (text's 41.8% share converts a 9% Ir cut to 4% wall); skewed 0.920 to 0.931 is inside the per-pass noise of ±0.02, consistent with its 12.1% DP share, and the l18 cells read flat to slightly better on all three shapes. The ratio sweep is unchanged by the byte-identity.

### The SIMD price set

Three commits took the DP's dominant loop — the ultra variant scan, the per-candidate mlen sweep that re-priced every enumerated length — from a scalar descending walk to an AVX-2 8-lane price set. The scan is order-independent (no early break; each mlen reads and writes its own cell), which is what licenses the vector form: the descending lane order collapses to one per-lane rule (compare against the pre-scan cell at or below `last_pos`, against the gap fill's MAX_PRICE beyond it; the longest lane of a candidate that extends `last_pos` writes unconditionally, since wrapped prices can lose that comparison), and the kernel re-derives that state gap-fill-first, then compares ascending. Every lane price is the scalar form's own wrapping sum (`c_base + the per-length ML mirror`), so the lane/compare/write triads match bit for bit. The SoA split moved the running price out of the DP entry struct into a parallel u32 array so a lane run over consecutive lengths loads one contiguous stream; the per-length ML mirror projected the existing per-code mirror over length bands (maintained at every mirror write, with the predef form swapped in under predef) so lanes read one cell each instead of re-running the ML code conversion.

The kernel resolves once per block (never per node, matching the count kernel's OnceLock diet), expands inside one `#[target_feature(enable = "avx2")]` fn so the intrinsics stay inlined, and keeps a scalar twin for the no-AVX-2 fallback; non-ultra rows never reach it (their early abort is order-dependent). The dispatch follows the ldm.rs pattern (`simd::allows` clamp plus `is_x86_feature_detected`). A randomized equivalence test runs both kernels against the descending scan over stale prices spanning the whole u32 range — wrapped lane prices that lose the MAX_PRICE comparison included — plus carried `last_pos` across positions so gap fills interleave; the bytes are pinned per commit by the full-ladder bulk and streaming dumps plus the paranoid suite, byte-identical against main.

Gungraun Ir against main (ultra tier): json -8.27%, text -17.79%, skewed -0.15%, dll -5.75%; the opt tier reads -2.4% to -3.2% on the parse-heavy shapes off the same mirrors. Text's mirror-read mass — the tree there finds long matches, so one position's candidate sweep covers hundreds of lengths — converts the same instruction diet into the largest cut; skewed's descent-bound profile caps its gain like every DP change before it. No cells regressed, so no hunk bisect was needed.

Wall l19 serial medians (x, interleaved A/B against libzstd, `--parallel 1`): json 0.998 to 0.914, text 0.580 to 0.529, skewed 0.931 to 0.932 — text's -8.8% lands at the Ir-derived expectation once its 41.8% DP share is applied, skewed flat consistent with its 12.1% share — and the dll100 l19 guard reads 0.979 to 0.943. The ratio sweep is unchanged by the byte-identity.

## Level ladder tuning

Several lessons hold across the ladder. Ratio is tightly coupled to table pressure at the Fastest tier: any change that raises insertion volume, such as full-density probing or a slow ramp, crashed json ratio down to the 5.5 tier, and only dual anchors cutting long-match insertion volume to one eighth created headroom.

Depth has poor cost-effectiveness. Json at depth 16 against depth 64 is only +0.9% ratio for a 2.7x speed difference, so the road to high-end ratio is the opt parser.

The hash table must match the data. On skewed's 16-symbol alphabet, H17 has about 256 chains per slot that can never be fully walked, H20 and H21 terminate at chain tails, and zstd-9 runs H21. H18 collapses on skewed because finer head buckets thin out chain-head hits.

Locking periodic corpora relies on direct rep0 probing. A fixed grid is mathematically hopeless on clustered 5-grams, where twin slots with equal values recursively bury each other and phase alignment traps appear, which is why the MT job-start seeding mechanism exists.

The gain gate acts as a replacement gate. C's +7 threshold assumes C's table density. Our tables are denser because stride-1 prefill and the walk take the longest, so the selection bias toward weak long-distance matches is larger and the gate is deliberately stricter. The flat `ml*4 >= ilog2(offset)+7` form false-killed short and medium-distance matches on text at -0.55% with a threshold of 7, which literal pricing at the previous block's Huffman lengths resolved.

W4M is a double loss on the 32 MiB corpus shape, though the W21 and W22-23 landings superseded it as a blanket rule. A window only finds more distant matches, not longer ones, so bare widening wins exactly when the corpus's redundancy sits inside the added reach, as with dll's 1-8 MiB and json's 1-2 MiB tiles. Farther distance classes need LDM as the carrier.

## Deep ladder rows 14-22 (R135)

The deep rows' effort curve was censused before anything was retuned. One `prof enc <level> <iters> <file>` pass per cell, release build, single thread, checksums off, 32 MiB payloads, exact sizes from the one-iteration `xor` field and wall as elapsed over the iteration count (1 to 12 iterations, more on the cheap rows); the machine lock was held exclusively, the runs serial. The result is that the curve is not monotone in density on two shapes and is a pure inversion on a third.

| row | skewed | json | text | jsonreal | textreal | dll100 |
|---|---|---|---|---|---|---|
| 9 | 16,782,193 / 0.016 s | 4,661,008 / 0.204 s | 642,448 / 0.037 s | 2,829,985 / 0.142 s | 10,388,175 / 0.525 s | 19,570,844 / 0.655 s |
| 11 | 16,782,193 / 0.016 s | 4,629,213 / 0.563 s | 629,459 / 0.071 s | 3,051,540 / 0.252 s | 10,265,054 / 0.893 s | 22,966,531 / 1.287 s |
| 13 | 16,786,735 / 0.065 s | 4,635,395 / 0.401 s | 620,501 / 0.168 s | 2,865,174 / 0.762 s | 10,031,681 / 2.911 s | 19,565,854 / 2.967 s |
| 14 | 16,786,735 / 0.132 s | 4,635,541 / 0.423 s | 614,659 / 0.225 s | 2,855,405 / 1.072 s | 9,962,693 / 3.644 s | 19,509,291 / 3.632 s |
| 15 | 16,786,735 / 0.126 s | 4,635,258 / 0.433 s | 612,347 / 0.245 s | 2,856,757 / 1.421 s | 9,950,553 / 3.831 s | 19,490,771 / 4.058 s |
| 16 | 16,810,627 / 7.315 s | 4,594,108 / 3.286 s | 576,617 / 0.268 s | 2,966,556 / 1.831 s | 9,491,264 / 4.819 s | 17,411,922 / 6.369 s |
| 17 | 16,812,178 / 8.253 s | 4,487,001 / 3.785 s | 575,765 / 0.271 s | 2,758,683 / 1.954 s | 9,410,389 / 5.167 s | 17,398,450 / 6.418 s |
| 18 | 16,814,561 / 14.366 s | 4,519,168 / 8.139 s | 567,429 / 0.419 s | 2,722,465 / 3.277 s | 9,117,516 / 9.213 s | 16,611,509 / 10.174 s |
| 19 | 16,814,561 / 14.372 s | 4,519,442 / 9.774 s | 566,477 / 0.442 s | 2,631,253 / 3.835 s | 9,111,221 / 9.211 s | 16,584,145 / 10.779 s |
| 22 | 16,814,347 / 19.976 s | 4,527,481 / 18.658 s | 566,477 / 0.531 s | 2,474,485 / 5.032 s | 8,904,903 / 11.528 s | 16,585,226 / 12.056 s |

The Pareto frontier over (bytes, wall) per shape, with every dominated row and its dominator at the exact size cost:

| shape | dominated rows | dominator and the size cost it pays |
|---|---|---|
| skewed | 11, 13, 14, 15, 16, 17, 18, 19, 22 | row 9 is denser in every case: 11 at equal bytes, 13-15 at +4,542 B, 16 at +28,434 B, 17 at +29,985, 18 at +32,368, 22 at +32,154, for 4x to 1,249x the wall. Rows 13-15 also dominate 16-22 (+23,892 to +27,826 B) at a tenth of the wall. |
| json | 14, 16, 18, 19, 22 | 14 by 13 (+146 B, marginal); 16 by 17 (row 17 is 107,107 B denser for 0.5 s); 18, 19 and 22 by 17 (+32,167, +32,441 and +40,480 B) at 2.1x to 4.9x the wall. |
| text | 22 | 19 at equal bytes for 20 percent more wall. Row 17 is 852 B denser than 16 for 0.003 s, inside the drift band. |
| jsonreal | 11, 13, 14, 15, 16 | row 9: 11 at +221,555 B, 13 at +35,189, 14 at +25,420, 15 at +26,772 and 16 at +136,571 B for 5x to 13x the wall; 13 also dominates 16 (+101,382 B) at 2.4x. |
| textreal | 18 | 19, at 6,295 B for equal wall. |
| dll100 | 11, 22 | row 9 dominates 11 by 3,395,687 B (17 percent) at half the wall; 19 dominates 22 by 1,081 B at 12 percent less wall. |

Two readings follow. Rows 18-22 sitting sparser than row 17 on json is the reference's own ladder, not this tree's: libzstd reads json.l17 at 7.49 and json.l18 at 7.42, so ours mirrors a reference inversion (4,487,001 against 4,521,676 B for libzstd at the same levels). Rows 14 and 22 duplicating a cheaper row's bytes are the ladder's per-rung geometry saturating: l14 against l13 on json (+146 B) and l22 against l19 on text (equal bytes) are inside the trade band, and dll100's 12 percent wall at 1,081 B is the row's own measured niche.

Skewed is the ledger's class rather than a trade: every deep row is both sparser and hundreds of times slower than a row nine rungs below it, and 23,169 B sparser than libzstd's own 16,805,362 B at level 16. The phases say why. A `perf record` pass on `skewed` level 16 puts 96.1 percent of cycles in the opt finder (`get_all_matches` 66.1 self, `start_matching_codes_inner` 18.3, `count_from` 12.2, `update_tree` 2.2), so the wall is the per-position ring search and its match counts, not the DP, the emit or the entropy builds. `seqstats` at level 9 against level 16 on the same file reads 34 sequences with a 47,580-byte mean literal length against 12,927 sequences whose match-length mass sits at 4 to 6 bytes at offset logs up to 21: the chain row hops the whole 2.00-ratio stream in 34 long matches, while the opt rows re-descend at all 33.5M positions and emit a short-match storm whose 50,728-byte sequence overhead is the size loss. Both are properties of the strategy on a 16-symbol alphabet, not of any knob: libzstd runs its own btopt on skewed at 8 s for the same bytes.

### The narrow-alphabet deep-row verdict (R135)

The verdict is the level ladder's content screen applied to the deep rows: `DeepEffort` in `params.rs` resolves per state from the same 8 KiB `sampled_distinct` head sample the row-band and domain verdicts read, and a narrow head runs the balanced tier's chain row (`deep_narrow_row` returns row 9's `LevelParams`, so H21, C20, depth 8, lazy2, the gated DUBT head and a 4 MiB walk domain) at the deep level's own window. The head's own 48-symbol gate and LDM's 128-symbol mid-size screen both stand down on such content, so the row is the dense chain scan alone. Resolution follows `resolve_row_attempts` exactly: armed at reset, taken at the frame's first matching entry, a multithreaded job samples its own strip head (the rows 5-12 discipline, so the verdict is deterministic per job grid), dictionary frames cancel it, and every pure `(level, shape)` query keeps the level's row.

The bar was swept over the corpus heads at that span before any build: skewed 16, json 39, jsonreal 63, text 69, textreal 77, dll100 145 and random 255 sampled distinct, with the raw-block class at 1. `DEEP_NARROW_SYMS` is 24, which fires on exactly the skewed class (1.5x below), keeps the nearest shape the deep rows win on (json, 1.6x above) and stays clear of every other measurement. Zeros fires and is byte-invariant: its frames are raw blocks, which the matcher never parses, so the row swap moves 1,030 B to itself.

Before and after on the cells the verdict moves, same binary pair, one measurement each:

| cell | before | after | delta |
|---|---|---|---|
| skewed.l16 | 16,810,627 B / 7.315 s | 16,782,193 B / 0.019 s | -28,434 B, -7.296 s |
| skewed.l17 | 16,812,178 B / 8.253 s | 16,782,193 B / 0.016 s | -29,985 B, -8.237 s |
| skewed.l18 | 16,814,561 B / 14.366 s | 16,782,193 B / 0.016 s | -32,368 B, -14.350 s |
| skewed.l19 | 16,814,561 B / 14.372 s | 16,782,193 B / 0.018 s | -32,368 B, -14.354 s |
| skewed.l22 | 16,814,347 B / 19.976 s | 16,782,193 B / 0.018 s | -32,154 B, -19.958 s |

Rows 9, 11 and 13-15 on that shape and every row on json, text, jsonreal, textreal, dll100, random and zeros are byte-identical. The dump gates move exactly the cells the screen names: `dump --all-levels` moves `skewed.raw.l17` and `skewed.raw.l19` out of 42, `dump --all-levels --stream` moves the same two levels in all four stream grid variants (open and pledged, single-threaded and mt4) out of 168, and the bulk mt4 grid moves the same two out of 42. Both moved cells are denser, and the wall gap they carry is 5,440 ms of the pass's 9,194.6 ms summed encode gap.

Two divergence classes come with the verdict. A multithreaded job samples the head of its own match window, so a frame whose strips disagree in alphabet can take the chain row in some jobs and the level's row in others; the ST frame takes the head's verdict for all of it. That window head is the job's strip head on the rows whose strip stays below the frame length (16-19 on the 32 MiB corpus), and the frame head on every job whose strip or widened LDM window covers the frame prefix: rows 20-22 at 16 to 64 MiB strips, and rows 16-19 when the opt LDM feed arms on a wide head. The screen itself reads the frame's first 8 KiB only, so an ST frame whose head is narrow and whose body is wide takes the chain row throughout, while its MT jobs split at that strip-head sample. R138 priced the caller-pinned frame-head form against the per-job sample on constructed mixed frames (see [negative matchers](../negative/matchers.md#the-deep-row-verdicts-job-sample-r138)): the pin loses 1.91 percent on a narrow 8 KiB prefix followed by json content the deep rows win on, and the prefill-site sample moves the corpus's `skewed.l16` mt4 cell 3,364 B sparser. Both forms stay refused.

## Long distance matching

### Far-class model

Long-distance matches use libzstd's model: a retained candidate ends the current segment at its split, the encoder emits the match wholesale there, and the scan parses only the literal gap ahead of the candidate. Every bound retargets at the segment end, so forward extensions, repcode chains and loop guards stop there. The wholesale emission backward-extends into the pending gap literals and rides the row's own emit helper. After each emission the offset-2 chain is bounded at the next split, a chain that ran past a split kills that candidate, and the miss ramp restarts. An empty candidate set folds to the stock single-segment parse, and the `LDM = false` instantiation binds the empty slice constant.

Arming has three inputs. The declared window must reach the far domain, the frame's head content must pass an alphabet gate, and the arming context must be able to carry the history. `LdmArming` distinguishes frame-continuous paths, which arm at a clamped window of at least 32 MiB, from MT jobs, which keep a 64 MiB bar or ride the capture. The alphabet gate uses `LDM_SYMS_MIN` sampled distinct bytes at the first parsed or filled block. Low alphabets produce structural 64-byte repeats whose far twins never survive their offset price, so they arm and never emit. Skewed measured -35% solo before the gate and -1.5%, inside the layout band, after it. Binary content at 256 symbols clears the bar with margin.

Skipped blocks stop filling in the mid-size population because incompressibility-gated and RLE blocks never reach a scan, so the quiet latch cannot fire through them. Random, all gated with alphabet 256, paid -53% solo in gear fills whose windows can never match. Head blocks keep filling because the far class sources the frame start through them, and dll32's size is unchanged by the exemption.

The mid-size gate extension turned the single window bar into an arming context. Frame-continuous paths, both bulk and single-threaded streaming, arm at a clamped window of 32 MiB or more, while multithreaded jobs keep the 64 MiB bar on an unclamped row window except for the prefix-strip class. The reach probe's parses never arm. Dll32 bulk single-thread moved 5,462,510 to 4,384,966 (-19.7%) at 6% to 8% more speed, within 680 bytes of the unlatched 4,384,286, while dll100 single-thread and MT and dll32 MT stayed byte-identical and the 120-cell sweep stayed byte-identical.

Four rules keep the corpus at its chain-only speed. A shrunk frame abandons LDM because the reach probe decided near locality from parses LDM cannot influence, so the measurement and the executed parse stay the same object. Without that rule the probe's shrink parse carried LDM candidates at 4 KiB to 2 MiB offsets and taxed skewed and text single-thread 25% to 35%. The alphabet gate applies to the mid-size population. Skipped blocks stop filling there. The MT capture keeps far-class history across job strips. The W26 population skipped the alphabet check until 2026-09-24, and the blind spot was the unpledged stream, whose unknown size leaves the row window unclamped and whose low alphabet could arm the frozen population with no latch floor because quiet never counts inside the first window.

### Chain row 9 LDM source

Row 9 ships window W26, chain reach W22, H21 and C20. LDM owns exactly the offsets beyond the chain's reach, and the scan-side filter keeps only those because nearer candidates are the chain's class and probing them measured as pure interference. The candidate source is a port of libzstd's gear-hash matcher from `zstd_ldm.c` in `encoding/ldm.rs`, first landed as an injected source: a split whose 64-byte window matches a retained twin at least 64 bytes forward injects `(split, offset)` and competes with the chain's own candidates on plain length, after which the store gate and lazy walk price the far offset and backward extension is recomputed live by the shared scan path.

Deviations from C are `pack_pos`-biased u32 entries, so an unwritten slot resolves out of range instead of aliasing position 0, rolling state carried across blocks where C re-arms per 1 MiB chunk with the arm position as the entry floor, and table plus state restart per frame or job for pooled-matcher determinism.

Dll100 results on the regenerated corpus started from a 23,482,813-byte baseline at 112 MiB/s. W26 reach landed 20,804,735 bytes (-11.4%) unlatched, and the shipped latch and canary keep 21,186,488 (-9.75%) at 106 MiB/s. Zstd -9 reference is 23,781,504, 12.5% ahead, and `zstd -9 --long=26` is 20,122,786, 3.4% behind C's own long mode. The reach ladder read W23 -1.54%, W24 -4.6%, W25 -5.45% and W26 -11.4%, with the 32-64 MiB distance class of 214K sampled 64-byte repeats as the payload. Chain reach cannot shrink below W22 for this shape: W20 costs +4% and W21 +9% because the dense 1-4 MiB class is chain territory that LDM's split-sampled candidates cannot replace.

Corpus anatomy kills the json premise. Json.raw has zero exact 64-byte repeats at 4-byte sampling, and its far class is 32-63 byte fragments below LDM's window and net-negative. Supplying them at minMatchLength 32 made json 13 KB worse at equal reach. The chain-reach shrink curve with LDM on, W22 4720677, W21 4712971, W20 4697535, W19 4683645 and W18 4670158 at json solo 112 to 145 MiB/s, is byte-identical with LDM off, so the far chain candidates were the ratio loss and text's tiles ride rep0 chains at every reach. The shrink lever stays a chain-only follow-up, blocked by dll's W22 reach need.

On MT, the job strip decouples from the frame window through `strip_for_level`, which equals the chain reach, because a full-window strip would floor job size at 64 MiB and starve parallelism. LDM state restarts per job from the strip fill, so outputs stay worker-assignment-independent, and gated, RLE and DUBT-head blocks still LDM-fill so far-matchable history stays fed.

The split pass cost about 9 cycles per byte at landing, from the gear chain at about 2.5, a 64-byte xxh64 per 64 bytes and two random-write arrays. Always-on LDM taxed the corpus cells 15% to 30% on json, text and skewed where it never wins. Three cuts cheapened it on 2026-09-15, taking the split pass's self share from 8.4% to 5.3% of encoder cycles and dll100 balanced 3.9% fewer instructions, with solo 90.5 to 93.5 MiB/s over eight interleaved rounds, latched 21,186,488 to 21,180,504, unlatched 20,806,075 to 20,797,673 and the 120-cell corpus byte-identical.

The first cut replaced the window fingerprint with an 8-lane multiply-xor fold, `split_fp`: eight independent u64 lanes with odd constants and one avalanche multiply. False checksum matches read 0.17 per kilo-split against XXH64's 0.015, twin retention is equal, and the serial-multiply latency is a fraction of XXH64's. It is trigger-independent, which matters because the fold-derived variant that reuses the gear state is falsified below. The second cut runs the gear chain on re-associated 4-byte groups, `gear4`, with checkpoints `(h<<k) + pk` and group-local prefix folds `pk` that stay exact mod 2^64, so splits and folds are bit-identical at one dependent add per four bytes. The re-association is asm-pinned because every source shaping reassociates back into the one-byte serial chain with its table loads folded into memory-operand adds. The third cut makes the bucket checksum scan AVX-512, with two shifted 8-lane compares replacing sixteen scalar load-shift-compare steps and ascending hit order keeping the first-longest tie-break.

Attribution showed the removed compute was largely latency-hidden. The xxh64 cut alone moved instructions 4% but not wall because the pass is bound by random table traffic, while the wall came from the gear chain's serial adds and the scan's op count. The armed-but-never-winning tax on json 32 MiB under a forced arm and no latch dropped 16.4 to 14.0 instructions per byte with cycles flat, because the split pass hides under the chain walk on a latency-bound shape.

The shipped configuration adds a size gate, now an arming context through `LdmArming` with the full W26 window for the frozen W26 population and MT jobs and a clamped 32 MiB-or-more window on frame-continuous paths. A quiet latch shuts generation off after 8 winless blocks past the reach horizon, and any depth-0 LDM win resets it. A canary re-generates one block per megabyte while latched, and a canary whose beyond-reach candidates exist revives, so far-match density ramps up mid-file on dll100, where the latch's first kill cost 1.6 MB until the canary at about 6 MiB. Residual corpus tax is layout-band noise at json -2% to -6% solo and text and skewed ±5%, and the 120-cell ratio gate is byte-identical to the chain-only build everywhere.

The window fold's lanes became tiles on 2026-11-08, closing the follow-up the R105 twinspect calibration registered after it caught the far screen's own fold reading overlapping lanes. The shipped form read its eight lanes from byte offsets 0..8, so the split checksum was a function of the window's first 15 bytes alone, and skeleton records sharing a 15-byte prefix checksummed equal wholesale. The coverage is sound, because a checksum hit reaches a candidate only through `extend_match`'s byte verification and a true 64-byte match checksums equal under any fold, so the shared prefix prices the verification of false hits plus the bucket churn that evicts real twins.

The measured price at the production geometry reads as follows, from a direct `LdmState` feed over each shape at its row's window. Json verified 3,702,965 times over 523,638 splits, seven calls per split with every call false, because the shape carries no exact 64-byte repeat and every hit was a skeleton collision; that number prices the classes the corpus never arms, the unscreened 64 MiB-plus wide-alphabet skeleton a user file can bring and the forced `LdmMode::Enable` payload at any size. Dll100 verified 619,760 times false over 944K splits, 86 percent of all its verification calls, and dll32 53,663 at 71 percent, because ELF relocation and header records share their leading bytes. The same-prefix buckets also evicted real twins: dll100 retained 34,933 candidates where the tile form retains 36,012, dll32 6,364 against 6,415, and text's 260 retained twins are unchanged. The tile form reads one lane per 8-byte tile and the volumes collapse to the checksum-collision floor: dll100 verifies 109,072 calls with 157 false, dll32 21,964 with 4, and json, text and skewed verify nothing false.

Sizes move only on LDM-fed rows and every moving row is denser. Dll32 fastest reads -0.43 percent single-threaded and -0.72 at mt4, dll100 fastest -0.27 and -0.24 and fast -0.25 and -0.16, the dll100 balanced-to-ultra rows -0.02 to -0.13 across both worker counts and their stream forms, and the dll32 deep rows -0.003 to -0.32 with the two losing cells at +0.02 percent, dll32 balanced mt4 and opt mt4, both inside the dll class's +0.3 percent bar. Every json, text and skewed frame is byte-identical, and no corpus row arms LDM at any level, so the full-ladder bulk and stream dumps and the 120-cell ratio sweep read byte-identical everywhere and carry the no-unintended-movement half of the gate, while the dll emitframe ladder above is the moving-row record. An interleaved perf-stat A/B over single-threaded cells reads instructions -0.45 percent on dll100 balanced, -0.40 on dll32 fastest, -0.09 on dll32 best and +0.14 on dll100 ultra, whose parse consumes the richer candidate stream, with task-clock flat on every cell. The suites at debug, release, no-default-features and paranoid plus fmt and clippy pass, and a unit test pins the two coverage invariants, windows differing at any single byte checksumming apart and a whole-window twin keeping its checksum wherever it sits.

### Chain row 9 gap parse

The gap-parse model landed for row 9 on 2026-09-24, taking its far class exactly like `ZSTD_ldm_blockCompress` and the btlazy row. Each retained candidate ends the current segment at its split, emits wholesale there, and the lazy scan parses only the literal gap ahead of it. Every bound retargets at the segment end through `end` in `parse_chain`'s segment loop: the scan loops, `chain_search`'s counts and break, the lazy walk and `rep1_chain`, whose emitted length now clamps at its `block_end` argument and is a no-op for single-segment callers whose window ends there. Chain-side forward runs, rep probes and lazy-walk candidates clamp at the gap so no chain emission crosses a split. The depth-0 injection block and its miss-step clamp are gone because the clamp was dead in the new model and the split is never probed, measured byte-identical. The empty candidate set of LDM off, gated, latched or far-less folds to the stock single-segment scan through the `LDM = false` instantiation, which binds the empty slice constant. The quiet latch's won signal becomes emission-time because every retained candidate emits, so the win-keyed falsification's injection and emission ambiguity disappears.

Seam deviations from C were each measured on dll100 and dll32 single-thread bytes. Backward extension into the pending gap literals saves dll100 26.5 KB because the gear split lands mid-match for misaligned twins. Interior catch-up without C's 1024-byte bar saves 44 KB on dll100 and 853 bytes on dll32 while staying at or under 512 bytes and never behind the split, because the mid-size population's short twins need their tails indexed for later in-reach chain matches, and the uncapped bulk fill stays falsified. An offset-2 chain after each wholesale emission bounded at the next split saves 39 KB on dll100. The injection model's coverage-drop rule remains at the segment head, where a chain emission that ran past a split kills that candidate.

Results: dll100 single-thread moved 20,533,651 to 19,743,199 (-3.85%), 1.9% denser than `zstd -9 --long=26` at 20,122,786 and at 1.4x zstd-9's wall in the matrix, with -6.4% whole-encode instructions in an interleaved perf-stat 2x2 at 13.14G to 12.30G and dll32 single-thread at -4% instructions. Dll32 single-thread grew +3.7 KB (+0.09%) because the mid-size population's marginal candidates that the store gate used to reject now emit wholesale, while dll32 bulk MT shrank 9.9 KB with mt4 equal to mt8 on both sides and run-to-run reproducible, and the dll100 MT strip-truncated class shrank 18 KB. Pre-existing divergences are unchanged: dll100 bulk mt4 differs from mt8 and dll32 unpledged stream mt4 differs from mt8, both reproducing on the pre-change build.

The landing forced one arming fix: the alphabet gate now runs at every window. The full-window exemption's blind spot was that the unpledged stream leaves the row window unclamped at W26, so low-alphabet streams armed the frozen population with quiet unable to count inside the first window. The injection model never emitted those candidates and gap-parse did, so text.balanced stream single-thread grew +436 bytes before the fix and became byte-identical after, while dll heads sample 209-231 distinct bytes and passed untouched. Gates were a byte-identical full-ladder dump and 120-cell ratio sweep, green debug, release and no-default-features tests, a clean corruption smoke, and every emitted frame roundtripping through libzstd. Re-gated on the merge with the cheapened split pass, dll32 single-thread stays byte-identical at 4,384,966 because the fold fingerprint picks the same far twins, and dll100 single-thread re-measures 21,180,508 through emitframe, so the -5,984 fingerprint effect reproduces exactly and the few-byte absolute offset is measurement-context drift.

### Fast-row far class

Rows 1-4, `Strategy::Fast` and `Dfast`, take the far class exactly like the chain row's consumer. Each retained candidate ends the current segment at its split and emits wholesale there, the scan parses only the literal gap ahead of it, and every bound retargets at the segment end: `end` in `parse_fast`'s segment loop, and `seg_limit` and `seg_end` in `parse_dfast`, with the probe margin and extension clamp separately, mirroring C's per-gap compressor call whose iend is the gap end. Forward extends, both repcode chains and the loop guards stop there. `rep1_chain` takes the bound it already clamps at, and `rep_chain` gained a `CLAMP` const generic clamping at `ilimit + HASH_READ`. The wholesale emission backward-extends into pending gap literals and uses the row's own emit helper, so covered fill keeps the stock anchor policy. After each wholesale emission the offset-2 chain is bounded at the next split, the coverage-drop rule applies, and a fresh miss ramp starts. The empty candidate set takes the `LDM = false` instantiation, where the empty slice binds constant, `end` folds to `block_end` and every clamp folds out.

Arming is header-safe by construction. The stock fast rows' windows of 768 KiB to 2 MiB are the scan domain. `apply_level` widens the declared window to the far domain, `LDM_FULL_WINDOW` being the buffer, header and LDM reach, while the scan domain is preserved through `chain_reach`, the same window and domain split as the opt rows. Widening happens only when the arming context is `Frame` and the declared length reaches the full window, so a forced window of 64 MiB or more arms on its own geometry. Everything below the bar keeps its stock frame header, window buffer and parse: the 32 MiB corpus population and dll32 bulk stay byte-identical on the size gate alone, MT jobs stay stock at every size because `Job` and `JobPrefix` never widen, and unpledged or midsize-pledged streams stay stock because the header is decided before any block parses and the corpus separation of random against dll32 is impossible at header time, recorded in the [matcher negative results](../negative/matchers.md). The alphabet gate, quiet latch, canary and the `ldm_generate` retain bar of `offset > chain_reach` all apply unchanged.

The skipped-fill rule widened with the rows after a synthetic far-repeat test caught it. An armed fast row's window is the frozen full-window population, but `ldm_fill_block`'s Skipped exemption admitted only the chain row, so an incompressibility-gated block never fed the LDM table and blinded the next copy. On a 64 MiB synthetic each exact 16 MiB copy re-encoded at about 5.7 MB, and with the fill at about 0.85 MB. The rule now keys on the population: any `Chain|Fast|Dfast` row with `window >= LDM_FULL_WINDOW` fills skipped blocks.

Results on dll100 bulk single-thread: fastest moved 48,802,570 to 24,131,654 (-50.6%), 2.0% denser than `zstd -1 --long=26` at 24,630,038, and fast moved 30,183,825 to 21,099,659 (-30.1%), 5.1% denser than `zstd -3 --long=26` at 22,231,255, with l2 at 23,671,285 and l4 at 20,871,863. In the locked interleaved matrix, fastest moved x1.36 to x1.144 against zstd-1 at 393 to 501 MiB/s solo, and fast moved 414 to 428 at x0.999 parity, because the wholesale emissions remove scan and fill work over the duplicated mass and fully pay the split-pass tax.

The stock path pays the dispatch's per-block `ldm_alphabet_gate`, `ldm_generate` and `is_some` pair plus the segment-loop scaffolding: 3,943 extra instructions per frame on random and zeros and 0.19% to 1.02% more instructions on the scan-heavy 1 MiB slices in the `LDM = false` instantiation. Corpus wall stayed flat, with alternating solo medians of json fastest 601 against 600, fast 464 against 464, text fastest 13211 against 13461 inside its 3-8% band, and text fast +9%.

Gates were a 120-cell ratio sweep and a 30-file full-ladder dump byte-identical against the base build, corpus emitframes byte-identical across five shapes at l1-l4 in st, stream-st and mt forms, dll32 single-thread and dll100 mt4 byte-identical because they are unarmed, dll100 l1-l4 single-thread frames roundtripping through the libzstd CLI, and a 128-round corruption smoke clean on both armed frames. Tests were green in debug, release and no-default-features, with `fast_rows_far_repeats_ride_ldm_at_full_window` gating the arming end to end: armed bulk lands under 50% of the stock unpledged-stream size and both decoders read it. Residues are dll32-class bulk, where the 32 MiB population arms nowhere on these rows and a header-time far-class screen over the known source could separate it from random, pledged-midsize and unpledged streams, and all MT paths without the capture. A far64 synthetic's mutated-copy cost of about 0.85 MB per copy is the wholesale emission's resync gap per 4 KiB flip, not a matcher defect.

### Mid-size arming screen

The fast rows' mid-size band, a declared length in `[LDM_MIDSIZE_WINDOW 32 MiB, LDM_FULL_WINDOW 64 MiB)`, arms on content. `fast_row_screen_pending` handles a fast or dfast row with LDM on, a stock window below the far domain and a declared length in band, and routes the two entries that hold their head bytes at header time through `far_screen::frame_arming`. The bulk slice path screens `src[..SCREEN_SPAN]` before the frame header serializes. The pledged stream core stages its first `SCREEN_SPAN` bytes as one unit on the reach probe's staging discipline, and a flush or finish inside the window cancels back to stock, then re-derives arming, matcher reset and header before the first block emits. A `FarRepeats` verdict sets `LdmArming::FrameScreened`, whose armed semantics are the full-window semantics exactly, with the declared window widened to W26 and the scan domain preserved through `chain_reach`, including the frozen full-window population's skipped-block fill. Only the qualification differs, at a declared length of 32 MiB or more instead of 64 MiB. At 64 MiB and above the declared length still arms on geometry with no screen, so dll100 bytes are untouched, and below 32 MiB nothing changes. The two entries sample the same head bytes, so their verdicts agree by construction: the armed bulk frame and the pledged stream frame share every block byte, with the compat stream layer's header form as the only sanctioned difference, measured on dll32 as a 6-byte header against a 9-byte header with identical bodies.

The screen lives in `encoding::far_screen`. A strided alphabet bar of at least `LDM_SYMS_MIN` sampled distinct bytes runs first at microsecond scale, and json at 40, text at 102 and skewed at 16 never reach the sampling pass while zeros never reach it either. Then comes a content-aligned twin count. A per-byte gear hash feeds a fingerprint, with bit n of the state depending on the last n bytes, so triggers land at content-relative positions and a misaligned twin still fires identically. A position-grid sample would miss every one. A trigger is the top six state bits zero, about one per 64 bytes, and the fingerprint is a splitmix-style multiply-xor fold of the 64-byte window, screen-local, so identical windows hash identically and distinct wide-alphabet windows collide at 2^-64. A twin is a fingerprint duplicate in an open-addressed table of about one slot per 48 bytes, L2-resident at 4 MiB. `TWIN_ACCEPT = 4096` twins is the far-repeat density bar (see the next section), and dll32's 4 MiB head carries about 13.6K. `REJECT_SPAN = 1 MiB` with `REJECT_TWINS = 8` is the cheap reject: a twinless opening rejects after one MiB of chain instead of four. The first form's full-scan rejection cost random 32 MiB fastest 19% wall, 2594 to 2091 MiB/s and x0.875 to 1.122, with fast at x0.849 to 1.032, which flipped both cells behind libzstd. Dll32's first MiB carries about 100 twins against the bar of 8.

Calibration on 2026-09-24 used a gear trigger and a 64-byte blake2b fingerprint. The shipped fold differs but only ever compares its own fingerprints and produces matching verdicts. A 2 MiB span found 417 twins on dll32 and dll100 at 1.30% density, with 358 at distances under 64K, 52 at 64K-768K and 7 at 768K-2M, random 0, text 26,661 at 81.2% density rejected at 102 sampled symbols, and json, skewed and zeros 0. A 4 MiB span found 13,626 dll twins at 22.62%, with the 2-4 MiB class dominating at 13,007, and random still exactly 0. `SCREEN_SPAN = 4 MiB` is load-bearing because the dll class's paying twins sit at 2-4 MiB distances, invisible to a 2 MiB sample. A same-size random head produces collision-level twins, measured 0, at every span, so the separation is absolute.

Results on dll32 bulk single-thread with checksums off: fastest moved 16,375,178 to 5,457,148 (-66.7%), 0.31% denser than `zstd -1 --long=26` at 5,474,252, and fast moved 6,930,883 to 4,630,372 (-33.2%), 4.0% denser than `zstd -3 --long=26` at 4,822,013. Wall in the locked interleaved matrix moved fastest 402 to 723 MiB/s (x1.280 to x0.707 against plain zstd-1) and fast 559 to 589 (x1.062 to x0.997), because the mid band collects the same wholesale-emission dividend dll100 did and the screen's accept path stops mid-scan anyway. The post-fix rejected-head tax on random 32 MiB, the only corpus shape that passes the alphabet bar into the twin scan, moved fastest 2594 to 2389 MiB/s (x0.875 to x0.970) and fast 2574 to 2387 (x0.849 to 0.898), both still ahead of libzstd because the 1 MiB reject span plus table setup is cheap.

Gates were a 30-file full-ladder dump byte-identical against the base build with all six random cells explicit, a 120-cell ratio sweep byte-identical in cells and summaries, dll100 bulk ladder l1, l3, l9, l13, l17 and l19 plus pledged-stream l1 byte-identical to main, and tests green in debug, release and no-default-features. The test `fast_rows_midband_screen_arms_and_random_stays_stock` pins the verdict end to end: an armed bulk frame carries the W26 window descriptor and lands under half the stock unpledged-stream size, the pledged stream's frame equals the bulk frame body for body, and a same-size random head keeps the stock windowed header in both entries. A 128-round corruption smoke was clean on the armed dll32 l1 and l3 and pledged frames, and every armed frame roundtrips through the libzstd CLI.

Residues after the later MT work are that the unpledged stream MT entry landed on 2026-09-26, with the pinned three-job-band capture lattice described in [mt-stream](mt-stream.md). A mid-band stream with an early flush still drops back to stock on the staging-window semantics. Fast-row MT at the mid band rides the capture, closing the fast-row MT residue. The screen's miss-classes are missed armings and never broken bytes: a far-class head opening with a 1 MiB-or-more novel run rejects early, and repeats at periods past the 4 MiB sample are never visible. The landing also fixed the pooled-matcher arming bleed, where a `FrameScreened` residue armed the next frame unscreened, and main's ungated `prefill_job_strip` test in the no-default-features build.

The unpledged stream entry joined the screen on 2026-09-26. The single-threaded core's Writer without a pledge and the Read-path compressor, both behind `FrameEncoderCoreSt`, treat an open length where `shape.len == None` as screenable through `fast_row_screen_pending`, because no band exists to check and the verdict is the evidence while the window descriptor is a maximum so shorter content stays legal. `apply_level`'s `FrameScreened` arm passes its bar on the open length, and the armed row's preserved scan domain becomes the stock window's next power of two, the rounding a declared length past the 4 MiB gate would take in `adjust_params`. Without that, the Fastest row's 768 KiB domain parsed the 768 KiB to 1 MiB offset band differently from its armed pledged twin, 375 bytes on the mid-size fixture, hidden in the header by the serializer's own power-of-two descriptor. The staging gate stays a byte-count gate, so ragged 1-byte to 1 MiB writes, the read path's 16 KiB pulls and the one-shot write emit identical frames. A stream ending or flushing below the gate cancels to stock, with `finish` keeping the eagerly drained empty-closing-block form because the staging window defers emission to finish, and an unguarded in-place last-flag patch would shave 3 bytes off the exact-grid multiples that the one-shot Vec output's byte-identity contract carries. The staging buffer runs a consumed-prefix cursor compacted once per staging round, because draining the 4 MiB gate block by block moved the remaining span per block, and it reserves the gate up front.

Results on unpledged stream single-thread: dll32 l1 moved 16,674,084 to 5,457,155 (-67.3%) and l3 6,930,890 to 4,630,379 (-33.2%), and dll100 l1 moved 49,141,274 to 24,131,657 (-50.9%) and l3 30,183,828 to 21,099,662 (-29.9%). Each is the pledged armed frame's body on the same 256 and 800-block grid with byte-equal prefix and final-block content, and the deltas are the final block's last-flag bit, the unpledged entry's 3-byte empty closing block on exact grid multiples and dll100's absent FCS. Walls moved dll32 l1 376 to 608 MiB/s and dll100 l1 370 to 447, with l3 cells at parity. Rejected corpus cells pay the screen's sampling pass at +3.0M instructions per 32 MiB stream, json +0.03%, text.fast +4.1% on its 73M-instruction cell and random +15.5% from the 1 MiB twin-scan reject, the same bulk tax class as before. Gates were a 120-cell sweep and the 80-frame corpus matrix of five shapes at l1-l4 in st, stream-st, mt and stream-mt forms byte-identical to main, including dll st and pledged cells and the random unpledged stream, every armed frame roundtripping through the libzstd CLI, a 64-round corruption smoke, and green tests with `fast_rows_unpledged_stream_screen_arms_and_gate_edges_stay_stock` pinning the arming, chunk-pattern determinism, read-path equality and every below-gate or rejected stay-stock edge. The unpledged stream MT entry keeps the stock rows because the Growing grid needs its own capture schedule.

The flat-head sampling diet cut the screen's own cost on 2026-09-28. `strided_distinct`'s walk was a fixed 512K iterations over the whole head, an eighth of `SCREEN_SPAN` with no exit, so a flat head rejected at the bar only after paying the whole walk, and on a 40 GB/s row that fixed walk dominated the cell. The 2026-09-27 pass read zeros fastest and fast at 16% fewer instructions and x0.31 and x0.21. The scan is now three parts: a SIMD `is_uniform` probe over the first 4 KiB rejects exact-RLE openings, a bounded hunt over the first 4096 strided samples stops the count once it reaches the bar so wide-alphabet heads leave after a few hundred samples, and the remainder runs as the old cap-free walk so its body keeps the 2-wide unroll. An in-loop early return keeps a loop un-rotated, and the first landing paid both that and a `Skip<StepBy>` stack round-trip at -13% on text.fastest and fast, caught by the 2026-09-28 pass and fixed the same day. Verdicts are unchanged for every corpus class, with zeros rejected at the bar either way and random and text passing either way, and verdict-exact against the previous walk for every non-exact-RLE head. The one movable class is a head opening with 4 KiB of one byte whose full head still reads at least `LDM_SYMS_MIN` distinct, which is a missed arming and never a broken one, documented at the function. Locked interleaved zeros fastest moved 41,722 to 48,462 MiB/s (x0.318 to 0.274) and fast 40,847 to 48,534 (x0.211 to 0.179), recovering 12 of the 16 lost points, with the residual 4% against 09-19 being the screen path's remaining per-call cost. Random's bar leg shortens the same way at x0.912 to 0.886 and 0.891 to 0.854, and its residue is the unchanged 1 MiB twin-scan reject. Text and json stay at the base level at 13399 and 13317 against 13470 and 13427 locked same-window. Gates were a 30-file full-ladder corpus dump byte-identical against the pre-diet build, dll32 and dll100 bulk l1 and l3 md5-identical, the 120-cell sweep unchanged at +8.69%, and green debug, release and no-default-features tests pinning the bar cap, the uniform-probe RLE reject, the documented miss-class and the below-stage plain count.

### The accept bar's far-repeat density (R137)

`TWIN_ACCEPT` moved from 256 to 4096 on 2026-12-10. Measured over the 4 MiB samples, textreal carries 879 twins, text, json, skewed, random and zeros carry 0, dll100 13,865 and jsonreal 21,045, so the bar sits 4.7x over the prose head and 3.4x under the nearest paying one. jsonreal accepts at about 0.7 MiB and dll100 at about 3.25, and the prose class pays the full sample scan before it rejects. No earlier reject separates the classes: dll100 carries 796 twins at 3 MiB against its 13,865 at 4, and textreal's 260 twins at 1 MiB sit above dll100's 108.

The old bar accepted the prose class on its near-field twin tail, and that class pays nothing for the far machinery. With the screen forced to reject on textreal, its bulk, stream-st and stream-mt frames read byte-equal at l1 and l3 while the no-hint stream's capture reads 777 to 1604 MiB/s at l1 and 672 to 1216 at l3. The landed key disarms `LdmArming::FrameScreened` and the fast-row capture on the same evidence the bulk planner, the single-threaded core and both stream cores already share, so the decision is identical at every entry.

The moved set under `dump --all-levels` and `dump --stream --all-levels` is textreal alone, at l1 and l3 across the bulk, stream-st, pledged, stream-mt4 and stream-mt4-pledged cells: 13561076 B bulk l1 unchanged, 13561079 to 13565066 at stream l1 (+0.029 percent), 13565964 to 13577507 at stream-mt4 l1 (+0.085 percent) and 11896936 to 11896936 at stream l3 with the header window descriptor moved from W26 to the stock row window. The 120-cell ratio sweep is cell-for-cell identical at +4.03 percent, and jsonreal, dll100 and the other corpus shapes are byte-identical.

The wall ledger, position-balanced interleaved in one binary against the old bar:

| cell | before | after | delta |
|---|---:|---:|---:|
| textreal.fastest.stream-mt8 l1 | 777 | 1604 | +106% |
| textreal.fastest.stream-mt8 l3 | 672 | 1216 | +81% |
| textreal.fast.stream-st l3 | 214 | 244 | +14% |
| textreal.fastest.bulk-st l1 | 298 | 291 | -2.4% |
| textreal.fastest.bulk-st l3 | 247 | 242 | -2.0% |
| jsonreal.fastest.bulk-st l1 | 896 | 868 | -3.1% |
| jsonreal.fastest.stream-mt8 l1 | 1465 | 1409 | -3.8% |
| dll32.fastest.bulk-st l1 | 876 | 842 | -3.8% |
| dll32.fastest.stream-mt8 l1 | 1103 | 1048 | -5.0% |
| dll100.fastest.bulk-st l1 | 555 | 557 | +0.3% |
| dll100.fast.stream-mt8 l3 | 760 | 767 | +0.9% |
| text, json, skewed, random, zeros | flat | flat | within +-4% |

The same pass keys the opt rows' MT strip fill bound with the alphabet bar skipped (`far_screen::far_twin_density`): the tiled `text` head carries 23,728 content-aligned twins over its 4 MiB sample where json reads 0, and the fill takes the whole ring only on a twin-carrying head (see [mt-stream](mt-stream.md#row-16s-mt-strip-coverage)).

The paying classes' tax is the accept-side scan span: jsonreal's accept moved from about 0.2 to 0.7 MiB and dll32's from about 1.3 to 3.25, an added 0.3 to 1.3 ms per frame at the measured 1.6 GB/s scan. dll100 pays it on a 180 to 235 ms frame and reads flat inside the box's spread. The prose class pays 2.0 ms more than the old bar's early accept, 2.67 against 0.6 ms for the 4 MiB sample, which is the -2 percent its bulk cells carry.

### The accept bar's fill lag (R138)

R137's bar counted twins. R138 keys the same count on where it fills: the count must reach `TWIN_ACCEPT` past `REJECT_SPAN`, the 1 MiB near span the twinless-opening reject already uses. The fill lag separates the classes where the count does not.

R138 also priced the scan's own cost (see [negative](../negative/mt-stream.md)). The pass pays one table probe per trigger, which dwarfs the walk it rides on, so the grid coarsened from 1 in 64 bytes to 1 in 256 (`TRIGGER_MASK` top 8 bits) and the bar scales with it to `TWIN_ACCEPT = 512`, the same density class: textreal 277 twins, dll100 3,627, jsonreal 5,317 and the tiled text head 6,107. The walk covers the sample's 1 MiB opening first and the rest from both ends inward (`WALK_CHUNK`, `twin_chunk`), so a class's accept stops where its evidence sits. A twin needs both of its copies, so every chunk is primed with the 64 bytes below it and the count is the straight walk's.

The fill lag re-measured on the 4 MiB samples: jsonreal fills the bar at 0.52 MiB, dll32 and dll100 in their last quarter MiB (3.86 MiB in walk order), and the prose head never does, carrying 277 twins over the whole sample against the 1.85x margin the bar leaves it. jsonreal's opening carries 1,227 twins where dll32's carries 35, so the 1 MiB boundary sits 1.9x over the near fill and 3.7x under the far one.

The frontier, measured 2026-12-11 with the screen forced to reject in one binary, position-rotating rounds, walls in MiB/s of raw (two rounds each):

| cell | armed | demoted | bytes armed → demoted | demoted wall |
|---|---:|---:|---:|---:|
| jsonreal.fastest.bulk-st l1 / l3 | 911 / 733 | 932 / 747 | equal size | +2.4 / +1.9 percent |
| jsonreal.fastest.stream-st l1 / l3 | 857 / 732 | 905 / 741 | +1.882 / equal | +5.5 / +1.2 percent |
| jsonreal.fastest.stream-mt8 l1 / l3 | 1390 / 1169 | 4221 / 2822 | +2.202 / -0.420 | 3.04x / 2.41x |
| jsonreal.balanced, every cell | identical | identical | 0 | flat |
| dll32.fastest.bulk-st l1 / l3 | 779 / 580 | 448 / 554 | +201.4 / +49.8 | |
| dll32.fastest.stream-mt8 l1 / l3 | 1023 / 875 | 2631 / 2063 | +214.2 / +45.7 | |
| dll100.fastest.stream-st l1 / l3 | 558 / 438 | 448 / 406 | +104.2 / +43.4 | |
| dll100.fastest.stream-mt8 l1 / l3 | 1003 / 855 | 2538 / 1901 | +105.8 / +42.5 | |

The dll rows price the loss: those classes keep the capture at every size, so a key that demotes them trades 43 to 214 percent bytes for the wall. jsonreal pays 2.2 percent of its l1 frame for 3.0x the open stream-mt wall, and its l3 frames read denser demoted at 2.4x the wall there.

The landed rule: [`screen`](../../../../crates/zstdx/src/encoding/far_screen.rs) reads the count with `BarLag::Far`, the opt rows' strip-fill key keeps `BarLag::Any`. The moved set is jsonreal alone: its bulk frame and the four stream cells at levels 1 through 4, twenty frames under `dump` rows 1 through 9. Every other shape keeps its bytes at every row, and rows 5 through 22 keep theirs because only the fast and dfast rows reach the screen. The landed frames are byte-identical to the forced-demotion arm's on every dumped cell. The bulk frame keeps its size while the window descriptor and the matches move. The demoted l1 stream-mt frame sits 1.3 percent under libzstd, 4,332,623 against 4,276,812 B, where the armed frame read 1.0 percent over.

### Chain-row MT capture

Dll32-class frames run their MT jobs on whole-frame-prefix strips. The class is a chain row with a Keep verdict, a clamped window in [32, 64) MiB, and a wide-alphabet head that parses, screened by `ldm_head_parses` as the gate-probe evidence class. `LdmArming::JobPrefix` with a shared prefix fill keeps a capture-class job size through the pinned lattice while each job's strip covers the clamped window, which is exactly the history the frame-continuous path holds at the same position, so the mid-size bar arms for the jobs and the far class survives the job split. Windows of 64 MiB and above run the windowed variant instead. The per-job whole-prefix fill tax is paid once: the calling thread builds the median prefix boundary's fill while the below-median jobs encode, segmented at LDM batch-freeze points through `build_prefix_snapshot` in `encoding/mt.rs`, and tail jobs wait on the build and adopt its snapshot through `adopt_strip_snapshot` plus a remainder fill on the r8-strip rules. A build that overshoots a job's start leaves it stock. Dll32 bulk MT moved 5,474,537 to 4,390,255 (-19.84%), with mt4 equal to mt8 and within 5.3 KB of the stream-MT figure at 4,391,708 and of bulk single-thread. Wall gained 7% on the engaged class from the split pass over the prefix strips, with single-thread parity at 121 against 120 MiB/s, and no tax elsewhere because dll100 w4 and w8 and text-MT walls stayed in band. The 120-cell sweep and full-ladder dump stayed byte-identical. The gate-probe strip seeding is load-bearing: without it a fresh worker's incompressibility gate kills the far class before LDM sees the block, which a synthetic far-repeat test caught as an mt4 and mt8 byte split.

The windowed capture band retired the 64 MiB bar. W26-population frames, which are the same gates as the mid-size capture minus the upper bound, run windowed jobs: the job's window and LDM history span the whole 64 MiB through a strip of `[max(0, start-W), start)` plus its own span, while the chain tables keep the reach tail. The beyond-reach strip has exactly one reader, LDM, so the chain grid fill stays at 4 MiB and the job's chain-side bytes match a stock job's. The LDM state comes from a snapshot ring. The calling thread runs one sequential LDM-only fill of the prefix through `build_ldm_prefix_chain`, segmented at batch-freeze points, and publishes a snapshot every cadence step, about 13 publishes spanning median to stop and never pruned. Adopting jobs take the newest publish at or below their start and fill only the remainder.

Byte invariance is the design's core. A freeze-point continuation is exact, entries older than the job's window die on the distance filter, and the round-robin bucket holds the newest inserts either way, so a fill of `[0, start)` from any adopted boundary, or the stock from-zero fill below the first publish, leaves the same usable candidates and the snapshot a job gets is pure scheduling. Mid-stream jobs adopt the same way, and a snapshot older than the window base re-arms there with the byte-derived rolling state, which gives equivalent candidates. The job-start screens must see the window span: the gate-probe replay and the seed scan re-run over the LDM window through `windowed_ldm_prefill`. Without that, far-only content dies at the incompressibility gate and periods between the reach and the window lose their seed. A 5 MiB-period synthetic measured MT at +62% over single-thread before the fix and MT below single-thread after.

The grid is pinned at `clamp(len/8, reach floor, 16 MiB)` through `mt::capture_grid`, and it is worker-independent, so mt4, mt8 and mt16 are byte-identical. The size response to job size is steep below about three times the reach: each small job's exhaustive LDM refill of its recent history floods the 16-deep buckets and evicts older unique twins that a long job's parse-indexed history keeps. Dll100 at 4 MiB jobs lands +0.97 MB over single-thread and at 13.1 MiB jobs +34 KB. Chain-strip width is provably not the lever, because 4, 8, 12 and 64 MiB strips all land within 110 bytes, and neither is the adoption, where stock window fills equal snapshot fills within 292 bytes, nor the latch, where dead-start jobs are identical on the losing regions.

Results on dll100 l9: mt4 and mt8 both read 19,777,139 against 22,133,451 and 23,202,016 before, which is -3.42 MB against mt8 and +0.17% over single-thread's 19,743,199, and the unpledged stream-MT figure of 19,777,673 matched. A 64 MiB dll source at the 8 MiB pin lands +0.12% over single-thread, and the dll32 band stayed byte-identical because its grid was already at the floor. Walls moved mt8 +2.9% and mt4 +4.4% in cold-process interleaved medians, while jobdecomp put parse and emit at -16% because wholesale far matches shorten the scan, the strip-prefix build at 106 ms caller-side and per-job LDM fills at 149 ms summed. Gates were the 120-cell sweep, full-ladder dump, dll32, dll100-stream, opt and ultra emitframes byte-identical, and frames roundtripping through the libzstd CLI. Left open: the opt rows keep their per-job win_base-bound far floor because their tree strip is the cost wall and the far-class floor lift is inert in MT, and the pledged W26 stream keeps its stock whole-window schedule of two 64 MiB jobs armed at the `Job` bar, so pledged and bulk bytes differ on that band. That divergence is explicit in [mt-stream](mt-stream.md).

The dll32 MT reference points on 2026-09-18 re-measure bulk-mt8 at 4,390,255 and unpledged stream-mt8 at 4,390,251, which is bulk's parse less the 4-byte FCS-less header. The earlier 4,391,708 reference does not reproduce on any landed build back to the r8-strip merge and was a development-build artifact. The open question it fed is closed: the unpledged full-window W26 semantics dominate bulk MT at every dll scale, with dll16 at 2,929,187 against 2,937,032 and dll100 at 20,869,254 against 23,459,589, because whole-window strips carry the far class across jobs. The mid-size clamp therefore stays off there, and engaging it below 32 MiB would disarm LDM outright and hand dll16-class streams back about 7.8 KB.

The pledged stream MT port replays the same schedule. A pledged Keep-class frame whose clamped window lands in the capture's class re-grids at the reach verdict onto the bulk schedule through `engage_midsize_capture` in `stream/encoder_mt.rs`: reach-based job size, whole-prefix strips, where the stream overlap already is the clamped window, and `LdmArming::JobPrefix`. The clamped window sits below the `Job` bar, so without the flip the far class disarms and the pledged stream pays a chain-only single-job parse where bulk MT captures it. Dll32 pledged stream MT moved 5,460,884 to 4,390,255, with mt4 equal to mt8 and to bulk MT byte-for-byte, so the pledged-equals-bulk contract holds on the class, and the per-job prefix fills stay stock and bit-identical to the bulk shared build. The `ldm_head_parses` screen mirrors the bulk planner's, so low-alphabet heads keep the stock single-job schedule because their LDM dies at the alphabet gate anyway and only the job split would move. Unpledged and non-capture cells are untouched.

### Fast-row MT capture

The fast rows' bulk MT frames ride the far class through the chain row's windowed capture. `far_screen::mt_capture_window` resolves the verdict the frame-continuous entries reach, the full band on geometry and the mid-size band on the pre-header screen over `src[..SCREEN_SPAN]`, run once by the planner. An engaged frame declares the far window W26, pins the capture grid at `clamp(len/8, scan-domain floor, 16 MiB)` and runs its jobs at `LdmArming::JobPrefix`. `apply_level` widens a JobPrefix fast row at the mid-size bar with the scan domain preserved through `chain_reach`, the Frame and FrameScreened semantics verbatim, while chain rows take nothing there because their capture window is the row's own. Each job's dense tables keep the scan-domain tail through `prefill_job_strip_chain`, the Fast arm's retention tail and dfast's stride grid, while `windowed_ldm_prefill` carries LDM over the whole window from the shared build's snapshot ring through `build_ldm_prefix_chain`. Below-median jobs self-fill their whole prefix from zero, which is byte-equal to an adoption. The head engagement screen stays `ldm_head_parses` for the chain rows and the fast rows' full band, and it keeps random and json-class heads out of the capture's per-job LDM machinery. The mid band is exempt because its screen verdict is denser evidence, since the mid-size fixture class carries a novel first block that near-repeat collisions cannot gate.

Results on bulk MT with checksums off: the base mt4 differed from mt8 and stock, while the new mt4 equals mt8 and mt16 on the pinned grid. Dll32 fastest moved 16,534,576 and 16,746,982 to 5,482,911 (-66.9%, 0.47% over armed single-thread 5,457,152), and dll32 fast moved 6,833,691 and 6,716,550 to 4,607,550 (-32.5%, 0.49% denser than armed single-thread because the per-job rep-gate and latch restarts land favorable there). Dll100 fastest moved 48,815,861 and 48,851,677 to 24,162,399 (-50.5%, 0.13% over single-thread), and dll100 fast moved 30,181,045 and 30,016,860 to 21,112,173 (-29.9%, 0.06% over single-thread). Against `zstd --long=26 -T8` at 5,474,252, 4,822,013, 24,630,038 and 22,231,255, fast is 4.4% and 5.0% denser, dll100 fastest 1.9% denser and dll32 fastest 0.16% sparser.

Wall told a different story: the wholesale dividend paid the split pass but the shared LDM build ran as one sequential fill on the calling thread, and the fast rows' encode is too cheap to hide it, so w4 was about equal to w8 on every engaged cell. Emitframe means moved dll32 l1 w8 82 to 115 ms and l3 67 to 116, and dll100 l1 243 to 278 and l3 224 to 291, with process and I/O at about 50 ms and encode-only roughly doubling. `zstd --long=26 -T8`, which restarts LDM per job with no serial build, runs dll32 in about 20 ms and dll100 in about 73 ms, so the engaged class's product is the density axis rather than the wall.

The no-build schedule closed that cost on 2026-09-25. The fast rows' capture drops the shared build and the snapshot ring entirely through `PrefixPlan::SelfFill`. An above-median job takes the snapshot-less `JobSpf::Windowed` and `windowed_ldm_prefill` cold-fills its clamped window span with `ldm_base = start - window`, the non-zero cold re-arm. A below-median job keeps the stock `JobSpf::None` strip fill that the build bands' below-boundary jobs ran. The build's anatomy explains the wall: a solo W26 LDM fill runs about 1.1-1.5 GB/s, so the fill to `stop` was 19 ms on dll32, but each snapshot publish cloned the 8 MiB table into a fresh allocation at about 2.5 ms and the cadence published about 13 of them, which is 52 ms of caller-side build for a 28 MiB prefix, 85% of a 59 ms wall. With the new schedule, jobdecomp means on warm pools moved dll32 fastest w8 61.3 to 31.4 ms (1.95x), w4 66.3 to 44.2 (1.50x, and the w8/w4 ratio flipped from 0.93x negative scaling to 1.41x), dll32 fast w8 36.9 to 35.9 and w4 65.7 to 55.8, and dll100 fastest w8 121.5 to 105.2 (1.16x) with fast 125.4 to 121.5.

Dll100's residual gap against zstd's 73 ms was attributed on 2026-09-26 and is not a bandwidth bound. Jobdecomp means put the LDM fill at 43.5% of summed job time, the encode at 48.2%, the gate replay at 3.0%, the seed scan at 4.8% and the `strip_is_uniform` span scan near 0 from its early exit, while a solo 64 MiB fill runs 1.75 GB/s against the box's roughly 10 GB/s DRAM. The fill is its own gear-scan loop, with `gear_feed` at 32.6% of process samples against the insert pass's 5.6%, and the disassembly spills three checkpoints per 4-byte group at about 7 uops per byte.

The position-pure split scan closed that fill on 2026-09-26. The gear trigger tests the state's top 6 bits, so the state at any position is a function of exactly the last 64 input bytes and every checkpoint value is position-pure. `LdmState::fill` splits spans of 8 MiB or more, the windowed capture's job-start spans, across three scan lanes through `fill_parallel`. Interior lanes enter at the fold of the 64 bytes below their start, the exact serial state there because anything older has shifted out, stage `(split, hash, checksum)` hits, and the joiner inserts in position order with a 16-hit prefetch pipeline (retired 2026-11-20, see the lane-engagement record below), because the stock loop hid the round-robin bucket misses under the next gear batch's compute while a bare joiner serialized at about 23 ns per insert. The result has the same split set, insert order and exit state, with bit-identical tables deterministic in the input alone. The gear loop itself became a whole-loop asm `gear_run` with register-resident checkpoints that exits at the first top-bits-zero checkpoint, while the Rust side applies the floor gate, stages and resumes so the resume reproduces the stock in-group order, moving 1.75 to 2.25 GB/s serial. Locked interleaved A/B medians over jobdecomp walls, six rounds per side: dll100 fastest w8 107.3 to 99.1 ms (-7.7%), w4 143.6 to 110.5 (-23.1%) and w16 106.4 to 98.4 (-7.6%), and dll32 fastest w8 30.6 to 27.9 (-8.8%) and w4 44.0 to 31.9 (-27.5%). Gates were every dll100 and dll32 st, mt and stream frame at w1, w4, w8 and w16 plus the full-corpus `dump --all-levels` byte-identical, `parallel_fill_matches_serial` over tables, cursors, rolling and fed state across restart, continuation and mid-stream `win_base` entries, the asm-versus-serial gear differential, three run-to-run w8 outputs hash-equal, and green debug, release and no-default-features tests. The residual gap against zstd is encode-side, with parse and emit at 48.2% of job time, plus the per-job gate and seed passes at about 8% combined, because the gate replay folds a span-relative stride grid last-writer-wins and the seed scan is a per-span backward walk, neither shareable across jobs without moving bytes.

The lane engagement was re-measured on 2026-11-19 at the far-alive streaming shape, where the idle-core premise fails: every pool job refills a whole-window strip at once, so 16 joiners each spawn 2 helpers, 48 scanners on 32 cores, and the helpers displace the other jobs' own fills instead of using idle cores. `fill` now leases the lanes through the capped `PARALLEL_FILLS` counter, one concurrent multi-lane fill per process, so a lone large-span fill keeps its lanes while a burst's fills run serial. Same-binary cap sweep on the FFI caller shape (dll400 l9 w16, 128 KiB continues, full-size hint): the stock always-lane medians read 1759.8 ms against 1683.8 at the cap, -4.3 percent frame wall, with caps 0 and 2 inside noise of 1 and bulk w4 and w2 flat across every cap. An earlier all-serial probe on the same binary read -5.1 percent on dll400 and -7.4 percent on game-mid, and the w8 stream shape is flat. jobdecomp puts the per-job LDM span at 87.3 to 70.0 ms, -19.8 percent, and the trace-build stream wall at 1668 to 1567 ms. The lease picks a lane count, never a byte: `gated_fill_matches_serial_whatever_the_lease` pins the leased-out and free arms to the serial reference at restart and continuation entries, both spanning past the engagement floor so the lease is queried at each and reached only through the leasing API, the dump ladders at st, stream and mt4, the 120-cell ratio sweep and the stripfill gungraun arms all read byte- and Ir-identical, and the insert-path retunes the round also probed are falsified in the [negative results](../negative/mt-stream.md).

The joiner's insert-run prefetch left with the 2026-11-20 round. The R115 probe's counters read the stock two-line DIST-16 T0 form as a standalone pessimization on this box — its prefetches nearly double the run's L3 fill traffic (1.62M against 0.86M fills per 1.04M-insert run) for +8M instructions, the loop's own misses overlapping well enough without help — so `insert_hits` is a plain insert loop now. Landed evidence: stripfill Ir m12/m24/m48/m64 at -0.91/-0.96/-1.03/-1.30 percent (the parallel-fill arms; m4 and the stream arms flat, the serial fills never carrying the prefetch), a solo 64 MiB strip prefill at 25.2 to 24.0 ms (-4.6 percent of the whole replay), frame walls flat at dll400 and game-mid l9 w16 plus dll400 l9 w8 with every size byte-identical (dll400 73,466,460 B), and the dump ladders empty against the pre-round base. The in-frame read is small by construction: after the lease cap the burst holds about one leased multi-lane fill at a time, and `jobdecomp`'s new `ldm insert run` span (a `job_trace` sub-span of the LDM fill) prices the joiner runs at 0.2 percent of job time on dll400 l9 w16, so the frame-level flatness is the expected reading. The round's other insert-run lever, hash-partitioned bucket-major staging, is falsified in the [negative results](../negative/mt-stream.md) with the [probe record](../bench/probe-r115.md).

### Armed encode attribution

The armed encode's per-event attribution round on 2026-09-26 was measure-only. The reference rebase matters: the CLI's about 71 ms real and 177 ms user wall pipelines I/O on a second thread, and its encode-only number from `-b1 --long=26` is 1945 MB/s, about 53.9 ms at `-T8` and 829 MB/s at `-T1`, so the like-for-like w8 gap is ours 94.8 ms against 53.9 (1.76x) rather than 99 against 73. Jobdecomp on dll100 fastest w8 put parse and emit at 55.7%, LDM fill 32.8%, seed scan 5.9% and gate replay 5.4% of summed job time. Single-thread whole-process callgrind on the dll32 armed l1 cell, using the CLI's own binary on the same input, gave ours 634.7M instructions against C's 589.7M, 1.08x, while the single-thread walls sit at 787 against 1204 MiB/s, 1.53x, so the residue is not raw instruction volume.

Event volumes are at parity or better from a throwaway `enc_counters` build that is not committed. Dll32 armed runs 1.33M pair iterations, 11.96M gap-scan bytes, 5,074 wholesale emits and 545K rep1-chain probes with 18.9K emits, and dll100 runs 6.34M pairs and 21K wholesales. The armed-specific machinery is cold: clamp-at-split 160, coverage drops 0 and invalid wholesale candidates 0 per encode. Positions probed are ours about 2.66M against C's 2.77M. Sequences from both sides' armed frames decoded through the `seq_dump` hook are ours 549,287 at avg_ll 9.48 and avg_ml 51.6 against C's 567,316 at 9.26 and 49.9, so ours emits fewer and lands 0.31% denser at 5,457,152 against 5,474,252. Memory is not the gap either, with perf stat reading ours 9.8M against C's 18.3M L1 misses per run. What remains is matcher-side per-event instructions at about 98 against 71 per probed position, 1.38x, plus a cycles-per-instruction penalty on top. The fast scan loop's top block is again the candidate resolve plus OR-fold at 36 instructions over 1.18M executions, 42.4M instructions and 16.2% of the about 262M scan-side instructions, the exact block whose structural levers of u32 index-space resolve, index and position cursor forms, table geometry, batched probing and unconditional miss-run stepping are falsified in the [matcher negative results](../negative/matchers.md). The armed dll wall is the fast scan's long-standing per-event codegen deficit riding a 2.66M-position event stream, not an armed-path defect, event volume or memory, and it stands as a measured floor.

Measurement notes: the release line table is unusable for block attribution on this file because macro expansion lands 64% of samples at `:0`, so attribution comes from raw addresses plus `addr2line` inline context. `seqstats`' own encode side rides the RecordingMatcher path, which never arms the far-class screen, so its `ours:` line is the stock parse at 1.46M sequences on dll32. Armed-side triples come from emitting our frame with `emitframe --level 1 --workers 1` and decoding that as the `--ref-frame`.

The cold re-arm's byte semantics are exact in one direction. A from-zero fill of the whole prefix is bit-identical to a snapshot adoption by the freeze-continuation equivalence, so sources whose window covers the source, with `ldm_base == 0` everywhere, keep their earlier bytes. This was verified on dll32 l1 and l3 at w4 and w8, all corpus MT cells and the full single-thread ladder dump. A mid-stream re-arm at `ldm_base > 0`, as in dll100's late jobs, is not bit-exact. Usable candidate sets match because entries past the window edge die on the distance filter and the round-robin holds the newest inserts either way, but two equal-length bucket hits resolve by slot order in `generate`'s first-longest tie-break and the fresh round-robin start reshuffles it. Measured dll100 fastest +1291 bytes (+0.005%) and fast +244 bytes (+0.001%), with the first divergence at the first mid-stream job's output. It is deterministic in the input alone because no scheduling input exists without a shared build. A whole-prefix fill per job would restore bit-exactness but scales with the start past the window, so it was rejected.

Gates for the capture landing were a 120-cell ratio sweep and 30-file full-ladder dump byte-identical against the base build, with every corpus shape screening out: json, text, skewed and zeros at the alphabet bar, and random at the 1 MiB twin reject, so random's MT cells pay the same 4% to 5% screen tax its single-thread cells took. Single-thread cells stayed byte-identical with dll32 and dll100 l1 and l3 at w0 equal sizes. Armed frames are run-to-run deterministic at w4, w8 and w16, roundtrip through the libzstd CLI, and passed a 64-round corruption smoke on all four engaged cells. Tests `fast_row_midband_capture_arms_and_random_stays_stock` and `fast_row_fullband_capture_engages_on_geometry` pin the armed W26 descriptor, single-thread proximity, the random stock header, mt4 equal to mt8, and the geometry arming against the head screen. The no-build schedule re-ran the gates plus `fast_row_fullband_capture_self_fills_midstream_jobs`, which pins the mid-stream self-fill's determinism, roundtrip and far-class retention.

Residues: the pledged stream MT rides the capture since `FastCapture` in `encoder_mt` ported the SelfFill schedule, byte-identical to bulk MT at every worker count, and the unpledged single-thread entries arm the same screen on a staged 4 MiB head with no declared length and bodies equal to the pledged armed frames. The unpledged stream MT entry was the remaining stock path because the Growing grid needs its own capture schedule. Dll100's self-fill wall is broken because the position-pure split scan parallelized the fill with byte-identity by construction, with no shared build, waits or re-arm, while the tie-break finding stays binding for any re-arm-based schedule, which the split scan does not need.

### Armed segment-state residency

The armed fast rows kept their segment state, the candidate slice, the cursor and the win flag, as scan locals whose live ranges crossed the gap-scan back edge, and that register-saturated loop paid their spills per event. The state is now memory-resident driver fields, `ldm_i` and `ldm_won`, written at each scan entry, consumed at its exit and never live across blocks. Only the segment bound, `end` in the fast loop and `seg_end` in the dfast loop, crosses into the scan body; the candidate re-reads at the segment boundary, and the loop's raw table stores stop LLVM from hoisting the fields back into registers. The `LDM = false` instantiation folds every access away.

Results on armed dll100 single-thread callgrind: the fastest scan moved 1,350.7M to 1,297.1M instructions, -4.0%, the whole encode 2,947.8M to 2,894.2M, -1.8%, and the dfast scan 1,760.6M to 1,750.2M, -0.6%, with every other function's count bit-equal, so the trajectory is identical. Dll100 and dll32 frames at l1 and l3 are md5-identical, and the st and stream corpus dumps are byte-identical. The corpus gungraun A/B reads the fast and balanced groups bit-stable on every shape; the fastest tier's dense body re-rolled its allocation and reads json +1.42% instructions at text +0.28% and skewed +0.10%, with both wall guards flat, json single-thread 636 against 635 MiB/s and mt8 3615 against 3616, because that cell is mispredict-bound. The locked interleaved wall reads dll100 fastest 503 to 513 MiB/s single-thread and 501 to 509 stream-mt8, and the dll100 fast cells sit inside their noise band at 438 to 433 and 446 to 444.

### The armed per-event residue decomposed

The armed dll100 fastest row's 98-against-71 per-probed-position residue decomposes per component from `--dump-instr` with per-address inline attribution. Per encode: the scan function 1,350.7M instructions against C's 810.7M, the LDM gear feed 458.8M against 388.7M, candidate generation 262.7M against 234.4M, the covered fill 245.1M against C's 42.8M `ZSTD_fillHashTable`, sequence encode 267.5M against 276.5M with ours ahead, and the whole encode 2,947.8M against 2,107.9M. An earlier reading of this dump put the extend loops at 600.0M instructions, 44.4% of the scan, and a 7.5x extend-byte volume against C. Both figures were attribution artifacts: the per-address buckets folded the scan macro's `:0` lines and the inlined emit helpers into the extend label. The counter build below is the ground truth, and the scan's real split is the loop body itself at about 635M over resolve, prefolds, stores and backward extension, the hash helpers at 228M, the inlined emit and chain helpers at 133M, and the extend compare loop at 206M.

A throwaway `enc_counters` build recorded every extend call site's volume directly (fastest: rep-probe, both hash positions, the armed second-position rep, the offset-2 chain; dfast: the rep pre-probe, seed, long, short and upgrade probes, the offset-2 chain). On armed dll100 fastest single-thread the forward extends compare 83.8M bytes per encode, 74.3M at the scan sites plus 9.5M inside `rep1_chain`, over 3.69M extends, and the asm compare loop carries 205.5M instructions, 15.8% of the scan. The fast row reads 90.3M bytes over 3.95M extends. C's extends compare about 89-104M bytes at 77.9M instructions, so the byte volume sits at parity and the deficit inside the extends is per-call cost: 2.45 instructions per byte against `ZSTD_count`'s 0.9, because our extend mix skews short (a 23-byte mean pays the two-copy entry stub and the tzcnt exit per call) while C's parse concentrates the same bytes in longer runs.

The counter build also settles the waste split. The emission clamps every armed extend at the segment end, and 43.0M of the 83.8M compared bytes per encode sit beyond that clamp on both armed rows, computed and thrown away. The waste concentrates at the rep-probe site, 76% of its volume: the far rep distances, the 2^26 bucket that wholesale LDM emissions push into the repcode history, extend through megabyte twins while the emission stops at the gap end, and the 16 KiB-or-more tail, 283 extends on the fastest row, carries nearly the whole mass. The scan's hash sites are already tight, their waste under 1M bytes, because a gap-scan hit near the segment end cannot run far. Json and text controls read zero waste on their stock instantiations, and text's 17.1M rep0 extend bytes per encode concentrate in 131 MB-scale runs that are the frame's payload emissions, which kills any unconditional extend cap as a form. Same-distance re-extension, the memoization premise, covers 0.0% of scan-site extend bytes on both rows (the newest-wins table serves a fresh distance per hit) and 34% only inside the offset-2 chains, and losing candidates extend short, so loser-side early-outs have nothing to harvest. Both levers are recorded in the [matcher negative results](../negative/matchers.md).

### Gap-bounded extension

The waste cut is byte-identical by construction: `extend_match_gap` in `match_generator/hash.rs` folds the clamp into the compare loop, so the returned length is `min(lcp, cap)` exactly as the caller's old `ml.min(gap)` computed from the full extend, and the bytes past the cap are never read. Every armed extend site adopted it — the five fast-loop sites under the `$ldm` instantiation with the same gap expressions the clamps used, the five dfast sites against `seg_end`, `rep1_chain` for all callers (its clamp was unconditional, and single-segment callers pass the window end where the cap is a no-op), and `rep_chain` under its `CLAMP` generic. The stock instantiations keep the unclamped call, so corpus bytes and codegen there stay put.

Results on armed dll100 single-thread callgrind: the fastest scan moved 1,348.3M to 1,292.5M instructions, -4.1%, the whole encode 2,981.9M to 2,926.1M, -1.9%, and the dfast scan 1,765.2M to 1,719.9M, -2.6%, with every other function's count bit-equal, so the parse trajectory is identical. Dll100 and dll32 armed frames at both tiers are byte-equal at w1, w4, w8 and w16, the full-ladder bulk and stream dumps are byte-identical, and the extend differential test gained the gap form against the clamped plain form at every cap regime. The corpus gungraun A/B reads the fast group faster everywhere (json -0.87%, text -0.74%, skewed -3.47%, random and zeros bit-stable); the fastest tier's dense body re-rolled its allocation and reads json +0.74% instructions with the other four shapes flat, the same re-roll class the segment-state landing took at +1.42% with flat walls. The locked wall A/B moved dll100 fastest bulk single-thread from 500 to 512 MiB/s, +2.4% median, its stream cell +1.0% with stream-mt8 flat at 898 in its noise band, and dll100 fast +0.2%, with the json fastest single-thread and mt8 sentinels flat and the 120-cell ratio sweep diff clean.

The remaining extend residue after the cut is per-call cost, about 150M instructions for 41M bytes on the armed fastest row, twice C's instruction count on half its byte volume. The candidate levers are a cheaper short-extend entry path and widening the compare step, both inside the falsified per-step-cost framing, so the extend axis is closed at this geometry and the scan's deficit against C sits back in the loop-body machinery.

### Tree and opt rows

Rows 13-15 take the far class exactly as `ZSTD_ldm_blockCompress` does for the lazy family. Each long-distance candidate is emitted wholesale at its split, and the lazy loop parses only the literal gap ahead of it, bounded like C's per-gap compressor call with `finder.block_end_idx` retargeting per segment. Match extensions, the lazy walk and the offset-2 chain stop at the gap end. The seam carries C's `ZSTD_ldm_limitTableUpdate`, so the lazy tables catch up at most 512 bytes behind an emission and the candidate's interior stays unindexed. A block with no candidates is one segment, the stock parse, byte-identical, including row 9's frozen head because it runs with empty sequences and never counts quiet. Results on the regenerated corpus: dll32 single-thread moved 5,302,808 to 4,236,108 (-20.1%) at 4.2 to 52 MiB/s and dll100 single-thread moved 22,690,080 to 19,595,747 (-13.6%) at 3.8 to 28 MiB/s, within 0.02% of `zstd -13 --long=26` at 19,591,714 and about 6x to 7x the tier's chain-only speed. Whole-encode scanned bytes on dll32 moved 241G to 6.7G. Dll32 MT stayed frozen at the Job bar, dll100 mt4 moved -4.8%, and corpus cells stayed byte-identical except the l13 window descriptor byte. Skewed.best paid 5% wall for code layout around the segment scaffolding and 2% more instructions, while json and text stayed flat. The depth-0 price-competition alternative was falsified at 2.1x slower and sparser, so price competition stays in the opt parser, which visits every position anyway.

The DUBT landing on 2026-09-14 measured streaming json.best stream-mt8 at x0.93 ahead of zstd, from x3.31, and stream single-thread at x1.69 from x4.05, with numeric ladder json l13, l14 and l15 at 6.25, 6.31 and 6.31. Levels 1, 3, 9, 17 and 19 stayed byte-identical under the dump gate, and the ASAN fuzz run on the new finder found only a pre-existing fast-tier overread, fixed right after and recorded in the [encoding pitfalls](../pitfalls/encoding/memory-safety.md). Current columns are in the [matrix](../bench/matrix.md).

### Deep-row windowed MT LDM

The btlazy rows' MT jobs carry the far class over their whole window since R88 (2026-11-01), closing the per-job LDM restart the R85 grid left open. The engagement is `mt::deep_ldm_band`, one canonical predicate shared by the bulk dispatch and the pledged stream core: the row's own clamped window through `MatchGeneratorDriver::deep_ldm_window` (a btlazy row with LDM on, a kept reach and a window at least the mid-size bar), the `ldm_head_parses` collision screen over the first block, and every mode but an explicit Disable. An engaged job widens its match window to that window while the DUBT tree keeps its reach-tail strip, and takes the snapshot-less `JobSpf::Windowed` prefill: the tree side runs `prefill_job_strip_chain` exactly as a stock job's, and `windowed_ldm_prefill` cold-fills the LDM state over `[start - window, start)` with the gate-probe replay over the same span. This is the fast rows' SelfFill schedule on a row whose parse dwarfs the fill, so nothing is shared and nothing waits, and the frame bytes stay a pure function of the input at the R85 pinned grid. The window span's seed scan is skipped: the btlazy parse never reads the job-start seed offset, so the backward walk bought nothing there.

The job-split far class rides the same distance-filter equivalence the fast rows landed. A job starting inside the window fills its whole frame prefix from zero, which is bit-identical to what the frame-continuous parse holds there. A job starting past the window cold re-arms at `ldm_base > 0`: the usable candidate sets match, the fresh round-robin start reshuffles equal-length tie-breaks, and the result is deterministic in the input alone without any scheduling input. The pledged stream's jobs fill view-relative spans that restart at zero, and the split set, insert order and candidate distances are position-pure, so the pledged stream matches the bulk frame byte for byte on the class at every worker count.

Results on the engaged cells, matrix sizes with checksums off: dll100 best bulk-mt8 moved 22,328,775 to 20,515,629 (-8.1%), +4.7% over single-thread's 19,589,827 where the stock grid read +14%, against libzstd-mt8's own +5.1% mt penalty. Dll32 best bulk-mt8 moved 4,951,968 to 4,242,823 (-14.3%), +0.27% over single-thread. The wholesale emissions also cut the whale compares: the matrix's bulk-mt8 ceiling moved dll100 best 45 to 57 MiB/s and dll32 best 59 to 79, and the pledged dll100 best stream moved 2.50-2.70 to 1.95-1.99 s wall through emitframe. W4, w8 and w16 are byte-identical on both files, run-to-run deterministic, and the pledged stream equals bulk at every measured worker count. The unpledged stream cells and every corpus cell keep their bytes: the growing grid keeps the stock per-job model, and the five corpus shapes all fail the collision screen.

## Small-input rows

Libzstd keys its whole cParams table on srcSize through `ZSTD_defaultCParameters[tableID]`, switching at 256, 128 and 16 KiB. Our rows never did, which was the second mechanism of the small-payload ratio gap: text read +7.5% to +13.7% at levels 1 and 9 over 1-64 KiB, as described on the [encoding page](encoding.md). The landed policy is gated on a declared length through `small_src`, never on an unknown-length stream, and where noted on a content screen.

Levels 9 and 10 swap to `btlazy(17, W128K, bt_knobs(5,16))`, which is libzstd's btlazy2 row for its 16 KiB table. Our chain's newest-first selection accepts nearer, shorter candidates where the tiny window makes the tree's full coverage cheap, and DUBT measured strictly smaller on every class: text 16 KiB -282 bytes against the chain, json -107, skewed +9. Since 2026-09-28 the swap is a head verdict through `SmallSrcRow`, with a bar of 48 distinct bytes over an 8 KiB `sampled_distinct` sample, because the 64K-128K band measured the row at 2x to 4x the per-position cost for none of that size on low-alphabet classes.

The row matcher in the lazy band takes `min_match 4`, as libzstd's small-src rows run searchLength 4 through the lazy family. Dfast keys its short table on 4 bytes for wide-alphabet frames through the dictionary rows' MM4 instantiation, which adds no codegen, while structured frames keep the 5-byte hash because their 4-byte candidates are net-negative at json 4K +8 bytes and skewed 16K +255 under 4. The fast row's dense bars use the `SMALL_WIDE` instantiation: accept `ml >= 4` and grow the miss step one per 128 missed bytes, matching libzstd's small-row scan density, because the stock `ml >= 6` and `miss>>2` are large-input tunings. The bars must be compile-time per instantiation, since runtime-variable bars cost text-16K fastest 22% wall. The DUBT tree hash drops to 4 bytes for wide-alphabet small frames through the btlazy bridge.

The alphabet screen `small_dense_wide` splits the classes at 640 strided samples or fewer. Text's 66-99 distinct symbols take the dense forms, while json's 38-39 and skewed's 16 keep stock. It runs two passes: a 128-sample narrow exit at 20 distinct or fewer and a 512-sample decision at 42 or more, with classes reading 16, 32-39 and 46-62 and margins of at least 3 down to 1 KiB windows. The verdict is cached per window identity for pooled repeat calls. Since 2026-09-23 the fast and dfast sites read it through `win_small_wide_fast`, which also joins windows of 4 KiB or less under `SMALL_DENSE_TINY_MAX` whatever their alphabet, minus the narrow exit. The cold start dominates tiny frames, so every-position probing wins there: json 1-3 KiB fast rows save 7-17 bytes, dfast saves 7 at 1 KiB and 4 KiB is byte-neutral, while the structured-class exclusion stays for 8 KiB and above, where json 16K costs +170 bytes and 64K +1051 under the bars. The btlazy tree-hash site keeps the strict verdict because the join's 4-byte tree dilutes json's head parse, costing 2K l9 +7 bytes. A replacement row constructor must re-set `small_src`, because the l9 and l10 btlazy swap returned a fresh row with the flag defaulted off and silently disarmed the tree-hash screen, caught as +115 bytes on text-16K l9.

The level 9 and 10 swap later became a head verdict. A 2026-09-27 pass flipped the whole small-payload level-9 band from ahead at x0.54-0.90 on 2026-09-19 to behind, json at x1.39-2.04 and text at x1.65-2.78, worst at 64K, and a bisect pinned it on this swap alone: json-64K l9 fell from 184 to 54 MiB/s at the early row while zstd's 111 stayed flat, and the skew persisted through the intervening range. A two-axis calibration over 5 shapes, 1K to 128K and l9 and l10, with both rows, sizes through `zstdx -c` and solo speeds, put the swap's size wins exactly on the wide-alphabet side: text -42 to -1596 bytes, with l9 64K at -978 and 128K at -1596, dll32 -19 to -3389, with 64K -557 and 128K -3389, and random plus or minus zero. Skewed loses +5 to +792 bytes, at 64K +188 and 128K +792, and speed runs the other way at 41 to 4411 MiB/s, a 107x difference. Json is noise-level at -89 bytes at 64K best and +21 at 128K.

The verdict reads `sampled_distinct` over the first 8 KiB of the frame head, about 2048 samples whatever the span, against a bar of 48 distinct. Json's 38-39 and skewed's 16 stay stock, the chain row at level 9 and the row matcher at level 10, while text's 66-79, dll32's 108-213 and random's 251-256 keep the swap. The driver resolves the verdict at its first matching entry through `resolve_small_src_row`. The band's frames are a single block, so the window holds the whole head there. The flip re-applies the level and re-derives the strategy-keyed frame state through `strategy_phase_reset`, covering the deferred DUBT-stale clear, the btlazy step phase and the head lifecycle. Every frame starts at the swap default of `SmallSrcRow::Btlazy`, so every pure `(level, shape)` query and any frame whose head never reaches a matching entry keeps the earlier bytes, and the header window is verdict-invariant because both rows clamp to the source's log. Dictionary frames never resolve because their window head is dictionary content, and `load_dictionary` cancels the pending verdict. Speeds after the gate read json l9 at x1.13, 0.95, 0.64 and 1.09 for 1K, 4K, 64K and 1M, where 64K was x2.04, and text l9 at x1.726, 1.475, 2.777 and 1.084, with text-64K l9 at 14808 bytes, -0.9% against zstd-9. Gates were a byte-identical 120-cell sweep at +8.69% geo-mean with the worst cell unchanged, green workspace tests in debug, release and no-default-features, and the small-payload A/B re-run.

The level-9 row's wall was priced per span on 2026-12-07 (R132) on the warm pooled bulk `compress_with` path, checksums off, against zstd-9 on the same slices. Our text band reads x1.722, 1.465, 1.178 and 2.737 at 1K, 4K, 16K and 64K, and the same shape at level 3 reads 1.179, 1.030, 0.965 and 1.083, while json l9 reads x0.69 at 64K and x0.98 at 1K: the excess is the level-9 row's parse, not the payload size, and not the per-call fixed costs. Perf sample shares of our text-64K l9 encode: the parse (`find_best_inner` 75.8, `run_block_lazy` 11.2, `count_from` 7.9) at 94.9%, emit (`encode_sequences` plus the bit-writer stream) 2.0%, entropy builds (FSE, Huffman, description, histograms) 1.5%, the DUBT-stale clear 0.3% and pool reset with `apply_level` 0.15%. On the reference's encode side the row matcher and its lazy2 driver carry 87.6%, its FSE build 6.5% and `ZSTD_encodeSequences` 3.4%, so the two encoders agree on the shape of the call and differ only in the class of the parse: libzstd's 128 KiB column runs lazy2 over the row matcher at l9 where this band keys 9/10 to R8's btlazy2 tree whatever the span. The 1K end carries the same split (parse 70%, entropy 12%, emit 3%, the head alphabet verdict 5.5%), and the fixed costs price at under one percent of a 64K call, so the recorded 60-90 ns per-call class is not involved.

Two substitutions were priced and refused on the size axis. Above the 16 KiB column boundary, the reference's own row (the row matcher at searchLog 5, rowLog 5 and searchLength 4) moves text-64K l9 from x2.741 to x1.402, but text grows +642 at 64K and +932 at 128K against the tree, which is +3.3% and +3.6% over zstd-9 against the cell's -0.9% and -1.0%, and the wide-alphabet dll cells grow +161 to +3282, dll-128K reading +9.2% over the reference against the tree's -0.3%. The reference's column knobs ported onto the chain row (searchLog 5, chainLog 16, searchLength 4) read x1.251 and +726 at text-64K, and the ladder's own row 9 chain reads x0.718 at +978, the R27 calibration's stock-row side. Every alternative therefore leaves the cell's recorded size class, and the swap row's per-position cost stays accepted as the wide-alphabet class trade: the level-9 small band is floor at x2.74 on text-64K, carried entirely by the tree's parse; the 16K cell already sits at x1.18 and the level-3 row at x1.08.

The small-payload residue's json l9 1K and 4K cells sat at x1.13 and 0.95 with the exact sequence-selection arm still active on the band, and on the stock chain row its measured size delta is ±1 byte. On 2026-10-17 the row-conditional exemption landed. `compress_fastest` resolves the pending verdict before taking the frame's entropy state through `Matcher::kept_stock_small_src_row`, which reports after resolving, and the exact arm's 128 KiB-or-less band is a single block, so the window holds the whole head at both sites and the early resolution is verdict-identical. It downgrades `SeqCostMode::Exact` to `Stock` when the verdict kept the stock row, because the arm's three-way comparison is per-block fixed work that dominates exactly the per-call-bound 1 KiB cells. Firing was verified by probe, with json l9 and l10 narrow cells exempt and text or wide cells and l6 or l12 not. Json l9 and l10 1K moved +5.8% and +4.0% absolute at 139 to 147 and 98 to 102 MiB/s in the interleaved small bench with the zstd control at ±1.4%, and 4K-128K stayed flat because the work amortizes. Sizes stayed byte-identical on every corpus slice from 1K to 128K across json, skewed and text at l9 and l10 because the arm's choice coincides with the heuristic's on this corpus, and the ±1-byte class from the earlier fixtures remains the trade. Gates were a byte-identical full-ladder dump, with the 32 MiB corpus outside the band, 301 and 300 tests, and libzstd roundtrips on the exempted cells.

The policy's ratio results, in per-mille against the zstd CLI on slices at offsets 0 and 1M, moved text l1 +101 to +143 to -8 to -25, text l3 +14 to +26 to 0 to +1, text l9 +85 to +102 to -10 to +5, and text l19 +1 to +23 to 0 to +11. Json 16K-64K at l1, l3 and l9 already sat at parity or winning and stays there, with l9 at -38 to -86 per mille, and skewed is unchanged. Residues are json l1 at 1-4K, +29 to +112 per mille from the entropy-side tail, and text 1K l19 at +9 to +11 per mille. Speed keeps json and skewed within 2%. Text l1 pays the dense scan's density at -17% to -22% wall, the same per-position coverage libzstd's small rows buy ratio with, and text-1K l3 pays 7.5% for the MM4 short hash. Calibrations that lost are in the [matcher negative results](../negative/matchers.md). The 2026-09-27 pass kept the ratio wins but inverted small-payload speed: the level-9 band went from ahead to behind with json at x1.07-2.04 and text at x1.08-2.78, worst at 64K, and level 1 slid at 1K-4K and text-64K. Attribution candidates were recorded as the small-frame entropy tails and the mid-band pre-header far-class screen, both per-call costs on exactly this band; the 2026-11-04 decomposition priced them and closed the band as floor at the current shape, the component table in [encoding](encoding.md). Current cells are in the [snapshot](../bench/snapshot.md) small-payload table, and the row is tracked as todograph item 4 (`todograph show 4`).

### The balanced row's per-symbol split

R131 lane N decomposed the balanced cells (jsonreal.balanced x1.09 and textreal.balanced x1.30 behind libzstd) at the row path's own level with whole-program callgrind (`--dump-instr=yes`, `--cache-sim=no`, one `prof enc 9 1` pass per binary) on 8 MiB slices of `bench/corpus/jsonreal.raw` and `textreal.raw`, plus throwaway counter builds of both sides on the same pass. Level 9 runs the balanced row's row-storage twin on both real shapes: `balanced_store` samples 76 distinct bytes in jsonreal's and 82 in textreal's first 8 KiB, above the 48-symbol bar, so both take `BalancedStore::RowHead` (the row twin plus the tree's cold-start head over the frame's first `HEAD_LIMIT` = 1.125 MiB). The libzstd side is 1.6.0 built from the `zstd-sys` 2.2.0 sources at `-O2 -g` behind a five-line `ZSTD_compressCCtx` harness; its level 9 resolves to `ZSTD_compressBlock_lazy2_row` over `ZSTD_RowFindBestMatch`, so the two sides run the same row storage over the same bytes.

The counters, one relaxed atomic per event, print after the pass on both sides:

<!-- prettier-ignore -->
| event, 8 MiB slice l9 | jsonreal zstdx | jsonreal libzstd | textreal zstdx | textreal libzstd |
|---|---:|---:|---:|---:|
| row searches | 671,431 | 965,026 | 2,409,498 | 2,860,626 |
| tag-mask bits consumed | 5,274,309 | 5,881,623 | 23,775,376 | 25,654,160 |
| candidates collected | 5,264,216 | 5,840,092 | 23,761,880 | 25,567,091 |
| candidates verified | 5,263,488 | 5,838,918 | 23,761,719 | 25,566,826 |
| beat-check hits (full extends) | 734,456 | 879,295 | 3,249,976 | 3,731,110 |
| table positions inserted | 6,669,806 | 6,509,121 | 8,794,417 | 8,380,668 |

The per-symbol split of the same pass (Ir, targets' whole encode first):

<!-- prettier-ignore -->
| symbol, 8 MiB l9 | jsonreal zstdx | jsonreal libzstd | textreal zstdx | textreal libzstd |
|---|---:|---:|---:|---:|
| whole encode | 746,791,301 | 644,377,436 | 2,249,053,379 | 1,755,489,454 |
| row search (`row_search_cap` + `row_search` + `row_match_mask`) | 232.9M | 515.7M (`ZSTD_RowFindBestMatch`, mask, hash cache and prefetch inlined) | 980.7M | 1,439.9M |
| covered fill (`RowEmit::emit`, `rep1_row`) | 80.9M | — (fills ride the search symbol's update) | 127.2M | — |
| row inserts plus entry pack | 29.7M | — | 48.1M | — |
| row hash | 23.4M | 57.6M (`ZSTD_hash5`, its own inlined copies) | 49.8M | 74.9M |
| row prefetch | 6.8M | 27.0M | 28.5M | 36.4M |
| driver scan body | 98.0M | 56.1M plus 9.8M (`ZSTD_compressBlock_lazy2_row` and its `fpDistance`) | 333.6M | 164.8M |
| DUBT cold-start head (`find_best_inner`, `run_block_lazy`) | 158.3M | absent | 391.5M | absent |
| head catch-up fill | 26.0M | absent | 26.0M | absent |
| entropy emit | 28.6M | 39.7M | 91.3M | 117.9M |

Per event the row matcher is at or below libzstd's cost: 392 Ir per search and 50 per verified candidate on jsonreal against 534 and 88, and 439 and 44 on textreal against 503 and 56 (our search symbol carries the extend, libzstd's `ZSTD_count` sits outside its search symbol at 71.9M and 236.6M). The whole-encode excess is the cold-start head: 184.3M on jsonreal (24.7% of the encode, 158.3M of tree plus 26.0M of catch-up fill) and 417.5M on textreal (18.6%), where libzstd runs no head. The head is a class verdict's ratio buyer, and the shape that pays for it is the generated `text` shape (+2.53% size without it; the real textreal and jsonreal cells read +0.080% and +0.058%, corrected in the head's own section below), so the balanced row's wall gap is not removable volume inside the row body.

The one fixed per-search cost the split still named is the candidate buffer's initialization. `row_search_cap` opened with `[0u32; CAND_CAP]`, a 64-256 B stack store per search that no read touches: phase 1 writes slots `[0, n)` and phase 2 reads exactly that prefix. The landed form builds the buffer out of `MaybeUninit` slots, writes each admitted candidate with `MaybeUninit::write`, and reads the prefix back as a `u32` slice through `from_raw_parts`, with the write-before-read invariant stated at both ends. No arithmetic changes, so the output is byte-identical by construction and measured: `dump --all-levels` over 42 frames and `dump --stream --all-levels` over 168 diff empty against the 28caeeae baseline, and the suites are green.

Whole-encode Ir on the same slices and pass: jsonreal 746,791,301 to 741,741,039 (-0.68%) and textreal 2,249,053,379 to 2,229,373,782 (-0.87%). The locked position-balanced interleaved A/B, eight rounds a side on 32 MiB `jsonreal.raw` and `textreal.raw` at level 9 (three and two encode iterations per round): jsonreal.balanced 198 to 199 MiB/s, median x 0.9951 with six of eight rounds at or below 1.000, and textreal.balanced 57 to 57 MiB/s, median x 1.0000 within a 0.91-1.06 round spread. The cut is below the wall's resolution, so it lands on the instruction count with the wall flat, the same shape as the fastest tier's emit split.

The first form of the same change, reading the prefix back with `for i in 0..n { cands[i].assume_init() }`, cost 767,780,697 (+2.81%) and 2,346,594,470 (+4.34%): the index loop kept the bounds check and the per-slot load, which outran the removed zeroing by 3-4x. It is recorded in the [matcher negative results](../negative/matchers.md) with the register re-roll note.

### The balanced row's cold-start head: priced and cut

R132 lane B priced the `BalancedStore::RowHead` head that the R131 lane N split left as the balanced cells' whole excess, then cut it. Method is the round's: whole-program callgrind (`--dump-instr=yes`, `--cache-sim=no`, one `prof enc 9 1` pass per build) on 8 MiB slices of `bench/corpus/jsonreal.raw` and `textreal.raw` at level 9, with the head's DUBT events counted in a throwaway `--features scan_census` build on the same pass. The head parses the frame's first `HEAD_LIMIT` = 1.125 MiB (1,179,648 B, nine 128 KiB blocks) through the btlazy2 driver at `HEAD_KNOBS = bt_knobs(4, 20)`, then hands the whole span to the row tables through one `catch_up_insertions` pass. The pricing build reads the head's block pass at 180.2M Ir on jsonreal and 408.1M on textreal, i.e. 152.8 and 346.0 Ir per byte of head span (the `find_best_inner` plus `run_block_lazy` self sums at 162.2M and 392.0M reproduce the R131 lane N figures of 158.3M and 391.5M; the inclusive form below adds the inlined count primitives and the seq emit).

<!-- prettier-ignore -->
| head phase, 8 MiB l9 | jsonreal Ir | jsonreal Ir/B | textreal Ir | textreal Ir/B | share json | share text |
|---|---:|---:|---:|---:|---:|---:|
| DUBT search (`find_best_inner`, inclusive) | 145.1M | 123.0 | 329.8M | 279.6 | 70.4% | 76.0% |
| S4 fill (`fill_range`, inlined) | 13.6M | 11.5 | 17.3M | 14.7 | 6.6% | 4.0% |
| block driver plus seq emit (self) | 17.3M | 14.7 | 49.0M | 41.5 | 8.4% | 11.3% |
| head pass total (9 blocks, inclusive) | 180.2M | 152.8 | 408.1M | 346.0 | | |
| handoff (`catch_up_insertions`) | 26.0M | 22.0 | 26.0M | 22.0 | 12.6% | 6.0% |
| head plus handoff share of the encode | 206.2M | | 434.0M | | 27.4% | 19.1% |

The census prices the search share per event. The head runs 119,667 searches on jsonreal (one per 9.9 B) and 398,209 on textreal (one per 3.0 B) at 2.81 and 3.48 descent compares per search (mean compare 22.9 and 7.7 B), 2.43 and 2.12 unsorted-walk steps and 1.44 and 1.12 batch-sort descents per search, over 1.06M and 0.78M filled positions. The third and fourth rows are what any parse of those bytes pays, so the head-specific work is the search plus the fill plus the handoff, and two of the three documented forms are bounded by this table before any code moves: the fill is already lazy (bounded by the last search position) at 11.5-14.7 Ir per byte, and the handoff is one dense scan-equivalent row fill at 22.0 Ir per position. Sharing the row's history cannot remove either insert, because the tree's `hash5` heads and the row's `row_hash_at` buckets are different tables, so a fused pass saves only the loop overhead on top of the same stores; an ablation that drops the handoff entirely (bytes change, pricing only) moves the encode by -15.8M on jsonreal and -46.2M on textreal, of which the 26.0M symbol is the direct term and the rest is the knock-on parse difference. The measured split therefore names the search: 70-76% of the head is the tree's per-search volume at the ratio-pinned S4 depth, whose per-event codegen is the R131 lanes B and F class and is not reopened here.

The landed form is the class cut, not a parse change. `BalancedStore::RowHead` keeps its alphabet bar and its own `RowAttempts::Stock` budget, but `balanced_row_params` now resolves the band through `BALANCED_ROW_HEAD_COLD_START = false`, which drops the `with_head` parameter for the band alone: those frames parse the head span with the row twin, whose history the scan builds itself. The head's code (`HEAD_LIMIT`, `HEAD_KNOBS`, `head_eligible`, the btlazy bridge and the handoff) stays in place behind that one const, so a future band policy is a one-line re-key, and the row-9 chain ladder entry keeps its runtime `HEAD_SYMS_MIN` gate untouched (the same 48-symbol bar as the storage verdict, so its flag stays inert on the class it serves).

Whole-encode Ir on the pricing slices: jsonreal 752,600,447 to 629,813,400 (-16.31%) and textreal 2,268,735,058 to 2,092,916,293 (-7.75%). Single-shot `prof enc 9 5` reads on the same slices move 148 to 205 MiB/s and 49 to 63. The locked position-balanced interleaved A/B (eight rounds a side, one pinned core, three and two encode iterations per round, exclusive machine lock; `prof enc` seconds, ratio = new/base per round):

<!-- prettier-ignore -->
| cell | base median | new median | median ratio ±MAD | speed |
|---|---:|---:|---:|---:|
| jsonreal.balanced | 0.488 s | 0.445 s | 0.9065 ±0.0084 | x1.103 |
| textreal.balanced | 1.140 s | 1.056 s | 0.9357 ±0.0210 | x1.069 |
| json.fastest (control) | 0.144 s | 0.144 s | 0.9966 ±0.0104 | flat |
| dll100.fastest (control) | 0.577 s | 0.565 s | 0.9930 ±0.0096 | flat |
| dll100.balanced (control) | 0.659 s | 0.663 s | 0.9993 ±0.0149 | flat |
| json.opt (control) | 3.843 s | 3.937 s | 1.0210 ±0.0293 | see below |

The `json.opt` control shares no code path with the change (level 17 never sets `dubt_head`) and is the only cell whose median leaves 1.00: a first session read 1.0649 ±0.0834 and a re-run 1.0210 ±0.0293 over the same eight-round shape, with rounds spanning 0.88 to 1.24, so the reading is the slowest cell's drift and the placement lottery at this machine's three-lane load rather than the swap. The two fastest cells and both dll100 controls are flat. The wall conversion again trails the instructions: jsonreal's 16.31% Ir cut buys 9.4% of wall and textreal's 7.75% buys 6.4%, because the removed DUBT walk is the latency-tolerant path.

The ratio is priced per cell, and the names are load-bearing: `text` is the generated source-tree tile shape (`bench/corpus/text.raw`) and `textreal` the real English-prose payload (`bench/corpus/textreal.raw`). Sizes are the `ratio` sweep's one-pass cells on the 32 MiB payloads (ours first, against the same zstd 1.6.0 reference on both builds):

<!-- prettier-ignore -->
| cell, balanced | base B | new B | delta | vs zstd |
|---|---:|---:|---:|---:|
| jsonreal.bulk-st | 2,828,334 | 2,829,985 | +1,651 (+0.058%) | -9.915% to -9.862% |
| jsonreal.bulk-mt4 | 2,852,298 | 2,853,955 | +1,657 (+0.058%) | -9.835% to -9.782% |
| jsonreal.stream-st | 2,828,337 | 2,828,988 | +1,651 (+0.058%) | -9.974% to -9.922% |
| textreal.bulk-st | 10,379,907 | 10,388,175 | +8,268 (+0.080%) | -0.603% to -0.523% |
| textreal.bulk-mt4 | 10,434,286 | 10,442,320 | +8,034 (+0.077%) | -0.179% to -0.102% |
| textreal.stream-st | 10,379,910 | 10,388,178 | +8,268 (+0.080%) | -0.627% to -0.548% |
| text.bulk-st | 87,231 | 89,436 | +2,205 (+2.528%) | +1.653% to -0.853% |
| text.bulk-mt4 | 87,247 | 89,452 | +2,205 (+2.527%) | +1.664% to -0.842% |
| text.stream-st | 87,234 | 89,439 | +2,205 (+2.528%) | +1.706% to -0.802% |

The open stream-mt cells of all three shapes are unchanged: the stream MT side runs no storage substitution, so it never carried the head (todograph item 42). The full 120-cell sweep's geometric mean over the zstd reference moves +9.51% to +9.45%, i.e. -0.06 points, and the swept cells are exactly the three `text.balanced` ST/bulk-write cells above, with the worst cell moving from `text.opt.stream-mt` (-0.31%) to `text.balanced.bulk-st` (-0.85%).

The attribution the R131 record carried is corrected here: the head's ratio buyer is the generated `text` shape at +2.53%, not textreal, which reads +0.080% and jsonreal +0.058%. The `text` frame compresses 32 MiB to 87 KiB and its whole parse is the cold-start selection, so the tree's oldest-first order is worth a percent there and almost nothing on the real payloads; the trade is the two flagship real cells' 9-7% wall for that one cell's size. No byte-level discriminator separates the two: an exact-twin scan over the first 128 KiB (latest-wins 8-byte keys at 64-byte stride, forward common length >= 512 B) reads 0 on both `text` and textreal, the 64-byte form reads 0.05% against 0, and the denser class is jsonreal at 0.24%, so the cut is per class by construction and is recorded rather than screened.

Gates: `dump --all-levels` 42 frames differs in exactly the three level-9 frames (`jsonreal`, `text`, `textreal`), `dump --stream --all-levels` 168 frames in exactly six (`{jsonreal,text,textreal}` x `{.stream,.stream-pledged}` at level 9, the MT cells follow their storage substitution and are unchanged), and the mt4 bulk grid 42 frames in the same three. Both dumpers roundtrip, the `ratio` sweep roundtrips every cell through both decoders, and the zstd CLI decodes every one of the nine changed frames to its byte-identical raw payload. Suites: 599 debug, 594 release, 325 no-default-features and 599 paranoid.

The reopen condition is a head discriminator that separates the tiled `text` shape from textreal (or a band policy keyed on something other than the content class, with the ratio delta priced per cell first).

### The ladder's cold-start bands: roster and pricing (R132)

R132 lane B priced and cut the `BalancedStore::RowHead` head, and this lane asked the same question of every other row. Read against the ladder, the roster is smaller than the round map assumed: the DUBT head matcher is row 9's alone, and the ladder's only other cold-start band is the Best tier's probe step. `LEVEL_PARAMS` reaches `dubt_head` through `with_head` on row 9 only; `head_eligible` then requires a chain or row strategy, a non-shrunk reach verdict and a declared length at or above `HEAD_MIN_TOTAL` (4 MiB), and `fill_window_grid` arms the head on an empty strip alone, so a dictionary frame's prefilled start is warm and the `SmallDictRow` band's <= 16 KiB frames never qualify. The opt and ultra rows (16-22) carry no head and no cold-start phase at all: their frame-head work is class verdicts (storage, attempts, `BtDomain`, LDM arming). Row 9 itself separates three ways, and only one still runs a head: the chain class (fewer than 48 sampled symbols, json 39 and skewed 16) keeps `dubt_head` true but `head_block` reads the same 48-symbol bar, so it is inert; the `Row` class (96 and above, dll 108-213) runs no head; the `RowHead` twin (48-96, text 66-79, textreal 82, jsonreal 76) is lane B's cut. The stream MT entry runs no storage substitution at all (todograph item 42).

The Best tier (rows 13-15) carries the ladder's remaining cold-start band, and it is a probe step rather than a second parse: `bt_lazy_step` puts the frame's first four blocks (`BT_DENSE_LIMIT` = 512 KiB) on libzstd's exact lazy step (`1 + (pos - anchor) >> 8`, a literal run under 256 bytes probes every position), behind the same 48-symbol gate, and the steady miss ramp (`1 + miss >> 2`) elsewhere. The band is the row's own tree, fill and emit; unlike lane B's head there is no separate matcher, no handoff and no second table fill.

Method is lane B's: whole-program callgrind (`--dump-instr=yes --auto=no --cache-sim=no`, one `prof enc 13 1` pass per binary) on 8 MiB slices of `bench/corpus/{jsonreal,textreal}.raw` for the band's share of the cell, and on 512 KiB prefixes (exactly the band's four blocks) for the phase split, with the cut built as `BEST_ROW_HEAD_DENSE_STEP` (one early `LazyStep::Ramp` return in `bt_lazy_step`, every band branch kept behind it).

| band, 512 KiB span, level 13 | jsonreal | textreal |
|---|---:|---:|
| band-only prefix Ir, stock | 92.97M | 180.14M |
| band-only prefix Ir, cut | 86.71M (-6.73%) | 176.40M (-2.07%) |
| removed Ir per head byte | 11.9 | 7.1 |
| band's share of the 8 MiB encode | 5.39M, 0.395% | 2.87M, 0.078% |
| phase split, search `find_best_inner` | 70.3% (65.38M) | 74.9% (134.90M) |
| phase split, driver plus seq emit `run_block_lazy` | 17.6% (16.36M) | 18.4% (33.16M) |
| phase split, extends `count_from*` | 7.3% (6.77M) | 1.8% (3.24M) |
| phase split, entropy emit | 1.8% (1.63M) | 2.7% (4.82M) |
| removed: search / driver plus emit / extends | -4.52M / -1.54M / -0.14M | -2.58M / -1.00M / -0.06M |

The band's price is an order of magnitude below lane B's head: 11.9 and 7.1 Ir per head byte against 152.8 and 346.0, because the tree's search, fill and emit are the row's own parse and the band only pays the probe step's finer granularity. Its phase split is nonetheless the same shape, search 70-75% and driver plus emit 18%, i.e. the per-search volume R131 lanes B and F closed, so no band-specific codegen sits in it.

The cut ends sparser on every cell it touches, and buys no wall on the row's real cells. Per-cell deltas over the 32 MiB payloads (`bulk-st` shown; the other three modes carry the same delta, +316, +263 and +770 B):

| cell, level 13 | stock B | cut B | delta | vs zstd |
|---|---:|---:|---:|---:|
| text.best.bulk-st | 86,916 | 87,232 | +316 (+0.364%) | +0.04% to -0.32% |
| jsonreal.best.bulk-st | 2,749,265 | 2,749,528 | +263 (+0.0096%) | +12.94% to +12.93% |
| textreal.best.bulk-st | 9,746,812 | 9,747,582 | +770 (+0.0079%) | +3.38% to +3.37% |

Every other cell is byte-identical, because the 48-symbol gate already routes the json (39) and skewed (16) classes to the ramp: the 120-cell sweep's geometric mean moves +9.45% to +9.43% (-0.02 points) on exactly the four `text.best` cells, the eight real-cell comparisons move +8.12% to +8.11%, and the full-ladder bulk dump moves 3 of its 42 frames (`jsonreal`, `text`, `textreal` at level 13 only).

The locked position-balanced interleaved A/B (eight rounds a side, one pinned core, exclusive machine lock, ratio = cut/stock per round) reads the band as wall-neutral: jsonreal.best 2.472 against 2.469 s median (median ratio 1.0053), textreal.best 4.334 against 4.365 s (0.9981), text.best 0.578 against 0.579 (0.9983), with the controls flat at json.fastest 0.9974 and json.opt 0.9906 over six rounds. A first, single-shot session read text.best at 612 to 714 MiB/s (+17%); the interleaved rounds do not reproduce it, so that reading was a cold-cache artifact of the first pass.

The verdict is keep. The cut ends sparser on all three cells it moves and the row's real cells read flat wall, so the class rule (denser or equal preferred) refuses it, and the band's own budget at 0.4% and 0.08% of the encode bounds the Best tier's x1.9 textreal gap as not a cold-start term. A band policy on rows 16-22 has nothing to act on, and the dictionary-armed and stream-MT entries never arm a head.

The cut was gated as a landing candidate even though it was refused: the bulk dumper roundtrips every frame, the ratio sweep roundtrips every cell through zstdx's `FrameDecoder` and the zstd CLI decoder, and the reverted tree rebuilds byte-identical to the base under `dump --all-levels` (42 of 42 frames).

### The compile-time ladder grid: the const-eval budget (R132)

The `const _` grid over `prove_ladder_geometry()` printed `long_running_const_eval` on every build of the crate, and an `#[allow]` on the const, the module or the crate root does not suppress it: the lint's span sits inside core's `uint_impl!` macro, so the attribute never applies. The warning was the grid's size, not a spurious report. It walked 30 verdict cells × 361 (len, window) pairs × 23 levels, and every cell a length clamps or a class fixes was walked once per duplicate copy.

The walk now runs over distinct geometry only, 30 × 53 × 23 cells. A known length clamps a forced window to `min(window_log, src_log)` in `adjust_params`, so a window above the cell's own log reproduces the saturated cell and the window axis stops there; `params_for_row` reads the length only through the small-src threshold, the level-4 class threshold and that clamp, so the length axis walks one representative per class (the unknown length, the largest power of two at or below each threshold, and the format's widest length). Level 0 skips the adjustment but keeps window-independent relations and row geometry, so the window claim holds there too. The relations and the pair walk are unchanged, `LADDER_ROW_COLLISIONS` moves 12444 to 2520 (still exactly 3 × 840, the `BtDomain` count triple), and a clean build of the crate drops from 23 warnings to 22 with the const-eval warning gone. The bound is the reason for the shape of the walk: the lint trips between 131,100 and 151,620 walked cells on rustc 1.102.0-nightly (measured by widening the level axis), and this grid sits at 36,570. Warnings and the pin move with the ladder: a ladder edit that adds collisions still fails the build.

### The Best tier's cell-scale gap: the tree domain, not the body (R133)

The recorded reopen condition for the real-corpus Best cells asked for a step body that drops instructions without a register re-roll, on the reading that the residue is per-step descent codegen. This lane reproduced the cell at its own scale before touching a body, and the reading does not survive: at 32 MiB the cells are not instruction-bound. The reference is libzstd 1.6.0 from the `zstd-sys` 2.2.0 sources behind the bench harness's own reference path (`zstd::bulk::compress`, i.e. `ZSTD_compress2`), built by gcc 16.2.0 at `-O3 -g` through the `cc` crate; ours is rustc 1.102.0-nightly release with `codegen-units = 1`. Method: whole-program callgrind per side per shape on the full payloads (`--cache-sim=yes --branch-sim=yes --dump-instr=yes`), `perf stat` with the cycles/instructions/L1/DRAM-fill/dTLB/branch set, `perf record` plus `addr2line` for the per-line cycle attribution, `getrusage` and `smaps_rollup` for the footprint, and one throwaway build whose `bt_domain_class` reads `ZSTDX_PROBE_DOMAIN` so the btlazy rows' domain class flips under a bit-identical binary. The probe source is reverted; the numbers below are one quiet-host session.

The cell reproduces the recorded pass on interleaved rounds (position-alternating, 4 to 6 rounds a side, `prof enc 13 1`): textreal.best 4.293 s against 2.090 s (x2.054) and jsonreal.best 0.817 against 0.708 (x1.154), matching the 2026-12-07 pass's x2.04 to 2.06 and x1.15.

Whole-encode counters, one pass per side, one iteration each:

<!-- prettier-ignore -->
| counter, 32 MiB level 13 | textreal zstdx | textreal libzstd | jsonreal zstdx | jsonreal libzstd |
|---|---:|---:|---:|---:|
| cycles | 22,756,281,671 | 11,237,650,508 | 4,563,801,741 | 3,841,083,519 |
| instructions | 15,599,994,478 | 10,935,818,525 | 5,214,047,324 | 6,273,478,825 |
| instructions per cycle | 0.69 | 0.97 | 1.14 | 1.63 |

Textreal's instruction ratio is 1.43 and its cycle ratio 2.03; jsonreal runs **0.83** times the reference's instructions and 1.19 times its cycles. So the cell's residue is not volume on either shape, and the reference spends 1.42 and 1.43 times our cycles per instruction on the two shapes: one mechanism, uniform.

The phase split is the same on both sides, so no phase carries the gap (callgrind self Ir, one pass, with the `perf record` cycle shares in brackets):

<!-- prettier-ignore -->
| phase, 32 MiB level 13 | textreal zstdx | textreal libzstd | jsonreal zstdx | jsonreal libzstd |
|---|---:|---:|---:|---:|
| tree descent plus batch sort (`find_best_inner`, `insert_dubt1` / `ZSTD_DUBT_findBestMatch` inlined) | 9.436G (61.0%) [94.7% of cycles] | 9.661G (89.4%) [94.7%] | 2.315G (40.3%) | 5.724G (92.8%) |
| compare primitives (`count_from*`, `mismatch_in_word`, the avx2 kernel; C's `ZSTD_count` is inlined into its finder row) | 3.794G (24.5%) | inlined above | 2.494G (43.4%) | inlined above |
| lazy selection loop (`run_block_lazy` / `ZSTD_compressBlock_btlazy2`) | 1.821G (11.8%) [4.7%] | 0.593G (5.5%) [3.7%] | 0.804G (14.0%) | 0.194G (3.1%) |
| entropy plus sequence emit | 0.311G (2.0%) | 0.345G (3.2%) | 0.092G (1.6%) | 0.103G (1.7%) |
| whole encode | 15.479G | 10.802G | 5.752G | 6.194G |

The two finders carry **94.7 percent of cycles on both sides**, so the gap is not a phase mismatch and not the entropy emit, which is cheaper on our side (0.311 against 0.345G on textreal). Callgrind's totals sit 0.5 to 1.2 percent below `perf`'s retired-instruction counts, the usual instrumentation difference.

Inside the finder the cost is spread over the same three regions, which is why no site-specific diet can pay: the compare loops are 36.4 percent of our `find_best` cycles against 31.9 of C's, the batch sort (`insert_dubt1` against `ZSTD_insertDUBT1`) 21.9 percent on both, and the descent body 28.6 against 24.2. The two sides differ in *which* instruction the cycles land on: C's top two entries are the child-link loads (`MEM_readST` 24.1 percent of its finder, the dependent ring read), while ours is the compare loop's word test (`mismatch_in_word` 27.1 percent at unchanged loop counts), because on our side the expensive access is the window line the compare reads, not the ring line.

The domain flip prices the mechanism, one bit-identical binary with `BtDomain` forced to its 4 MiB class (`BtDomain::Dense`: ring log 22, `chain_reach` 1 << 22) against the stock 16 MiB class (`BtDomain::Far`: ring log 24, `chain_reach` 1 << 24):

<!-- prettier-ignore -->
| metric, textreal level 13 | 16 MiB domain (stock) | 4 MiB domain | ratio |
|---|---:|---:|---:|
| cycles | 22,629,183,905 | 14,641,445,850 | 1.55 |
| instructions | 15,594,808,776 | 14,917,666,022 | 1.05 |
| L1d loads | 9,045,726,350 | 8,387,341,676 | 1.08 |
| L1d load misses | 254,104,248 | 229,164,637 | 1.11 |
| fill requests (`ls_dmnd_fills_from_sys.all`) | 231,319,072 | 208,988,347 | 1.11 |
| DRAM fills (`dram_io_near`) | 38,300,552 | 13,993,450 | 2.74 |
| dTLB load misses | 4,687,608 | 128,102 | 36.6 |
| branch mispredicts | 158,698,365 | 146,763,707 | 1.08 |
| wall, interleaved median | 4.252 s | 2.727 s | 1.56 |

jsonreal reads the same shape at 1.33 cycles, 1.006 instructions, 2.27 DRAM fills and 9.8 dTLB misses, with 0.812 to 0.615 s in the interleaved A/B (1.32). So the tree domain costs **1.56 and 1.32 times the cell's wall for 5 and 1 percent more instructions**: the term is miss latency, not issue width, and it is the one axis this lane could not re-derive from an 8 MiB slice, where the ring is not yet cycled and the domain is not saturated.

The footprint is the whole difference. On textreal our encode peaks at 194,880 KiB resident against the reference's 76,700 KiB, of which 147,456 KiB are anonymous huge pages (the `HugeBuf` tables) against the reference's 0; the level-13 row's working set is the 2^24-position ring at 8 B per position (128 MiB) plus the 2^22-bucket head table (16 MiB), against libzstd's 2^21-position `chainTable` (16 MiB) plus its 16 MiB heads, so our tree domain is 8x libzstd's at the paired level and its ring does not fit the 32 MiB per-CCD L3 the reference's does. Minor faults are lower on our side (11,006 against 19,003), so the difference is residency, not faulting.

The armed LDM is inert on both real cells: dropping `with_ldm` from row 13 leaves the output byte-identical on both payloads and the wall unchanged (4.247 against 4.218 s on textreal, 0.840 against 0.817 on jsonreal), because both heads sample below `LDM_SYMS_MIN` and the quiet latch never revives. The far class the wide ring buys on these payloads is not gear-hash-detectable, which is why narrowing the tree cannot be paid for out of the LDM.

The domain's ratio price is a convex frontier, measured with the same flip plus one throwaway build at ring log 23 (`1 << 23` reach), all against the same zstd 1.6.0 reference (`textreal` 10,076,215 B, `jsonreal` 3,105,113 B at level 13):

<!-- prettier-ignore -->
| tree domain, 32 MiB level 13 | textreal wall | textreal B | Δ vs zstd | jsonreal wall | jsonreal B | Δ vs zstd |
|---|---:|---:|---:|---:|---:|---:|
| 4 MiB (Dense) | 0.641 | 10,031,681 | -0.44% | 0.756 | 3,011,620 | +3.01% |
| 8 MiB (ring log 23) | 0.867 | 9,869,358 | +2.05% | 0.866 | 2,865,174 | +8.39% |
| 16 MiB (stock, Far) | 1.000 | 9,746,812 | +3.38% | 1.000 | 2,749,265 | +12.94% |

Wall columns are interleaved median ratios against the stock binary (six rounds a side); the ring-log-23 row is cross-build and its A/A control reads 1.0014 over rounds of 0.972 to 1.031, so the 13 percent stands. The frontier's knee sits at 8 MiB on textreal: the last doubling of the ring buys 1.33 points of density for 15 percent of wall, and the step below costs 2.49 points to save 33. Keeping the stock row is the ladder's denser-or-equal identity taken at that price, and moving it is a ratio trade the operator owns, not a lane's.

The gap splits on the interleaved walls, which are the session-robust reading: textreal's 2.162 s gap is 1.525 s of domain (70.5 percent) and 0.637 s of body (29.5), the cycle counters agreeing at 63 to 70 percent across two sessions; jsonreal's domain term is 189 percent of its 0.104 s gap, because the body runs *ahead* there. At matched geometry the body term carries no stall excess of its own: its cycles per instruction sits at the reference's (0.98 against 0.97 on textreal, 0.67 against 0.61 on jsonreal where the extra volume is the rep-probe compares), so the body residue is pure volume in the R131 lane F class while the domain residue is the footprint, whose own signature is 1.55x cycles for 1.05x instructions inside one binary. Jsonreal's whole gap is the domain and then some: at 4 MiB the cell runs 0.615 s against libzstd's 0.708 (13 percent ahead) while producing a 3.01 percent denser frame.

Verdicts on the round's three candidate families, each dismissed with the numbers above rather than by assertion: (a) a cache-oriented node layout for the descent is refused because the measured cost axis is the footprint, and every form in that family (children plus their count bytes in one line, a 16-ary or vEB node block) widens the per-position ring, which the R131 ring-fingerprint probe already read at +19.2 percent on the widened ring alone; the per-step line count is already one and the miss machinery is saturated at 0.046 misses per cycle, so no layout can buy the latency back. (b) per-block row mixing cannot be built this round: the ring's slot mapping is `pos & bt_mask` and the R12 invariant requires the ring to cover the search domain, so a mid-frame domain change re-maps the ring — a byte-moving re-derivation of the provenance contract, or a second ring that grows the footprint. (c) per-frame class dispatch is already the mechanism (`BtDomain`, resolved from the frame head at `BT_DOMAIN_DENSE_SPAN`), and the class this cell resolves is the ratio decision priced above, not a mis-resolved verdict: `bt_domain_dense` reads 0 twin hits over textreal's and jsonreal's 128 KiB heads against dll100's 1.9 percent, and the `Near` class is orders below the cell's density class. The reopen condition is a tree structure that serves the same 16 MiB candidate set from a footprint that stays in L3 — a 24-bit link pair would take the 8 B ring to 6 B per position and 128 to 96 MiB, a byte-moving re-encoding of the entry domain the R131 record already prices — or a per-block domain change whose ring mapping survives the change.

### The Best tier's ring byte accounting and the 49-bit floor (R133)

Row 13's `BtDomain::Far` geometry is `btlazy(22, 1 << 26, bt_row_knobs(4, 24))` under `chain_reach` `1 << 24` (see `LEVEL_PARAMS` and `params_for_row`), so the tree's search domain is 2^24 positions while the frame window is 2^26 for LDM's far reach. The DUBT ring is `2 << bt_log` u32 (`Strategy::BtLazy`'s resize in `match_generator/mod.rs`), two slots per ring position, and the tree's byte accounting is:

<!-- prettier-ignore -->
| array, level 13 `Far` | entries | width | bytes |
|---|---:|---:|---:|
| head table (`dubt_table`) | 2^22 | 4 B | 16 MiB |
| ring slot 0 (`dubt_bt` even) | 2^24 | 4 B | 64 MiB |
| ring slot 1 (`dubt_bt` odd) | 2^24 | 4 B | 64 MiB |
| tree total | | | 144 MiB |

Every fill writes three entries per position (the bucket's newest head, slot 0's chain link, slot 1's unsorted mark; `dubt::fill_range`); the chain walk reads slot 1's mark and slot 0's chain link per node and rewrites slot 1 with the backtrack link, the batch sort and the descent read both children per step and nullify both slots on exit, and every search reads one head entry plus one 8 B slot pair. The pair rides one line, so the descent's per-step line count stays one. The ring carries no epoch: a frame start clears the head table alone (`dubt_stale`), and ring entries are valid by the fill/descent provenance argument (`dubt.rs`'s module note), not by a tag. The `Dense` and `Near` classes re-run the same shapes at 2^22 and 2^12 positions.

Only 24 of each slot's 32 bits are live. The stored form is the absolute position's low 32 bits (`PackedPos`), but the ring slot is `pos & bt_mask` with `bt_mask = 2^24 - 1`, and the candidate distance `(pos_low - v) mod 2^24` equals the true distance because the entry domain is 2^24 positions, so the top 8 bits serve no read the ring makes. The domain is 2^24 because the ring must cover the search domain (the R12 cover invariant) and its slot mapping is `pos & bt_mask`: two positions 2^24 apart collide in one slot, and the class's candidates reach `span_d - 1 = 2^24 - 1` back (`Admit`).

The two slots then need 49 bits, not 48: a slot names one of 2^24 ring positions or no link, and a no-link can be encoded as the owning position's own ring index (never a legal child, which is strictly older inside the period), which spends exactly the 2^24 codes on slot 0; slot 1 additionally carries the unsorted mark, one state over. The registered 6 B link pair is therefore one bit short per position; the exact forms are 6 B of links plus a 2^24-bit unsorted plane (98 MiB), a 49-bit packed form (98 MiB), or a 7 B pair (112 MiB). Priced on the R133 frontier above (32, 64 and 128 MiB of ring bytes at 0.641, 0.867 and 1.000 of the stock wall; the labels are domain positions at 8 B each), 98 MiB interpolates to 0.949, at most 5.1 percent of textreal.best, before the residue decode's per-step mask and subtract and the fill's plane store. It also does not reach the item's L3 bar: a 32 MiB L3 minus the 16 MiB heads leaves 8 bits per position, 4 bits per slot, against 2^24 states. Measured on this branch: the cells reproduce at x1.155 on jsonreal.best and x2.102 on textreal.best (enc-st, 600 ms per side), one `perf stat` pass per cell reads 24.76G cycles and 15.62G instructions with 231.3M demand fills and 4.52M dTLB load misses on textreal against 4.70G and 5.24G with 105.5M and 0.77M on jsonreal, and `memat` at level 13 w1 reads 177.3 and 177.1 MiB of encoder resident against the 144 MiB tree, 72 percent of the footprint. No code landed; the falsification and the three alternative prices are in the [matcher negative results](../negative/matchers.md).

### The Best tier's tree domain as a per-frame decision (R134)

The R133 record left the Best cells' tree-domain class as a ratio trade no lane could take: the wide ring is a ratio *buy* on both real cells, so moving it is the operator's decision. This lane built the rule that takes it per frame instead of by a static head probe, and the row's class is now resolved from the frame head's own sampled repeat structure. Method: one bit-identical release binary whose `bt_domain_class` reads a throwaway `ZSTDX_PROBE_DOMAIN` latch (the probe source is reverted; every wall below is a position-rotating interleaved A/B of the same binary under that latch, and every size is deterministic). Wall rounds are medians over six rounds a side at level 13 and four at rows 14-15; sizes are one pass per cell, level rows 13/14/15, against libzstd 1.6.0 at the paired level 13 (`zstd::bulk::compress` behind the bench harness's reference path, textreal 10,076,215 B, jsonreal 3,105,113 B).

The frontier, reproduced and extended. R133's table mis-signs its textreal 4 MiB row: 10,031,681 B is 0.44 percent *denser* than zstd-13, not sparser, and the same sign error sits in the R133 round map. With the correct signs the frontier reads as a ratio buy on both real cells, never a free win:

<!-- prettier-ignore -->
| tree domain, 32 MiB level 13 | textreal wall | textreal B | Δ vs zstd-13 | jsonreal wall | jsonreal B | Δ vs zstd-13 |
|---|---:|---:|---:|---:|---:|---:|
| 4 MiB (Dense, ring log 22) | 0.645 | 10,031,681 | +0.44% | 0.752 | 3,011,620 | +3.01% |
| 8 MiB (ring log 23, throwaway) | 0.857 | 9,869,358 | +2.05% | 0.860 | 2,865,174 | +8.39% |
| 16 MiB (stock, Far, ring log 24) | 1.000 | 9,746,812 | +3.38% | 1.000 | 2,749,265 | +12.94% |

Per-round wall ratios against the stock binary: textreal 4/16 0.658 0.642 0.640 0.642 0.645 0.664, 8/16 0.871 0.862 0.839 0.860 0.857 0.848; jsonreal 4/16 0.754 0.768 0.734 0.761 0.751 0.734, 8/16 0.854 0.856 0.850 0.888 0.860 0.868. The 16 MiB ring buys 2.94 textreal points and 9.93 jsonreal points; the 4 MiB ring runs 1.55x and 1.33x the cell. Rows 14-15 read wider margins of the same sign (`prof enc 14/15 1`, four rounds): textreal 4 MiB 0.556 (1.80x) and 0.495 (2.02x), jsonreal 0.741 (1.35x) and 0.697 (1.43x), so the spend scales with the row's search depth rather than sitting on one row.

The same flip across every wide class the ladder's tree rows can resolve (`emitframe --level 13/14/15 --workers 1`, bulk, bytes with the frame checksum; positive = the 4 MiB domain is sparser):

<!-- prettier-ignore -->
| shape, 4 MiB minus 16 MiB | row 13 | row 14 | row 15 |
|---|---:|---:|---:|
| textreal | +284,869 | +346,194 | +360,307 |
| jsonreal | +262,355 | +265,939 | +267,735 |
| dll100 | +244,225 | +255,503 | +261,972 |
| dll32 | +79,240 | +80,455 | +81,727 |
| json | −47,397 | −18,859 | −15,620 |
| skewed | −12,440 | −12,765 | −12,765 |
| text, random, zeros | 0 | 0 | 0 |

Only textreal and jsonreal carry real multi-megabyte repeat mass; `json` and `skewed` are denser at 4 MiB, `text`, `random` and `zeros` are byte-identical, and the binary class is 1.26 to 1.91 points sparser but already resolves `Dense` by its own compare-volume verdict. So the far ring is a buy on exactly the two real cells, and no measured frame is a free wall win except `text` and `random`, whose ratio does not move at all.

The predictor, priced four ways. The decision must run before the frame's first block and must stay a sliver of the cell, so only statistics of the frame's bytes qualify:

1. A two-pass probe over a bounded head span at two domain sizes (the read-side `reach_probe` shape) is null by construction: the candidate set a span shorter than the smaller domain can see is identical under every class, so both passes emit the same parse. Measured on the same binary under the latch: a 1 MiB textreal frame and even a 4 MiB textreal frame are byte-identical under `Dense`, `Mid` and `Far` (the frame's own size equals the boundary). The domain only changes a parse past 4 MiB of history, i.e. on frames larger than the domain, so no bounded-head re-parse can price it.
2. The far band's 8-byte-key population, walked at stride 3 over the whole frame (R132's measured statistic): 0.0 percent of positions carry a previous copy in (4, 16] MiB on text, 2.4 on jsonreal and 9.2 on textreal. That ordering is *inverted* against the ratio effect — textreal's far twins are short and its far candidates are the junk the store gate rejects — so the statistic cannot key the verdict. Cost on record: 2.85 ms per 28 MiB, read half alone.
3. The same band weighted by twin length (64-byte-window fingerprints, a whole-frame content-aligned scan, the `twinspect` form), as a share of sampled mass at (4, 16] MiB: textreal 0.312 percent, jsonreal 4.11, text 0.0, json 0.0, skewed/random/zeros 0.0, dll32 8.32. This is the correct sign on all nine measured shapes with a 13x margin, and it is the quantity the wide ring exists for. It is also the one candidate the cells cannot afford: the scan is a per-byte gear hash over the frame's first 16 MiB (the band's upper edge), which is milliseconds — 3 ms on a 2.8 s cell would be fine, but `text.best` is 31 ms and every cheap cell would pay percent-level wall for a decision that moves nothing there.
4. The landed form, a bounded head statistic: an 8-byte-key newest-wins scan at a 64-byte stride over the head's first 128 KiB (2048 samples, one 4096-slot table), counting sampled positions whose key hits an earlier sample and whose forward common length clears one of two bars — 32 bytes for the far repeat class, 512 bytes for the compare-volume class. It reads the head's own repeat structure in microseconds and it is the only candidate whose cost fits the cheap cells.

The landed rule and its margins. `bt_domain_class` resolves `Near` on the 8 KiB alphabet sample first, then takes one scan and splits the wide remainder: over the compare-volume bar (512 common bytes, 1/128 of the samples) takes `Dense` — the concatenated-binary class, unchanged from R133 — over the far-repeat bar (32 common bytes, 1/50 of the samples) keeps `Far`, and everything else takes `Dense`. The 32-byte bar is the calibrated boundary, and its margins are an order of magnitude on both sides:

<!-- prettier-ignore -->
| 128 KiB head, 2048 samples | twin share at 32 common bytes | at 512 | class |
|---|---:|---:|---|
| jsonreal, head / +8 MiB / +16 MiB | 10.65% / 18.46% / 5.62% | 0.195% | Far |
| dll100, dll32 | 3.22% | 1.90% | Dense (compare-volume bar first) |
| textreal, head / +8 MiB / +16 MiB | 0.34% / 0.54% / 0.34% | 0% | Dense (armed) |
| text, head / +8 MiB | 0.88% / 0.83% | 0% | Dense (armed) |
| json | 1.17% | 0% | Near (alphabet bar first) |
| random | 0% | 0% | Dense (armed) |
| zeros | 99.95% | 99.6% | Near (alphabet bar first) |

The statistic cannot separate `text` from `textreal` — 0.88 against 0.34 percent, the wrong order for a monotone bar — so the rule's two variants were always "arm both or arm neither", and the operator took the arm-both side: the round keeps every real cell denser than libzstd (textreal.best +3.38 to +0.44 percent is still a lead) and sells 2.94 points of that lead for 1.54x, 1.80x and 2.02x on the library's worst single-thread cell at rows 13, 14 and 15. The bar is the policy knob; the code carries both margins.

Cost of the landed scan: 128 KiB of head bytes read through 2048 samples. Measured in-process over the real heads: 2.61 µs on textreal (0.00009 percent of the 2.80 s cell), 16.56 µs on jsonreal (0.002 percent of 0.83 s), 4.20 µs on text (0.014 percent of its 31 ms cell), 13.26 µs on dll100, 11.84 on json, 2.01 on random. The pathological head (every sample a 512-byte twin) costs 310 µs, and its class takes the alphabet bar before the scan runs.

Armed cells, per row, against zstd-13 (bulk, `ratio --mode bulk-st` at row 13 and `emitframe` at rows 14-15, so the absolute row-13 numbers carry no checksum):

<!-- prettier-ignore -->
| armed cell | base (stock, 16 MiB) | landed (4 MiB) | Δ vs zstd-13, base → landed |
|---|---|---|---|
| textreal.best, row 13 | 9,746,812 B | 10,031,681 B | +3.38% → +0.44% |
| textreal, row 14 | 9,616,503 B | 9,962,697 B | +4.78% → +1.14% |
| textreal, row 15 | 9,590,250 B | 9,950,557 B | +5.06% → +1.26% |
| text.best, row 13 | 86,916 B | 86,916 B | +0.04% → +0.04% |
| text, rows 14-15 | 86,465 / 86,271 B | 86,465 / 86,271 B | unchanged |
| random, rows 13-15 | 33,555,206 B | 33,555,206 B | +0.00% → +0.00% |
| jsonreal, rows 13-15 | unchanged | unchanged | far-repeat bar keeps `Far` |

The 120-cell `ratio` sweep moves two cells and no geo-mean worth the name: text.best.bulk-mt 86,920 to 86,924 B and text.best.stream-mt 86,911 to 86,946 B, every other cell byte-identical, the sweep's geo-mean Δ over the five corpus shapes reading +9.4451 to +9.4436 percent.

The MT job grid follows the class, which is the one divergence the landing carries: the btlazy rows' multi-threaded job size is `btlazy_job_size(strip)` with the strip the frame's own reach (`MatchGeneratorDriver::strip_for_choice`), so a 4 MiB tree cannot borrow a 16 MiB job strip. At level 13 that moves text's job size 67,108,864 to 16,777,216 B, i.e. its 32 MiB frame runs as one job instead of two, and that re-grid alone is the +4 B (`bulk-mt`) and +35 B (`stream-mt`) above; the single-threaded cells and every other shape are untouched. The mechanism is the strip contract rather than a leak in the verdict: the strip is the history a job may reference and the class's reach is what it can read.

Walls of the landing, position-rotating interleaved A/B of the two built binaries, eight rounds a side (`prof enc <level> 1 <payload>`):

<!-- prettier-ignore -->
| cell | base | landed | base/landed | per-round ratios |
|---|---:|---:|---:|---|
| textreal.best (13) | 4.318 s | 2.734 s | 1.579 | 1.625 1.568 1.579 1.624 1.556 1.592 1.565 1.559 |
| jsonreal.best (13) | 0.825 s | 0.833 s | 0.990 | 0.981 0.980 0.957 1.023 0.992 1.022 0.998 0.996 |
| text.best (13) | 0.035 s | 0.030 s | 1.167 | 1.133 1.133 1.167 0.897 1.167 1.207 0.854 0.897 |
| json.best (13) | 0.400 s | 0.399 s | 1.003 | 1.000 0.995 0.969 0.959 1.000 1.005 1.005 1.023 |
| dll100.best (13), four rounds | 2.882 s | 2.869 s | 1.005 | 0.975 1.007 1.005 0.997 |

jsonreal.best and dll100.best are the landing's controls and both are byte-identical (`diff -r` of the all-levels dumps), so their readings are binary-pair layout noise rather than a mechanism: jsonreal's 0.990 median with a 0.957 to 1.023 per-round spread sits inside the recorded A/A width, and its class is `Far` in both builds. text's 1.167 is a 30 ms cell and its per-round spread (0.854 to 1.207) is the timer's own resolution. The balanced and opt controls sit outside the rule's rows (level 9 is the chain row, level 17 resolves `Opt`), so their frames are byte-identical by construction and their walls were not re-run.

Gates: bulk `dump --all-levels` over the seven corpus shapes changes exactly one cell, textreal.raw.l13.zst, and every other frame is byte-identical; the streaming dumps at w4 and w8 change only the level-13 frames of the armed shapes (textreal's four stream cells, text's two `stream-mt` cells, random's `stream-mt8` cell). `cargo test -p zstdx` reads 607 passed in debug and 602 in release, `mtcheck bench/corpus` is green, and the 120-cell sweep is the size gate above. The sweep runs against this worktree's checked-out corpus (`bench/corpus`, the 2026-11-24 real-axis generation); the geo-mean is only comparable between two builds over the same corpus, and both sides above read the same one.

### The Best tier's far-repeat tree domain at the 8 MiB knee (R135)

R134 landed the Best rows' per-frame domain class and left the far repeat class at the row's stock geometry: rows 13-15 carried `btlazy(.., bt_row_knobs(s, 24))` under `chain_reach` `1 << 24`, a 2^24-position ring at 8 B per position (128 MiB) plus the 16 MiB head table. The recorded frontier makes that point a ratio buy no real cell pays at the ladder's identity: 4, 8 and 16 MiB run 0.752, 0.860 and 1.000 of the stock wall for 3.01, 8.39 and 12.94 percent denser than zstd-13 on jsonreal, and the marginal cost per density point rises past 8 MiB (14.4 percent of wall for 5.38 points from 4 to 8, 16.3 for 4.55 from 8 to 16). This lane takes the class to that knee: the ladder rows' stock row is now the far repeat class's geometry, `bt_row_knobs(s, 23)` under `chain_reach` `1 << 23`, an 8 MiB reach and a 64 MiB ring, and the frame-domain rule is untouched (the far-repeat bar still resolves `BtDomain::Far`, the compare-volume bar `Dense`, the narrow alphabet `Near`). The row's tree footprint drops 144 to 80 MiB.

Method: two release builds of this tree, base at the pre-lane geometry, position-alternating interleaved rounds in one locked batch per cell set (`prof enc <level> 1 bench/corpus/jsonreal.raw`), sizes from one `emitframe`/`ratio` pass per cell.

<!-- prettier-ignore -->
| cell, 32 MiB bulk ST | base | landed | ratio of medians | per-round base/landed | bytes |
|---|---:|---:|---:|---|---:|
| jsonreal.best (13) | 0.852 s | 0.747 s | 1.140 | 1.155 1.173 1.162 1.114 1.167 1.121 (median 1.158) | 2,749,265 -> 2,865,174 |
| jsonreal, row 14 | 1.182 s | 1.024 s | 1.154 | 1.132 1.113 1.170 1.182 (median 1.151) | 2,738,239 -> 2,855,405 |
| jsonreal, row 15 | 1.587 s | 1.337 s | 1.187 | 1.215 1.182 1.189 1.193 (median 1.189) | 2,738,091 -> 2,856,757 |

The row-13 cell gains 13.7 percent of wall (per-round median) on the densest ladder axis, rows 14-15 13.1 and 15.9 percent. The 32 MiB matrix cell reads jsonreal.best `x 1.213 -> 1.007` against libzstd 1.6.0 at level 13 in the same command family, i.e. the cell reaches parity. The size price is +115,909 B at row 13 (+4.216 percent of our own base), +117,166 at row 14 (+4.279) and +118,666 at row 15 (+4.334); jsonreal.best stays **8.37 percent smaller than zstd-13** (from 12.94), and the 120-cell full sweep's geo-mean moves +4.02 to +4.01 percent. `textreal.best` (2.966 against 2.939 s medians), `textreal` rows 14-15 and `dll100.best` (2.937 against 2.874 s) are byte-identical controls: their class is `Dense`, which the row change does not touch, and their readings sit inside the session's spread. One `perf stat` pass a side reads jsonreal 5.03G to 4.02G cycles and 5.36G to 5.21G instructions, and textreal 15.50G to 15.28G and 14.93G to 14.94G, so the moved class converts cycles two orders past its instruction movement, the frontier's miss term.

Moved frames, the class's own cells plus one grid artifact. Bulk `dump --all-levels`: 1 of 42 (jsonreal.raw.l13). Bulk `--workers 4`: 2 of 42 (jsonreal.l13 at the price; json.l13 +2 B). Streaming `dump --stream --all-levels` at default workers: 8 of 168, the jsonreal l13 bulk and stream twins at the price, and `json.stream-mt4.l13` +160 B (+2 pledged), `skewed.stream-mt4.l13` +3 B, `zeros.stream-mt4.l13` +3 B. The last three are the near class's strip contract: `strip_domain` maps `Near` onto the default row's strip so near frames keep their pinned MT grid, and that strip is the far class's reach, so their level-13 job grid follows the row to 8 MiB. The same artifact is the only movement in the full 120-cell sweep (json.best.bulk-mt +2 B, json.best.stream-mt +160 B, skewed.best.stream-mt +3 B, zeros.best.stream-mt +3 B); every other cell reproduces byte for byte.

Gates: `cargo nextest run -p zstdx --lib` 607 passed, `--no-default-features` 330, `--cargo-profile release` 618 (1 skipped), `--cargo-profile paranoid` 623 (1 skipped), all at `-j 1` because the box's parallel process pool crosses its memory ceiling on the MT window tests. The bulk, bulk-mt and stream dumps above are the byte gate; the ratio pair above is the size gate.

### The Best tier's admission as a one-sided entry floor (R136)

The R135 knee halved the Best cells' tree domain, which moved the residue under the descent body: at 32 MiB level 13 `textreal.best` now reads 14.94G instructions in 14.84G cycles (IPC 1.007) against libzstd 1.6.0's 10.94G in 11.24G (0.97), so the remaining gap is per-step volume at matched IPC rather than the miss term R133 measured at the stock 16 MiB domain. This lane re-decomposed that body at the cell's scale and took the one instruction class it found on the wrong side of the reference: the entry-domain admission.

Method: one `perf stat` pass per shape per side, then whole-program callgrind (`--branch-sim=yes`, twice: source-line annotation and `--dump-instr=yes` mapped through `addr2line -i` so the inlined core frames resolve), all on `prof enc 13 1 bench/corpus/<shape>.raw` with a `--profile bench` build on both sides (the base side rebuilt from `bf6f9d61` under the same profile; a `--release` base against a `--profile bench` candidate reads 1.5 percent slow on this host, which is larger than the effect).

Event set at 32 MiB textreal (callgrind `Bc`, so no source change moves it): 10,120,025 `find_best` calls, 54,239,256 descent steps, 91,290,110 batch-sort steps, 42,315,201 unsorted-chain steps, 27,010,280 fill positions and therefore **187,846,000 admission tests**.

The per-site split of the encode's 14,535.4M instructions (source-line callgrind annotation of one pass; the finder's two instantiations together carry 12,126.7M, the rest is the driver and the emit):

<!-- prettier-ignore -->
| site, 32 MiB textreal level 13 | Ir | share | branches | mispredicts |
|---|---:|---:|---:|---:|
| `Admit::admits`, three loops inlined | 640.4M | 4.4% | 371.5M | 27.7M |
| batch-sort loop body (lines 344-381) | 1,194.6M | 8.2% | | |
| descent loop body (lines 625-683) | 957.4M | 6.6% | | |
| ordering-byte compares, both loops | 624.0M | 4.3% | 145.5M | 65.9M |
| equal-tail test, batch sort | 288.3M | 2.0% | 91.3M | 62 |
| unsorted-chain walk (lines 556-580) | 160.8M | 1.1% | 50.9M | 9.2M |
| compare, `count_from_long` and its kernel | 1,891.1M | 13.0% | | |
| `core::cmp` (mostly the two `min` sites) | 769.0M | 5.3% | | |
| ring-slot, window-index and `Option` arithmetic | 2,516.5M | 17.3% | | |
| line-0 spills and inline-expanded core frames in `dubt.rs` | 2,709.0M | 18.6% | | |
| fill (`fill_range`, lines 737-751) | 212.9M | 1.5% | | |

The admission's 640.4M did not include its own spill reloads (the `Admit` pair lives on the stack: `mov 0x68(%rsp),%rax` inside the test), and it ran two branches per step, the `v != 0` null test and the window compare. The null test exists for one case: the null link's stored 0 rebuilds as an in-window distance once a read position sits just past a 4 GiB boundary (R132's phantom band). libzstd pays neither, because its window floor is a one-sided `matchIndex > windowLow` and its walk never looks below `curr` (its `assert(matchIndex < curr)`).

The landing restates the admission as the floor `pos_low - (span_d - 1)` and tests `v >= floor`, one compare, one branch, no spill pair. Two of the window's three edges then need no test: the floor is at least 1 on all three sites (`pos_low >= span_d` because the read position is behind the window base and the span never exceeds the window), so it rejects the null link's 0 by itself; and the upper edge is the tree's own invariant, because every value a walk follows is strictly older than the read position — the head and every chain link were written by an earlier read or by a fill of a position below this one, and a descent writes only an admitted candidate as a child, so the edges only go older. The debug walls restate the two-sided window for that reason: `admits` asserts that an admitted value also lands inside `[floor, pos)` (across the 4 GiB wrap), so a broken invariant fails as a debug assert instead of admitting a future position, and that assert is clean over the bulk, bulk-mt and streaming ladders under `--profile paranoid` and over 27 `prof enc` cells at rows 13/14/17 on `bench/big` and the real corpus.

The band is the price. A read position whose low 32 bits sit below `span_d` — only reachable by crossing a 4 GiB boundary — has a wrapped floor, and loses the candidates whose stored form wrapped past that boundary, i.e. the newest `pos_low` positions behind it. The old form admitted those and rejected the null link separately; the new one rejects both, so such a position parses sparser. Never a false match, and at most one span per 4 GiB of input.

Counters, whole encode, one pass a side: textreal 14,535.4M to 13,661.1M instructions (-6.01%), branches 1,965.7M to 1,781.4M (-9.38%, 184.2M fewer conditional branches against 187.8M admission tests) and mispredicts 173.62M to 168.78M (-2.79%); jsonreal 5,610.2M to 5,398.0M (-3.78%) and 62.64M to 60.40M mispredicts (-3.58%). `perf stat`'s deterministic instruction count reads 14,635.4M to 13,761.2M on textreal (-5.97%) and 15.60G to 15.26G cycles. The removed 874M are 4.7 instructions and one branch per admission test, the spill pair included.

Walls, position-alternating interleaved A/B of the two `--profile bench` builds in one locked batch (`prof enc <level> 1 <payload>` and `prof enc-stream-read <level> 1 <payload> 1`, 6 to 10 rounds a side, per-round medians):

<!-- prettier-ignore -->
| cell | session 1 base | landed | ratio | session 2 base | landed | ratio |
|---|---:|---:|---:|---:|---:|---:|
| textreal.best (13) | 2.7355 s | 2.6540 s | 1.031 | 2.9115 s | 2.8450 s | 1.023 |
| textreal.best.stream-st (13) | 2.8280 s | 2.7510 s | 1.028 | 2.8445 s | 2.8130 s | 1.011 |
| jsonreal.best (13) | 0.7150 s | 0.6980 s | 1.024 | 0.7240 s | 0.7170 s | 1.010 |
| dll100.best (13) | 2.9450 s | 2.8810 s | 1.022 | 2.9905 s | 2.9275 s | 1.022 |
| textreal.balanced (9, byte-identical control) | 0.5260 s | 0.5240 s | 1.004 | 0.5260 s | 0.5240 s | 1.004 |
| text.best (prof loop, 176 ms) | 0.1755 s | 0.1780 s | 0.986 | - | - | - |

The cell converts at 0.34G cycles for the 0.874G removed instructions, one cycle per 2.6 — the same conversion the R133 compare cut measured, so the admission test was issuing under the count loop's slack and none of it was the bound. `text.best` is the one cell that reads slower, 1.4 percent on its 176 ms prof loop, whose own recorded per-round spread is 0.854 to 1.207; it is byte-identical, so the reading is the timer's resolution on a 30 ms matrix cell.

Gates: bulk `dump --all-levels` 42 of 42, bulk `--workers 4` 42 of 42, `dump --stream --all-levels` 168 of 168 and the 120-cell `ratio` sweep byte table identical to the base build; the same bulk and stream ladders under `--profile paranoid` identical with every wall on. Suites at `-j 1`: 612 debug, 607 release, 331 no-default-features, 612 paranoid.

### The Best tier's ladder pricing (R137)

The R136 residue named the lazy ladder's fused per-candidate pricing as the Best rows' next lever, so this round priced it at the cell's scale before building anything. Whole-program callgrind on the full 32 MiB `textreal.raw` and `jsonreal.raw` at level 13, with a throwaway counter build on the same pass, reads the two cells at 14,040.6M and 5,529.4M instructions with the DUBT finder at 83.4 and 82.7 percent of them, and pins the events at 10,133,445 searches, 54,239,488 descent steps, 17,263,888 strictly improving candidates, 91,290,110 batch-sort steps and 23,411,306 fill positions on textreal.

The pricing itself is 12.7 instructions per improving candidate: `lazy_price`'s `off > 3` row 115.0M and `scale_value`'s `s * len / 4` row 104.6M, 219.6M or 1.56 percent of the cell (jsonreal 13.5 per candidate, 41.7M, 0.75 percent). The booking around it that no table removes is 150.5M (the off-base row 51.8M, the argmax compare 34.6M, the candidate store 64.1M), and the driver's own pricing is another 351.7M (the literal scale's four gathers 205.2M, the store gate 79.7M, its argmax combine 66.8M), so everything the ladder prices with is 721.8M, 5.14 percent. The same events put the descent's volume on the compare (1,961.9M, 36.2 instructions per step), the two common-prefix bounds (918.5M), the ordering byte compares (636.5M), the ring-slot resolve (287.9M) and the two loop lines (533.8M).

No form of the pricing cleared the round's bar, so nothing landed; the ceiling arithmetic, the per-candidate booking rows and the reopen condition are in [negative/matchers.md](../negative/matchers.md#the-best-tiers-fused-per-candidate-pricing-r137).

### The DUBT descent's step census (R137)

The descent's step volume is what the R137 ladder pricing left as the Best rows' reopen condition, so this lane pinned where a descent's steps sit rather than what they cost. Vehicle: one relaxed atomic add per event from a throwaway stat block in `dubt.rs`, deleted with the round, read on the same `--profile bench` build and the same single `prof enc 13 1` pass per shape over the full 32 MiB `bench/corpus/{textreal,jsonreal}.raw`. The instrument reproduces the R137 pinned events exactly where they overlap: 54,239,488 descent steps on textreal and 9,693,119 on jsonreal, so every share below divides the same denominators. Descents are counted at the sorted walk; the 13,420 textreal and 53,461 jsonreal `find_best` calls absent from the first row return on the rep path's early insert exit and never enter the walk.

<!-- prettier-ignore -->
| per descent, 32 MiB level 13 | textreal | jsonreal |
|---|---:|---:|
| descents reaching the sorted walk | 10,120,025 | 2,581,515 |
| descent steps | 54,239,488 | 9,693,119 |
| mean steps per descent | 5.360 | 3.755 |
| steps after the descent's last argmax update | 20,666,315 (38.10%) | 4,316,698 (44.53%) |
| steps whose count extended zero bytes past the carried bound | 17,885,546 (32.98%) | 3,125,840 (32.25%) |
| compared extension bytes | 215,306,617 | 122,491,902 |
| mean extension per step | 3.97 B | 12.64 B |
| steps where the carried bound sits below the incumbent and the count then passes it | 14,684,497 | 2,742,213 |
| descents carrying at least one such step | 8,861,939 | 1,856,846 |
| descents whose argmax candidate is shorter than the longest visited length | 819,695 | 85,950 |
| descents with no literal-offset candidate | 1,244,987 | 699,004 |
| exits: budget / admission / `OPT_NUM` or block end | 89,563 / 10,030,230 / 232 | 21,509 / 2,558,668 / 1,338 |

The step-count histogram, in descents per count, where the last bucket is the 16-compare budget:

<!-- prettier-ignore -->
| steps | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal | 1,069,070 | 791,164 | 803,624 | 870,027 | 948,293 | 989,941 | 962,920 | 874,333 | 745,541 | 603,348 | 464,485 | 339,674 | 238,118 | 160,438 | 103,865 | 65,621 | 89,563 |
| jsonreal | 595,075 | 367,867 | 262,404 | 219,973 | 204,802 | 193,204 | 171,780 | 150,836 | 113,472 | 88,903 | 63,171 | 45,422 | 33,077 | 22,912 | 16,034 | 11,074 | 21,509 |

The split by exit is the shape of the walk: 99.1 percent of descents end at the admission, i.e. at the tree leaf or the window floor, and 0.885 percent at the 16-compare budget, whose bucket count equals that exit count by construction. The `cidx <= prune_idx` ring prune never fires on either shape, which is R135's arithmetic read as an event. The walk is therefore the insertion path: its length is the tree's depth at that position, and the mean 5.360 is that depth. The 38.10 percent of steps after the last argmax update are the same insertion path's tail.

Of the two counts a step pays, the extension is small and concentrated: the bound alone decides a third of the steps, and the whole descent extends 215.3M bytes over 54.24M steps on textreal. The argmax is not the longest visited candidate in 9.24 percent of the textreal descents that carry a candidate (4.57 percent on jsonreal), because the ladder prices length against the offset's class.

The refusal that reads these numbers is in [negative/matchers.md](../negative/matchers.md#common-prefix-bounded-subtree-pruning-in-the-dubt-descent-r137).

### The Best tier's head-table and tree-domain frontier at the cell's scale (R137)

R135 took the far repeat class's tree domain to 8 MiB and left the class's head table unpriced: 2^22 buckets of u32, 16 MiB, keyed on the same 5-byte tree hash as the ring. A smaller head log collides more positions into one bucket and loses chain links, a larger one cuts collisions at 16 MiB per log. This lane measured the two-dimensional frontier, head bucket log crossed with tree domain log, the Best tier's row 13 at 32 MiB, bulk single-thread, and took no point.

Method: a throwaway `ZSTDX_BT_HASH_LOG`/`ZSTDX_BT_DOMAIN_LOG` probe overrode the btlazy rows' geometry after the frame class resolved, so one build covered every cell. Sizes come from one in-process sweep per payload. Wall is two locked sessions of `prof enc 13 1 <payload>` with one process per geometry, geometry order rotated per repetition inside each session, median of 6-10 readings per cell across the two sessions. The same-process spread is 2-5 percent on jsonreal and dll100 and up to 10 percent on textreal, so the sub-2-percent rows below sit inside the noise floor either way.

Bytes against each payload's own stock geometry (delta, positive is sparser). The head log runs H20 to H24 at the class's domain; the table's own footprint runs 4, 8, 16, 32 and 64 MiB.

<!-- prettier-ignore -->
| payload, level 13 bulk ST | class | stock bytes | H20 | H21 | H22 | H23 | H24 |
|---|---|---:|---:|---:|---:|---:|---:|
| jsonreal | Far, 8 MiB domain | 2,865,174 | +333 | +50 | 0 | -80 | -170 |
| textreal | Dense, 4 MiB domain | 10,031,681 | +945 | +296 | 0 | -364 | -406 |
| dll100 | Dense, 4 MiB domain | 19,565,854 | +806 | +350 | 0 | -164 | -192 |

Wall medians at the class's own domain, seconds per 32 MiB (textreal 32 MiB, dll100 100 MiB) with the ratio to the stock row. jsonreal reads `Far` and its stock is H22 at the 8 MiB domain; textreal and dll100 read `Dense` and their stock is H22 at the 4 MiB domain.

<!-- prettier-ignore -->
| cell | H20 | H21 | H22 | H23 | H24 |
|---|---:|---:|---:|---:|---:|
| jsonreal.best | 0.740 (1.036) | 0.722 (1.011) | 0.714 (1.000) | 0.751 (1.052) | 0.717 (1.004) |
| textreal.best | 3.311 (1.079) | 3.219 (1.049) | 3.070 (1.000) | 3.066 (0.999) | 3.388 (1.104) |
| dll100.best | 3.689 (1.089) | 3.482 (1.027) | 3.389 (1.000) | 3.452 (1.019) | 3.407 (1.005) |

The domain axis at H22 reproduces R134 and R135's frontier, which is the session's own calibration: jsonreal's 4, 8 and 16 MiB points run 0.870, 1.000 and 1.165 of the 8 MiB wall for +146,446, 0 and -115,909 B, and textreal's 4, 8 and 16 MiB points run 1.000, 1.368 and 1.549 for 0, -162,323 and -284,869 B. dll100 keys its domain to the compare-volume class, so its grid carries the head axis alone.

No cell clears the 2 percent bar at unchanged-or-better size. The size side of the whole head axis spans 0.001 to 0.012 percent: H23 and H24 are the uniformly denser logs and buy 80, 364, 164 B and 170, 406, 192 B, H20 costs 333, 945 and 806 B, and the wall side moves against those signs on two of the three payloads. The refusal record and the reopen condition are in [negative](../negative/matchers.md#the-best-tiers-head-table-axis-at-the-cells-scale-r137).

### The DUBT descent's LCP-prune census (R141)

R137 left one reopen condition on the descent: an order structure that states a subtree's longest common prefix. This census measures how much of the descent a prefix bound can prune and what the cheapest per-node prefix field costs. It is measured on the full 32 MiB payloads at level 13 with a throwaway stat block inside `dubt.rs` (relaxed atomics plus a side array for the field, deleted with the round) and one `prof enc 13 1 <payload>` pass per payload. Each payload runs in a fresh process: reusing the pooled matcher across two files keeps the first frame's heads, and jsonreal then reads 12,701,540 descents over 63,932,607 steps against its fresh 2,581,515 over 9,693,119.

The prune rule. A step at node `n` computes `a = LCP(pos, n)`. When every key `k` below `n` satisfies `LCP(k, n) > a`, then `LCP(pos, k) = a` for all of them and every key's ordering byte is `n[a]`, so the rest of the walk is the extreme spine: it takes the same side at every step and needs no count. The bound is the subtree's common prefix length, and a per-node field holding a lower bound of it is maintained by the descent's own count (`p[n] = min(p[n], ml)`), so the prune test and the field clamp are one comparison.

Events and geometry per 32 MiB encode. The count calls are the two walks' steps, matching R140's census exactly.

<!-- prettier-ignore -->
| level 13, 32 MiB bulk ST | textreal | jsonreal |
|---|---:|---:|
| tree class, ring, head table, window, compares | Dense, 32 MiB, 16 MiB, 4 MiB, 16 | Far, 64 MiB, 16 MiB, 8 MiB, 16 |
| `find_best` descents | 10,120,025 | 2,581,515 |
| descent steps (mean) | 54,239,488 (5.360) | 9,693,119 (3.755) |
| batch-sort descents | 16,789,123 | 5,711,245 |
| batch-sort steps (mean) | 91,290,110 (5.437) | 23,352,285 (4.089) |
| count calls | 145,529,598 | 33,045,404 |

The ceiling of any prefix-bounded prune that keeps the insertion path, measured by walking the chosen child's whole sorted subtree and comparing its true minimum `LCP(k, n)` against `a`. One descent in 512 is sampled, so the sampled step counts are 1/512 of the rows above. The claim itself is checked in the same build: every step after a fire keeps the fire step's count and takes the same side, and 105,530 sampled textreal steps and 19,252 jsonreal steps read zero violations of either, so a fired suffix is a spine by measurement.

<!-- prettier-ignore -->
| oracle, 32 MiB level 13 | textreal | jsonreal |
|---|---:|---:|
| descent steps prunable | 3,719 of 105,936 (3.51%) | 1,904 of 18,932 (10.06%) |
| descents firing at least once | 15,929 of 19,766 (80.6%) | 3,880 of 5,042 (77.0%) |
| batch-sort steps prunable | 7,034 of 178,301 (3.94%) | 3,514 of 45,610 (7.70%) |
| batch-sort descents firing | 29,231 of 32,791 (89.2%) | 10,670 of 11,155 (95.6%) |
| prunable count calls | 5.50M of 145.5M (3.78%) | 2.77M of 33.0M (8.39%) |

The cheapest sound field. A `u32` per ring position holds the subtree's prefix lower bound; a node that acquires a whole subtree in one step needs the acquisition init `min(p_old, first ml)` (the new bucket head acquires the old bucket tree, the batch-sort node acquires its chain link's subtree).

<!-- prettier-ignore -->
| sound field, 32 MiB level 13 | textreal | jsonreal |
|---|---:|---:|
| descents firing | 529,411 (5.23%) | 319,154 (12.4%) |
| descent steps pruned | 139,470 (0.257%) | 175,038 (1.81%) |
| batch-sort descents firing | 394,039 (2.35%) | 421,604 (7.38%) |
| batch-sort steps pruned | 132,457 (0.145%) | 172,362 (0.738%) |
| field stores that lowered the bound | 1,193,754 of 145.5M (0.82%) | 1,088,094 of 33.0M (3.29%) |
| field bytes | +16 MiB on the 32 MiB ring | +32 MiB on the 64 MiB ring |

Price. R140 lane I put the compare's first-word `cmp` at 27.0 percent of textreal's 14.95G cycles over 145.5M count calls, 27.8 cycles per call, and textreal's whole compare class at 32.3 percent. The perfect bound's 5.50M pruned calls therefore price at 153M cycles, 1.02 percent of the cell (1.22 percent on the compare class), and jsonreal's 2.77M of 33.0M calls at the same per-call price read 1.77 percent of its 4.36G cycles. The field path costs one load and one compare per count call, about 3 instructions over 145.5M and 33.0M steps: 437M and 99M instructions, 163M and 86M cycles at R136's 0.373 and jsonreal's 0.87 cycles per instruction, i.e. 1.09 and 1.98 percent of the two cells. Both numbers are under the round's 2 percent bar before any implementation risk, so no form was built; the rule's derivation, the acquisition-init warning and the refusal are in the [matcher negative results](../negative/matchers.md#common-prefix-bounded-pruning-at-the-cells-scale-r141).

### The Best tier's narrow candidate signature (R141)

The `best-descent-candidate-signature` item prices the compare's candidate-side load at 27.0 percent of `textreal.best`'s cycles and its own `## Expected gain` at up to 168 ms per 32 MiB, with the node layout as the price. R140 lane L built the wide form, the candidate's leading 8 window bytes beside the two links, and refused it at +20.3 percent of the wall for the doubled ring. This lane prices the narrow forms that refusal left open (one `u32` slot, the `u8` and `u16` subsets of it, and the two alternative placements) on the cell's own scale, and lands nothing.

Method. Two `--profile bench` builds of this tree. The base build is stock. The probe carries a third `u32` slot per ring position, 12 B per position instead of 8, holding the candidate's leading little-endian window word, written at all three insert sites (the fill's range, the rep early exit and the descent's own-node write). The read path answers the compare and its ordering byte from that word whenever it differs inside the four bytes and falls back to the stock count otherwise; a freshness guard (`next_update - cand <= ring positions`, one subtract and one compare per step) rejects a slot that a newer congruent position has overwritten, which is the item's stale-signature hazard. `ZSTDX_BT_SIG_READ` selects the read path, so one build measures the layout alone and the layout plus the read path against the same binary. Neither mode moves a byte: `dump --all-levels` over the seven corpus shapes is identical in all 98 cells and `dump --stream --all-levels` in all 392, so the form is sound and its price is the only question.

Census, from a throwaway stat block in `dubt.rs` over both walks, one `prof enc 13 1` pass per payload. The rows are the compare's resolved length per count call, i.e. the item's 145.5M calls on textreal and 33.0M on jsonreal. A `w`-byte signature answers a call iff `ml < w`, because the ordering byte must come out of the same word.

<!-- prettier-ignore -->
| 32 MiB level 13 | calls | ml 0 | 1 | 2 | 3 | 4-7 | 8+ |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal, descent | 54,239,488 | 525,416 (0.97%) | 17,915 | 2,398 | 0 | 33,148,698 (61.1%) | 20,545,061 (37.9%) |
| textreal, batch sort | 91,290,110 | 593,801 (0.65%) | 26,986 | 2,645 | 0 | 58,983,340 (64.6%) | 31,683,338 (34.7%) |
| jsonreal, descent | 9,693,119 | 186,196 (1.92%) | 3,052 | 13 | 0 | 2,915,240 (30.1%) | 6,588,618 (68.0%) |
| jsonreal, batch sort | 23,352,285 | 144,134 (0.62%) | 2,988 | 74 | 0 | 6,934,417 (29.7%) | 16,270,672 (69.7%) |

The distribution follows the bucket key: the head table and the chain are keyed on the 5-byte tree hash, so a candidate in the walk's bucket agrees with the read position for at least the five hashed bytes in almost every case, and the compare resolves at 4 to 7 or past 8. The `{0, 1, 2}` tail is the hash-collision class, decaying about 30-fold per byte and reaching zero at 3 by the sample size. Over both walks a signature narrower than eight bytes therefore answers 0.80 percent of the calls on textreal and 1.02 percent on jsonreal, an 8-byte word 63.3 and 29.8 percent.

Wall. Three-position interleaved A/B in one exclusively locked batch, one `prof enc 13 1` pass per side, order rotated per round, six rounds on textreal and ten on jsonreal. Per-round ratios against the base build, medians:

<!-- prettier-ignore -->
| cell | base median | layout only | layout + read | ratio layout/base | ratio read/base | ratio read/layout |
|---|---:|---:|---:|---:|---:|---:|
| textreal.best (13) | 2.6425 s | 3.1095 s | 3.1365 s | 1.186 | 1.191 | 1.002 |
| jsonreal.best (13) | 0.7365 s | 0.7760 s | 0.7820 s | 1.054 | 1.062 | 1.009 |

The narrow form pays 18.6 and 5.4 percent of the wall for four ring bytes per position, and the read path is 0.2 and 0.9 percent slower than the layout alone, i.e. inside the per-round spread of the same binary. The recorded 16 B point is R140's +20.3 percent on textreal, so the frontier is flat between 12 and 16 B per position and the first four bytes carry almost all of the price: the ring crosses 32 to 48 MiB beside the 16 MiB head table.

Counters, one `prof enc 13 1` pass per side under `perf stat -e cycles:u,instructions:u,ls_dmnd_fills_from_sys.all`, shared machine lock so the fill and instruction columns are the readings:

<!-- prettier-ignore -->
| 32 MiB level 13 | base | layout only | layout + read |
|---|---:|---:|---:|
| textreal cycles | 14.198G | 16.950G | 17.487G |
| textreal instructions | 13.666G | 15.858G | 16.286G |
| textreal demand fills | 208.55M | 210.61M | 218.55M |
| jsonreal cycles | 3.957G | 3.993G | 4.162G |
| jsonreal instructions | 4.834G | 5.383G | 5.481G |
| jsonreal demand fills | 99.34M | 100.34M | 101.30M |

The read path adds 7.9M demand fills on textreal (3.8 percent): a 12-byte stride puts one node in eight across a cache-line boundary, and the signature load is the access that demands the second line. `l1-dcache-loads` and `l1-dcache-load-misses` read 8.349G and 222.2M on the base build against 9.372G and 239.6M on the read path, so the signature costs a load and a compare on every step and repays them on 0.8 percent of them. R140's 8-byte form answers 63 percent of the calls and keeps the 16-byte stride line-aligned; it removed 3.6M fills net. This width answers 1 percent of the calls and costs fills. The refusal and the frontier are in [negative/matchers.md](../negative/matchers.md#the-best-tiers-narrow-candidate-signature-r141).

### The Best tier's descent child pair and prefetch (R143)

The tier's instruction side is closed: R142's three byte-identical ablations cut 3.60 percent of the cell's instructions for no wall, and R140 cut 540.9M more for zero cycles. This lane took the lever the tier's own diagnosis names, the descent's dependent-load chain. The step's child link is loaded behind the count and the ordering compare and is L2 or L3 served, so the landed form reads the parent's 8-byte slot pair once, which supplies both children's ring addresses, and prefetches both children's lines before the compare. That takes 2.3 to 2.7 percent of the wall off `textreal.best` and reads flat on `jsonreal.best`. No byte moves: `dump --all-levels` is identical in all 98 cells and `dump --stream --all-levels` in all 392.

Method. Three release builds of this tree with `codegen-units = 1`: stock, the pair read alone (one unaligned `u64` read of the two `u32` slots, the compare selecting the half), and the pair read plus the two `prefetch_l1` hints, which is the landed form. Each pass is `prof enc 13 1` over the full 32 MiB `bench/corpus/{textreal,jsonreal}.raw` and its xor is checked against the stock frame. Walls are interleaved A/B under the exclusive machine lock, order rotated per round, medians of twelve position-balanced rounds a side on the real payloads and eight on the synthetic cells; two further sessions repeat the landed form against stock and against the pair-only build. Counters are five interleaved `perf stat -e cycles:u,instructions:u,L1-dcache-load-misses:u,cache-misses:u` passes a side. The cache column is whole-program callgrind with `--cache-sim=yes`, one pass a side per payload.

**The pair read alone is a loss.** The descend step loads one child link and writes the other, so the pair's second half has no load to remove: the read widens the one 4-byte load into an 8-byte load and adds a shift on the smaller arm. It reads +0.69 percent of `textreal`'s instructions (14.04G to 14.14G) and +0.29 of `jsonreal`'s (4.961G to 4.976G) for a wall of 0.9983 on `textreal` and 0.9771 on `jsonreal`, both inside the host's spread. Its only use is supplying both children's addresses for the prefetch without a second load.

**The prefetch is the term.** Wall medians, the first session's three-position rotation:

<!-- prettier-ignore -->
| 32 MiB level 13 | stock | pair only | landed | pair/stock | landed/stock | landed/pair |
|---|---:|---:|---:|---:|---:|---:|
| textreal.best | 3.2585 s | 3.2530 s | 3.1830 s | 0.9983 | 0.9768 | 0.9785 |
| jsonreal.best | 0.7645 s | 0.7470 s | 0.7670 s | 0.9771 | 1.0033 | 1.027 |

The two repeat sessions read `textreal` at 0.9726 (per-round median over 16 rounds against stock, the landed build faster in 15 of 16 rounds) and 0.9803 against the pair-only build, and `jsonreal` at 1.0032 and 0.9952 against the same two sides, i.e. flat. The synthetic Best cells carry no verdict at these cell sizes: text 0.9972, json 0.9545 and skewed 1.0439 over eight rounds on 57 to 418 ms cells whose per-round spread is 10 to 20 percent.

Counters, medians of five interleaved passes a side:

<!-- prettier-ignore -->
| 32 MiB level 13 | textreal stock | textreal landed | jsonreal stock | jsonreal landed |
|---|---:|---:|---:|---:|
| cycles | 15.20G | 14.83G | 3.940G | 3.979G |
| instructions | 14.04G | 14.96G | 4.961G | 5.110G |
| L1-dcache-load-misses | 225.6M | 241.5M | 147.8M | 151.1M |
| cache-misses | 154.7M | 167.1M | 34.78M | 36.44M |

The landed form pays 6.6 percent of the instructions on `textreal` and 3.0 on `jsonreal`, most of it the two `ring_base` address computations per step (the two prefetch instructions themselves are 108.5M and 19.4M). The extra misses are the prefetches that find the line outside L1: 15.9M of 108.5M on `textreal` (14.6 percent) and 3.3M of 19.4M on `jsonreal` (17.0 percent), with 12.4M and 1.66M extra generic cache misses, i.e. 11.4 and 8.6 percent of the prefetches. These are the fetches the demand path would issue later, moved ahead of the compare; the wall follows only on `textreal`, whose walk is the deeper one per byte.

The demand stream itself is unchanged, which is why the cache simulation shows nothing: callgrind reads `textreal` at 3,715.4M data reads and 175.46M D1 read misses on stock against 3,712.8M and 175.53M landed, and 10.13M against 10.14M last-level read misses; `jsonreal` reads 1,379.0M and 105.29M against 1,355.1M and 105.27M, and 2.985M against 2.986M. A prefetch is not a load, so the simulation prices the hint at zero. The counter deltas above are the only instrument that sees it.

The chain, whole-cell counters divided by R137's descent-step census:

<!-- prettier-ignore -->
| 32 MiB level 13 | textreal stock | textreal landed | jsonreal stock | jsonreal landed |
|---|---:|---:|---:|---:|
| descent steps | 54,239,488 | 54,239,488 | 9,693,119 | 9,693,119 |
| instructions per step | 259.6 | 276.6 | 511.9 | 527.3 |
| cycles per step | 280.2 | 273.4 | 406.5 | 410.6 |
| L1-dcache-load-misses per step | 4.159 | 4.453 | 15.25 | 15.59 |
| cache-misses per step | 2.852 | 3.081 | 3.588 | 3.759 |

`textreal`'s chain is deeper per byte (54.2M steps over 32 MiB against 9.7M) and its walk is the cell's binding term, so removing 6.8 cycles per step from 280 is what the wall reads. `jsonreal` runs 15.3 L1 misses per step and 68 percent of its compares resolve past 8 bytes against `textreal`'s 38 percent, a longer serial count between the hint and the child's load, and the same hint converts nothing there.

**Verdict.** Landed. The pair read is the prefetch's enabler and the prefetch is the wall: 2.3 to 2.7 percent on `textreal.best`, flat on `jsonreal.best`, +6.6 percent of `textreal`'s instructions on a tier whose instruction side is closed. Both ladders diff empty, `cargo fmt`, the workspace nextest suite, the `--no-default-features` suite and the paranoid profile are green, and `cargo check -p zstdx --target s390x-unknown-linux-gnu` covers the big-endian arm: the slots are native `u32`s, so the pair's halves swap there before use and the read is not a little-endian load.

The open forms: the hint costs two `ring_base` computations because both children are prefetched before the outcome is known, and the selected-child form, one address computation issued inside the ordering arm, is measured and refused at 1.027 of `textreal.best`'s wall and 1.019 of `jsonreal.best`'s for a 4.6 and 2.4 percent instruction cut, because the lead time is what the hint sells ([negative/matchers.md](../negative/matchers.md#the-best-tiers-descent-hint-price-r143)). A placement two steps ahead, or a host with a narrower A/B so the `jsonreal` reading resolves the 0.3 percent it now cannot, reopen the same cell.

### The DUBT descents' loop layout and frontend delivery (R143)

The prefix tier's LCP prune is refused by its own census, so the descent's remaining lever is codegen: the tier's instruction counts sit near the floor and the recorded line-straddle case moved 9.7 percent of cycles at +0.06 percent instructions. This lane read the descents as a layout target: the loop spans against the 64-byte line grid, the op-cache and frontend delivery, and the wall of a form that changes only the span.

Loops, from the release binary's own disassembly (`objdump -d` on `--release`, one `--profile release` build with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only` for the source map, byte offsets and spans verified equal in the shipped build). The shipped `find_best_inner` instantiation is `<DubtFinder<5, true>>`, 65.1 percent of `textreal`'s cycles at level 13, and `<5, true, false>` another 25.7.

<!-- prettier-ignore -->
| loop | shipped span | bytes | 64-byte lines | head phase | static insns |
|---|---|---:|---:|---:|---:|
| `find_best` descent (`while nb > 0`) | 0x3f5910 to 0x3f5d47 | 1079 | 18 | 16 | 283 |
| `insert_dubt1` descent, batch-sort copy A | 0x3f5430 to 0x3f5653 | 547 | 10 | 48 | 109 |
| `insert_dubt1` descent, batch-sort copy B | 0x3f55d4 to 0x3f5809 | 565 | 10 | 20 | 111 |

Both walks start at an arbitrary line phase and each spans 10 to 18 lines, because the inlined compare alone is 640 of the read walk's bytes. The line-straddle class does not apply: the recorded tax is a 27 to 30-byte loop split across one boundary, and a 547-byte body cannot be moved inside one line at any phase.

Frontend delivery, three `perf stat` passes of `prof enc 13 1 bench/corpus/textreal.raw` pinned to one core. The group multiplexed at 62.5 percent, so the readings are ratios.

<!-- prettier-ignore -->
| 32 MiB level 13 | pass 1 | pass 2 | pass 3 |
|---|---:|---:|---:|
| instructions | 14.061G | 13.988G | 14.031G |
| cycles | 26.562G | 25.900G | 28.016G |
| op-cache dispatches | 26.663G | 27.977G | 28.952G |
| decoder dispatches | 0.244G | 0.646G | 0.538G |
| op-cache accesses | 5.371G | 5.918G | 6.177G |
| op-cache misses | 49.5M | 108.7M | 97.8M |
| `de_no_dispatch_per_slot.no_ops_from_frontend` | 24.02G | 19.71G | 20.54G |

The op cache delivers 99.3 to 99.5 percent of the dispatched ops and misses 0.9 to 1.8 percent of its accesses, so the frontend has nothing to recover. The dispatch slots sit empty from the frontend for 0.76 to 0.86 of every cycle, which is the load-latency regime R140 lane I measured at 27.8 cycles per compare, not a delivery regime. The loop's span is therefore unused as a cycle lever at this scale.

The priced form. The descent's compare was outlined behind a `#[inline(never)]` leaf called from both descent sites, the largest span change available without touching the compare's shape: the read walk falls to 429 bytes and 8 lines, the fill walk's copies fall by the same 640-byte block. The layout half of the claim holds and the wall does not.

<!-- prettier-ignore -->
| 32 MiB level 13 | base | outlined compare |
|---|---:|---:|
| `find_best` descent span | 1079 B, 18 lines | 429 B, 8 lines |
| instructions | 14.03G | 18.05G |
| op-cache dispatches | 27.86G | 36.21G |
| op-cache misses | 85.3M | 44.6M |
| op-cache miss rate | 1.2% | 0.65% |
| textreal.best wall, locked 6-round A/B | 2.912 s | 3.092 s (ratio 0.9325) |

The outlined leaf buys half the loop's line count and, with it, the highest op-cache hit rate this lane measured, and it costs 29 percent more instructions: 145.5M count calls each pay the leaf's argument setup and its reload of the spilled frame, and the six-round position-balanced A/B reads the base binary 7.2 percent faster on `textreal.best`. Instruction count and op-cache rate both move, the wall moves the other way, which is the R140 law again: an instruction that the next step's load address does not depend on is worth zero cycles. The form is a patch at `r143-treecode-out/r143-treecode-count-leaf.patch` and its refusal is in [negative](../negative/matchers.md#the-descents-loop-layout-r143).

### The Best tier's descent pair as work (R144)

R143 landed the descent's 8-byte slot-pair read plus two child-line prefetches and named the selected child's fetch as the round's open lever: the line the hint fetches is the line the next step's pair read wants, so a form that fetches both children before the compare, or carries the taken pair across the back edge, would turn the hint into the step's own work. This lane built the three spellings, prices them here against the landed build, and lands nothing: the tier's wall follows none of them.

**Method.** One release build per form against a stock build of the same commit (`codegen-units = 1`). Every pass is `prof enc 13 1` over the full 32 MiB `bench/corpus/{textreal,jsonreal}.raw` with the frame xor printed and checked against the stock frame. The forms are patches on the same base, `r144-h1.patch`, `r144-f2.patch` and `r144-w2.patch` under `zstdx-targets/r144-tree`, each beside the binary it measured (`bench-h1b`, `bench-f2b`, `bench-w2`). Instruction counts are one `perf stat -e instructions:u` pass, reproducible to under 0.01 percent on the same binary. All three forms are also byte-identical to the base build on both ladders, `dump --all-levels` in 98 frames and `dump --stream --all-levels` in 392, each `diff -r` empty. Walls are interleaved A/B pinned to one core under the exclusive machine lock, order rotated per round. The two positions of a pair differ by up to 5 percent on this host, in either direction and with the session, so the reading is the mean of the two position medians, which cancels that drift.

The forms. **h1** moves the pair read and both hints above the step's count, so they issue before the compare's bytes instead of behind them. **f2** is the candidate the round names: no hints at all, since each step demands both children's slot pairs and carries the taken one's pair and ring pointer across the back edge — the next step's pair is a register and the loop top computes no ring base, so the hint's fetch is the step's own load. **w2** keeps the landed form and adds the same two hints for the children's *window* lines, the next step's count line, i.e. the other fetch on the step chain.

Whole-encode instructions over R137's 54,239,488 textreal and 9,693,119 jsonreal descent steps:

<!-- prettier-ignore -->
| 32 MiB level 13 | textreal Ir | Ir/step | jsonreal Ir | Ir/step |
|---|---:|---:|---:|---:|
| landed (pair read + two child-line hints) | 14,959.99M | 275.9 | 5,110.36M | 527.2 |
| h1, pair and hints above the count | 14,804.00M (-1.04%) | 273.0 | 5,147.63M (+0.73%) | 531.0 |
| f2, both children demanded, pair carried | 14,420.30M (-3.61%) | 265.9 | 5,026.20M (-1.65%) | 518.5 |
| w2, landed plus two window-line hints | 14,932.28M (-0.19%) | 275.3 | 5,063.87M (-0.91%) | 522.4 |

Wall, the mean of the two position medians of the per-round form/base ratio, rounds a side:

<!-- prettier-ignore -->
| 32 MiB level 13 | landed median | form median | ratio | rounds |
|---|---:|---:|---:|---:|
| textreal.best, h1 | 2.7190 s | 2.7155 s | 0.9975 | 8 |
| textreal.best, f2 | 2.6340 s | 2.6735 s | 1.0102 | 12 |
| textreal.best, f2, second session | 2.6675 s | 2.6890 s | 1.0063 | 8 |
| textreal.best, f2, third session | 2.6625 s | 2.6690 s | 1.0074 | 6 |
| textreal.best, w2 | 2.7260 s | 2.7715 s | 1.0072 | 8 |
| jsonreal.best, f2 | 0.7125 s | 0.7085 s | 1.0027 | 8 |
| jsonreal.best, w2 | 0.7525 s | 0.7480 s | 0.9993 | 8 |

The per-round f2 ratios on the twelve-round session read 1.0165 1.0630 1.0246 1.0343 1.0229 0.9970 1.0233 0.9985 1.0163 0.9939 1.0218 0.9977, so the a-first rounds' median is 1.0224 and the b-first rounds' 0.9981, and the mean of the two is the reading. No form clears the round's 2 percent bar, and the largest instruction cut of the three, 3.61 percent of `textreal`'s cell, reads 0.7 to 1.0 percent *slower* wall in three independent sessions.

**The same-line census.** The last candidate asks how often the two children sit in one 64-byte ring line, where one fetch serves both. A throwaway counter build (`r144-child-line-census.patch`, `scan_census` feature) counts the steps that reach the pair read (R137's step totals include the 232 and 1,338 that break before it) and the two predicates: the children's slot offsets in one 16-slot line (`(low ^ high) < 16` in ring slots), and a child in the parent's own line.

<!-- prettier-ignore -->
| 32 MiB level 13 | pair-read steps | both children in one line | a child in the parent's line |
|---|---:|---:|---:|
| textreal | 54,239,256 | 4,426,435 (8.16%) | 12,246 (0.023%) |
| jsonreal | 9,691,781 | 1,083,964 (11.18%) | 7,411 (0.076%) |

The rate sits two orders of magnitude above the 8-of-2^22 a uniform ring index would read, because the ring slots are the source positions themselves and a bucket's repeat run inserts adjacent positions beside each other, so the two children of a node are near neighbours far more often than not. The saving is nevertheless bounded by one prefetch and its address computation on those steps, 13 to 18M instructions or 0.09 to 0.12 percent of `textreal`'s cell and 3 to 4M or 0.06 to 0.08 percent of `jsonreal`'s, and naming the case costs a compare and a branch on every step, 0.7 to 1.1 percent. The landed form already keeps one fetch there in the only sense that has a price: the second hint targets a line the first already has in flight, so it is an L1 access, not a fill. The child-in-parent line is 0.02 percent, which restates R143's five-orders claim from the census side.

**Verdict.** Refused, no code lands. The pair read is not on the step's binding chain — R140 measured the out-of-order engine issuing it speculatively in parallel with the compare's bytes — so making it the step's own load cannot shorten a chain it was never on, and the twin demand instead puts one more register-filling L1 load per step on the load queue: that is the 3.61 percent instruction cut that reads 1 percent slower. The window-line hint's flat wall says the same about the chain's other fetch. The refusal, the mechanism and the reopening are in [negative](../negative/matchers.md#the-best-tiers-descent-pair-as-work-r144).

### The json Best cell's search budget (R145)

The Best tier's cell-scale records are all on the real payloads and dll100. `json.best` is the one ladder cell that reads the `Near` class, it is the round's named cell at x0.46 and 78 MiB/s against libzstd-13, and its layout wanders 0.37 to 0.46 across passes. This lane censused its search and priced the effort counter, the per-node bookkeeping, the block split and the ring prune there. The descent body's forms are refused on record, so the counts are the new fact.

Cell. `prof enc 13 1 bench/corpus/json.raw`, 33,554,523 B in, 4,635,395 B out (ratio 7.24) in 0.401 to 0.465 s, 78 to 79 MiB/s on this session, which reproduces the matrix cell. `perf stat` over three encodes: 2.173G cycles, 6.872G instructions, IPC 3.16, 29.7M branch misses and 31.9M L1d load misses per encode, i.e. an issue-bound regime at 210 instructions per input byte (textreal's cell runs IPC 0.95 to 1.0).

Position counts, from a throwaway thread-local counter block in `dubt.rs` (patch `r145-bt-probe.patch` in the lane's target dir, deleted with the round):

<!-- prettier-ignore -->
| event, 32 MiB json level 13 | count |
|---|---:|
| `find_best` searches | 6,977,625 |
| descent steps (mean per search) | 17,169,435 (2.460) |
| descent exits: admission / budget / `OPT_NUM` / ring prune | 6,848,659 / 128,673 / 293 / 0 |
| improving candidates | 4,831,251 (28.1% of the steps) |
| unsorted-chain walk steps | 2,918,601 |
| batch-sort descents (mean per search) | 2,918,601 (0.418) |
| batch-sort steps (mean per sort) | 14,411,791 (4.938) |
| count calls (descent plus batch sort) | 31,581,226 (4.526 per search) |

The budget slope is json's alone and it is flat: the descent's 16 compares bind on 1.84 percent of the searches, the ring prune never fires (json's `chain_reach` and ring half ride the same `SHRINK_REACH` clamp), and 71.9 percent of the candidates the walk visits fail the accept bar (`ml > best_len`), so the search spends 2.46 steps per position on content the selection rejects. The batch sort is the second half of the bookkeeping: 14.4M sort steps against 17.2M candidate steps, all of them counts whose only product is the tree's order.

The effort knob, one throwaway `ZSTDX_BT_SEARCH_LOG` latch on the class resolution, three interleaved rounds per level on the same binary (bytes are deterministic, wall is the median):

<!-- prettier-ignore -->
| search log | B | Δ vs stock | MiB/s |
|---|---:|---:|---:|
| S2 | 4,707,999 | +1.566% | 106 to 109 |
| S3 | 4,644,593 | +0.198% | 83 to 87 |
| S4 (stock) | 4,635,395 | 0 | 78 to 79 |
| S5 | 4,635,541 | +0.003% | 76 to 77 |
| S6 | 4,635,258 | -0.003% | 73 to 74 |

The curve is a knee at the stock row on both axes: one step of budget more buys nothing in bytes (S5 and S6 sit inside the ladder's own ±0.15 percent geometry noise) and loses 3 to 8 percent of wall, and one step less buys 7.7 percent of wall (0.406 against 0.377 s medians) for 0.198 percent of size. **The budget is not the cell's wall**, which is what 98.2 percent admission exits and a 28.1 percent improve rate say: the search visits the tree's insertion path, and the counter that would shorten it is already at its knee. The S3 point is a ratio trade the operator has not authorized this round; the refusal with the three other candidates is in [negative/matchers.md](../negative/matchers.md#the-json-best-cells-search-budget-r145).

### The Best-tier search budget across the Dense and Far classes (R152)

R145 priced the `json.best` cell's search budget on the `Near` class and left the Dense and Far classes unmeasured; this pass finished that pricing on the same latch at level 13 bulk single-thread, per the R145 loan note. **The stock S4 row stays the knee on all three classes, and no default effort changes.**

**Method.** One throwaway `ZSTDX_BT_SEARCH_LOG` latch in `apply_level` overrides the btlazy rows' `OptKnobs::search_log` (patch `r152-bt-searchlog.patch` and the measured binary in `zstdx-targets/r152-ladder/`, reverted before the round's commit). Sizes are deterministic from `prof enc 13 1 <file>` (`xor` carries the frame length at one iteration, checksums off); wall is the median of five position-balanced interleaved rounds per level for `jsonreal` and `dll100` and nine for `textreal`, each payload in its own exclusive-lock hold, one fresh process per encode on base `71bb2882`. `textreal` and `dll100` resolve `Dense` at their heads and `jsonreal` resolves `Far`, so the three payloads cover both classes the loan note named; the latch reproduces R145's `Near` sizes on `json` exactly (S2 4,707,999; S3 4,644,593; S4 4,635,395; S5 4,635,541; S6 4,635,258). Corpus fingerprints are the R147 table's.

**The table.** `Δ vs S4` is frame bytes against the stock row, `median s` and `MiB/s` are the median encode wall, and `wall vs S4` is that median over the stock median.

<!-- prettier-ignore -->
| payload (class) | search log | frame B | Δ vs S4 | median s | MiB/s | wall vs S4 |
|---|---:|---:|---:|---:|---:|---:|
| textreal (Dense) | S2 | 10,539,717 | +4.700% | 1.088 | 29.4 | 0.491 |
| textreal (Dense) | S3 | 10,257,223 | +1.894% | 1.618 | 19.8 | 0.731 |
| textreal (Dense) | S4 (stock) | 10,066,586 | 0 | 2.214 | 14.5 | 1.000 |
| textreal (Dense) | S5 | 10,009,753 | -0.565% | 2.581 | 12.4 | 1.166 |
| textreal (Dense) | S6 | 10,000,008 | -0.661% | 2.740 | 11.7 | 1.238 |
| jsonreal (Far) | S2 | 2,969,874 | +3.262% | 0.342 | 93.6 | 0.508 |
| jsonreal (Far) | S3 | 2,913,255 | +1.293% | 0.482 | 66.4 | 0.716 |
| jsonreal (Far) | S4 (stock) | 2,876,056 | 0 | 0.673 | 47.5 | 1.000 |
| jsonreal (Far) | S5 | 2,868,425 | -0.265% | 0.866 | 37.0 | 1.287 |
| jsonreal (Far) | S6 | 2,870,511 | -0.193% | 1.136 | 28.2 | 1.688 |
| dll100 (Dense) | S2 | 19,853,662 | +1.412% | 1.723 | 58.0 | 0.680 |
| dll100 (Dense) | S3 | 19,693,434 | +0.594% | 2.107 | 47.5 | 0.831 |
| dll100 (Dense) | S4 (stock) | 19,577,206 | 0 | 2.535 | 39.4 | 1.000 |
| dll100 (Dense) | S5 | 19,524,579 | -0.269% | 3.062 | 32.7 | 1.208 |
| dll100 (Dense) | S6 | 19,507,744 | -0.355% | 3.423 | 29.2 | 1.350 |

**The knee and the operator trade.** On the `Near` cell the S4 row is a knee on both axes (S5 and S6 buy no bytes and lose 3 to 8 percent of wall; S3 buys 7.7 percent of wall for +0.198 percent of size). On `Dense` and `Far` the same row is still the turning point, but the slopes differ by class. Above stock, S5 and S6 do move bytes on all three payloads, unlike `Near`: `textreal` -0.565 and -0.661 percent for 1.166x and 1.238x wall, `dll100` -0.269 and -0.355 for 1.208x and 1.350x, `jsonreal` -0.265 and -0.193 for 1.287x and 1.688x; `jsonreal`'s S6 is 0.193 percent denser than stock but 0.072 percent sparser than S5 (2,870,511 against 2,868,425 B) at 1.31x S5's wall, so S6 is dominated by S5 inside the knob on that cell. Below stock, S3 and S2 cut wall much harder than on `Near`: `textreal` S3 0.731x for +1.894 percent and S2 0.491x for +4.700 percent of size; `dll100` 0.831x for +0.594 and 0.680x for +1.412; `jsonreal` 0.716x for +1.293 and 0.508x for +3.262. The marginal byte-per-wall rate is therefore steepest below stock (0.035 to 0.092 percent of size per 1 percent of wall for S2/S3 against 0.009 to 0.034 for S5/S6), so the stock S4 row remains the recommended default for every class; if an operator authorizes a class-specific ratio trade, S3 is the wall point with the best exchange (the cheapest size cost is `Dense` `dll100` at +0.594 percent for 17 percent of wall, the largest `Far` wall buy is `jsonreal` at 28 percent for +1.293 percent of size), and S5/S6 are not competitive with S3/S2 on that exchange. Per the loan note, the default effort is unchanged.

### The R146 encode-speed census

The last whole-ladder census is R139's, and the record's per-tier figures since then carry mixed dates, so this lane re-measured the shipped ladder at `a9d0ffe4` in one session. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** Cells are the matrix's interleaved per-round A/B medians at `--parallel 1`, one exclusive lock hold for the whole run, `--budget-ms 200` per side. Bulk: `matrix --mode enc-st --full-ladder --level 1,3,6,9,13,17,19 --shape json,text,skewed,random,textreal,jsonreal --file bench/big/dll100.raw`. Stream: `matrix --mode enc-stream --no-mt --full-ladder` with the same level list and `--shape textreal` (the harness also emits its `json` and `text` rows). The 32 MiB shapes are `json`, `text`, `skewed`, `random`, `jsonreal` and `textreal`; `dll100` is the 104,857,600 B payload at fingerprint `5ef484e5138aa800`.

Bulk single-thread, MiB/s of raw with the duration ratio:

<!-- prettier-ignore -->
| shape | l1 | l3 | l6 | l9 | l13 | l17 | l19 |
|---|---:|---:|---:|---:|---:|---:|---:|
| json | 674 x1.224 | 446 x1.048 | 168 x1.102 | 152 x0.771 | 80 x0.451 | 8 x0.802 | 3 x0.926 |
| text | 336 x1.476 | 330 x1.036 | 116 x1.189 | 869 x0.880 | 189 x1.120 | 119 x0.782 | 72 x0.817 |
| skewed | 2,688 x0.459 | 203 x1.092 | 2,421 x0.043 | 1,751 x0.041 | 553 x0.025 | 1,822 x0.002 | 1,867 x0.001 |
| random | 2,216 x0.926 | 2,208 x0.888 | 2,273 x0.735 | 2,289 x0.677 | 2,401 x0.099 | 2,456 x0.005 | 2,430 x0.003 |
| jsonreal | 909 x1.238 | 750 x1.149 | 269 x1.100 | 217 x1.014 | 46 x0.991 | 17 x0.829 | 9 x0.797 |
| textreal | 293 x1.545 | 242 x1.083 | 92 x1.228 | 61 x1.229 | 12 x1.285 | 7 x0.809 | 4 x0.968 |
| dll100 | 581 x0.908 | 435 x0.955 | 153 x1.153 | 154 x0.963 | 36 x1.079 | 16 x0.863 | 10 x0.944 |

Streaming single-thread at 64 KiB pulls, the same ratio:

<!-- prettier-ignore -->
| shape | l1 | l3 | l6 | l9 | l13 | l17 | l19 |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal | 300 x1.418 | 247 x1.012 | 93 x1.127 | 62 x1.057 | 12 x1.192 | 6 x0.783 | 4 x0.926 |

The shape of the ladder is now: every row from 17 up wins on every shape, 1 and 3 lose on the structured and real payloads and win on `skewed`, `random` and (level 1) `dll100`, the lazy band's level 6 loses on every shape except `skewed` and `random`, and the deep rows split by payload, with `json.l13` far ahead and `textreal.l13` the widest deep deficit.

Ranked by the wall each cell actually spends, `(x - 1)` times its share of the round's time, which is `(x - 1) * bytes / (rate * 1 MiB)`:

<!-- prettier-ignore -->
| rank | cell | x | ours MiB/s | deficit per payload |
|---:|---|---:|---:|---:|
| 1 | textreal.l13 bulk-st | 1.285 | 12 | 0.760 s / 32 MiB |
| 2 | textreal.l13 stream-st | 1.192 | 12 | 0.512 s / 32 MiB |
| 3 | dll100.l13 bulk-st | 1.079 | 36 | 0.219 s / 100 MB |
| 4 | textreal.l9 bulk-st | 1.229 | 61 | 0.120 s / 32 MiB |
| 5 | dll100.l6 bulk-st | 1.153 | 153 | 0.100 s / 100 MB |
| 6 | textreal.l6 bulk-st | 1.228 | 92 | 0.079 s / 32 MiB |
| 7 | text.l6 bulk-st | 1.189 | 116 | 0.052 s / 32 MiB |
| 8 | text.l1 bulk-st | 1.476 | 336 | 0.045 s / 32 MiB |
| 9 | textreal.l6 stream-st | 1.127 | 93 | 0.044 s / 32 MiB |
| 10 | text.l1 stream-st | 1.379 | 339 | 0.036 s / 32 MiB |

The `textreal.l1` cells (`x1.545` bulk at 0.060 s, `x1.418` stream at 0.045 s) would sit at ranks 7 and 10 of this list and are the running repcode-extend lane's, so they are excluded from the target choice. The two `textreal.l13` cells together carry 1.272 s of the census's 2.270 s total deficit, 56 percent, the bulk cell alone is 3.5 times the next cell, and the tier-summary habit of reading json's `x` would have named none of them.

**The named target: `textreal.l13`.** Both cells are the Best tier's btlazy2 row on real English prose, and the mechanism is recorded as closed on that tier: the body's byte-identical set (R142, 3.60 percent of the instructions for no wall), the descent's pair read and prefetch (R143, landed at 2.5 percent), and the pair as work (R144, 3.61 percent fewer instructions reads 0.7 to 1.0 percent slower wall) are all priced. This lane re-censused the cell at the census's own scale and refused it with its floor: 15.03G instructions in 14.05G cycles, IPC 1.07, 2.19G branches and 144M branch misses, 171M cache misses of 397M references per 32 MiB, which is a latency-bound descent at 259 cycles per step over the R143 step count, and instruction cuts there do not convert. The only form that shortens the chain is the node-carried candidate signature, priced at +20.3 percent of the wall for the doubled ring. The refusal and its reopening are in [negative/matchers.md](../negative/matchers.md#the-prose-best-cell-at-the-r146-census).

### The level-6 cascade on the real corpus (R146)

The census above reads the lazy band's level 6 as a loss on every compressible shape (textreal x1.228, text x1.189, jsonreal x1.100, dll100 x1.153) where level 3 sits at x1.083 or below, with no attribution. This pass measured what changes across levels 3, 6 and 9 on the two prose cells. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**What the level table resolves.** `dump --levels 3,6,9` plus `stmdiff --level` on the `cfg_dump,seq_dump` build resolves the same row for both shapes at every level, so no per-shape verdict separates textreal from text on this axis:

| level | matcher row | window | attempts / lazy / min_match | LDM | row-band verdict |
|---|---|---|---|---|---|
| 3 | dfast(H17, short 16) | W21, 2 MiB | none / 0 / 4 | off | `light=false`, `deep=false`, store Chain |
| 6 | row(rowLog 4, H19) | W21, 2 MiB | 8 / 1 / 5 | off | `light=false`, `deep=false`, store Chain |
| 9 | chain(C20, H21) + DUBT cold head | W26, 32 MiB, reach 4 MiB | 8 / 2 / 5 | on, 32,768 buckets x 16 entries, W26 | `bal_row=true`, `bal_store=RowHead` |

**What the frames decide.** 32 MiB bulk single-thread, per-block means over the fixed 128 KiB block grid; the block sizes are the emitted cell widths from the frame headers and the sequence counts are the encoder's own positioned parse (`seqstats --ref-frame`, `target/triples_ours.bin`):

| cell | frame B | libzstd B | sequences | seq/block mean (min..max) |
|---|---:|---:|---:|---:|
| textreal l3 | 11,896,929 | 11,895,743 | 3,414,400 | 13,338 (10,067..14,729) |
| textreal l6 | 11,001,818 | 10,952,448 | 3,037,826 | 11,867 (8,896..13,320) |
| textreal l9 | 10,388,175 | 10,442,826 | 2,948,256 | 11,517 (8,647..12,928) |
| text l3 | 8,379,687 | 8,389,670 | 2,748,920 | 10,738 (9,196..12,267) |
| text l6 | 7,458,974 | 7,443,598 | 2,370,221 | 9,259 (7,692..10,903) |
| text l9 | 642,448 | 640,329 | 195,252 | 763 (0..10,133, one zero block) |

The 3 to 6 step is the dfast-to-row swap at the same W21 window: 7.5 and 11.0 percent fewer bytes, 11.0 and 13.8 percent fewer sequences, and identical block widths on both shapes. The 6 to 9 step adds the W26 far class and LDM; on prose it buys 5.6 percent of the frame for 3.0 percent fewer sequences, while on the tiled synthetic corpus one 32 MiB window collapses the parse to 195,252 sequences at mean ML 171.12 against textreal's 10.21. That collapse is the corpus's tile period inside one window, so text's level-9 win (x0.882) is not a row decision, and level 6 is the only level where every compressible cell except jsonreal (whose level 3 is the worse cell) loses.

**Where the level-6 loss sits.** `perf record -F 4000` over `prof enc 6 6`, percent of cycles: `start_matching_row` 43.3 and its emit-and-fill closure 48.2 plus `encode_sequences` 4.0 on textreal, 43.8, 47.3 and 3.7 on text. The split is the same on both prose cells, and the closure's hottest block is `row_search`'s phase-1 candidate collection (mask walk, entry load, prefetch, buffer store) while the body's is the per-probe insert (hash, head byte, entry store). The term is instruction volume, not latency: `perf stat` over `prof enc` reads 1.623G Ir in 756M cycles at l3 and 5.770G in 1.889G at l6 on textreal, 1.120G in 559M and 4.576G in 1.515G on text, i.e. 3.55x and 4.09x the instructions at 2.50x and 2.71x the cycles. Emission volume does not explain it either: `seqstats --ref-frame` counts 3,037,826 against libzstd's 3,385,641 sequences on textreal l6 and 2,370,221 against 2,506,194 on text, at frames 0.45 and 0.21 percent larger.

Current `matrix --mode enc-st --full-ladder --level 3,6,9 --shape textreal,text --parallel 1 --budget-ms 300`: textreal x1.069, 1.221 and 1.228, text x1.040, 1.217 and 0.882. Level 6's row is libzstd's own L6 geometry (W21, H19, searchLog 3, lazy, minMatch 5), so the deficit is the row scan's per-probe volume and not a parameter inversion.

**Refused, with the reopen.** The only level-keyed levers on this term are the attempts budget and the row geometry, both of which move bytes: the recorded `RowAttempts::Light` halving at rows 5-8 reads -13 to -23 percent of time per halving for +0.84 percent of text size at rows 7-8 (+0.5 at 10-12), which is the operator's call and not this lane's. No byte-identical form was built, so no patch is named; the two byte-identical candidates this measurement names are the row search's collected-candidate round trip (the closure's phase-1 buffer store, then the phase-2 reload at 47 percent of the cell) and the per-probe insert's separate head byte and entry store, both of which re-roll this loop's recorded saturated allocation. Reopen condition: a form that cuts level 6's instructions per probe on prose without moving the attempts or the row's storage, priced against textreal.l6 and text.l6.

Reproduction. `zstdx-bench dump <dir> --levels 3,6,9 --parallel 2` for the frame cells; `zstdx-bench stmdiff bench/corpus/<shape>.raw --level <n>` on a `--features cfg_dump,seq_dump` build for the resolved rows; `zstdx-bench seqstats bench/corpus/<shape>.raw --level <n> --ref-frame <zstd -n frame>` for the sequence counts and the positioned parse; `perf record -F 4000` over `zstdx-bench prof enc <n> 6` and `perf stat -e instructions,cycles` over `prof enc <n> 2`.

### The level-9 row on prose is the row search, with both level-9 extras dormant (R146)

The [R146 census](#the-r146-encode-speed-census) ranks `textreal.l9` bulk third at 0.120 s on x1.229 and 61 MiB/s, against `text.l9` x0.880 at 869 MiB/s on the same tier and level. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** This pass decomposed the row and priced the one form the decomposition names first; it is flat, so nothing lands.

**What the level resolves to.** `stmdiff --level 9` on a `cfg_dump` build reads `bal_row=true` and flips the level's chain row to `row(r4) hash_log 21 window 32 MiB reach 16 MiB depth 16 lazy 2 store RowHead` for both payloads. textreal's head samples 77 distinct bytes and text's 69, both inside `[BALANCED_ROW_SYMS, BALANCED_ROW_HEAD_SYMS)` = [48, 96), so the balanced substitution replaces the census's pure-level chain(C20,H21) row on both. The cold-start DUBT head is compiled out (`BALANCED_ROW_HEAD_COLD_START=false`), and the LDM state the row carries is parked by `ldm_alphabet_gate` on the first block, whose `LDM_SYMS_MIN` bar is 128 symbols against the two heads' 77 and 69. Both cells therefore instantiate `start_matching_row::<4, false, false>`, which `perf`'s symbol table confirms.

**Where the wall sits.** `jobdecomp bench/corpus/textreal.raw --level balanced --modes bulk-mt,stream-mt --workers 1 --hint` on the `job_trace` build, one iteration per cell:

<!-- prettier-ignore -->
| cell | wall | `start_matching_codes` | entropy |
|---|---:|---:|---:|
| bulk-st | 521.98 ms (61 MiB/s) | 502.92 ms (96.4%) | 18.64 ms (3.6%) |
| stream-st | 736.73 ms (43 MiB/s) | 639.28 ms (86.8%) | 16.08 ms (2.2%) |

The stream cell's remaining 11 percent is the feed and finish path, not the parse. So the gap is inside `start_matching_codes_inner` on both cells.

**Inside the row.** `perf record -F 6000` over `prof enc 9 3` on a `RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"` build puts 60.83 percent of textreal's cycles in `start_matching_row`'s search closure and 32.12 percent in the parent function; no `ldm_generate` sample appears. Whole-payload line attribution on an 8 MiB textreal prefix (callgrind, 2.111G Ir): the phase-1 candidate collection is 397.2M Ir, 18.8 percent of the whole encode, the search closure 34.07 percent and its parent 19.69 percent including the inlined `row_hash_at` and `row_match_mask`, `row_insert` 2.1 percent, `RowEmit::emit`'s covered fill 1.5 percent and the backward extension 0.32 percent. The four named terms then read: the row search carries the cell, the DUBT cold head is off, the LDM bucket fill is parked before it runs, and the emit-and-fill closure is about 4 percent.

**The data difference.** The census frames give textreal l9 2,948,256 sequences at mean ML 10.21 and text l9 195,252 at 171.12, so their covered match bytes are comparable (30.1M against 33.4M) while the search and emission volume differs 15.1x. The 14x absolute wall is that volume at a fixed per-search price: `text`'s x0.880 is the same body paid 195,252 times, and its level-9 frame collapse is the corpus's tile period inside one window.

**The priced form.** The search closure at `parse_row.rs:680` was replaced by direct `row_search::<ROW_LOG, RAMPED>` calls at both sites, byte-identical by construction. Patch: `zstdx-targets/r146-z/textreal9-rowclosuredirect.patch` beside the binaries `zstdx-bench-base` and `zstdx-bench-cand`. Six alternating passes a side, `--parallel 1`, `--budget-ms 600`, medians of the printed `x`:

<!-- prettier-ignore -->
| cell | base | closure-direct | base MiB/s | cand MiB/s |
|---|---:|---:|---:|---:|
| textreal.l9 bulk | x1.242 | x1.230 | 60 | 60 |
| text.l9 bulk | x0.883 | x0.885 | 862 | 860 |
| jsonreal.l9 bulk | x1.014 | x1.008 | 216 | 216 |
| dll100.l9 bulk | x0.980 | x0.967 | 152 | 152 |
| textreal.l9 stream | x1.110 | x1.120 | 59 | 59 |
| text.l9 stream | x1.134 | x1.147 | 668 | 671 |
| dll100.l9 mt8 | x1.686 | x1.687 | 206 | 204 |

Every cell is inside its own spread and the stream cells lean 1 percent the wrong way, so the closure spelling was already folded by the compiler and the form buys nothing. The cell's term is the row search body, which the row-scan lane owns; the refusal and its reopen are in [negative/matchers.md](../negative/matchers.md#the-level-9-prose-cell-is-the-row-search-r146).

Reproduction. `CARGO_TARGET_DIR=zstdx-targets/r146-z/build cargo build --release -j 3 -p zstdx-bench` for the timing binaries, the same with `--features job_trace` for `jobdecomp`, and the attribution build adds `RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"`. `perf record -F 6000` over `prof enc 9 3 bench/corpus/<shape>.raw`, and `valgrind --tool=callgrind` over `prof enc 9 1` on an 8 MiB `head -c` prefix with `callgrind_annotate --inclusive=no --auto=yes`. Corpus: `textreal.raw` 33,554,432 B fingerprint `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

### The prose Best cell's search census (R146)

The R146 census names `textreal.l13` as the ladder's single largest deficit: bulk-st x1.285 (12 against 15 MiB/s) and stream-st x1.192, 1.272 s of the round's 2.270 s. Every body form on the Best row is priced and closed, so this lane counted the harvest itself instead of building another body spelling: searches, descent steps, improving candidates, the kept candidate's offset and length, the emitted match-length distribution and the emitted block structure, on `textreal` against `json` at level 13. **The `x` values below and in the census table are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** Nothing lands; the mechanism and the refusal are in [negative/matchers.md](../negative/matchers.md#the-prose-best-cells-search-geometry-r146).

**Method.** A throwaway `scan_census` counter block in `dubt.rs` (searches, descent steps, improving and scored candidates, kept offset and length, unsorted-chain and batch-sort counts, exit reasons) and `btlazy.rs` (block parses, segments, emissions ending exactly at the block end), one `prof enc 13 1` pass per 32 MiB payload; `seqstats --level 13` for the emitted `(ll, ml, of)` histograms (`seq_dump`-free path); `perf stat` for instructions and cache counters. The probe is `zstdx-targets/r146-x/r146-bt-census.patch` beside `zstdx-targets/r146-x/build`, its output `census-bulk.log` in the same directory. Corpus: `textreal.raw` 33,554,432 B fingerprint `7b761c83755b8efb`, `json.raw` 33,554,523 B fingerprint `7630a167b1692a09`, `dll100.raw` 104,857,600 B fingerprint `5ef484e5138aa800`; the frames reproduce the census cells at 10,031,681 B (`textreal`, bulk; 10,031,684 stream) and 4,635,395 B (`json`).

Position counts per 32 MiB level-13 encode:

<!-- prettier-ignore -->
| quantity | textreal | json | ratio |
|---|---:|---:|---:|
| emitted sequences | 2,632,342 | 1,143,685 | 2.30x |
| mean match length | 11.68 B | 24.43 B | 0.48x |
| mean literal length | 1.07 B | 4.91 B | 0.22x |
| `find_best` searches | 10,133,445 | 6,977,625 | 1.45x |
| searches per sequence | 3.85 | 6.10 | 0.63x |
| descent steps | 54,239,256 | 17,169,435 | 3.16x |
| steps per search | 5.353 | 2.461 | 2.18x |
| steps per input byte | 1.617 | 0.512 | 3.16x |
| improving steps (`ml > best_len`) | 31.83% | 28.14% | 1.13x |
| kept candidates per search | 1.581 | 0.692 | 2.28x |
| kept candidate mean offset | 474,045 B | 1,013 B | 468x |
| kept candidate mean length | 8.98 B | 22.46 B | 0.40x |
| search repcode hits per search | 0.015 | 0.356 | 0.04x |
| unsorted-chain steps per step | 0.310 | 0.170 | 1.82x |
| batch-sort descents per search | 1.657 | 0.418 | 3.96x |
| descent exits: admission | 10,030,230 (98.99%) | 6,848,659 (98.14%) | |
| descent exits: compare budget | 89,563 (0.88%) | 2,846 (0.04%) | 31x |
| descent exits: ring prune / `OPT_NUM` | 0 / 0 | 0 / 0 | |
| block parses / LDM segments | 256 / 256 | 257 / 257 | |
| emissions ending exactly at a block end | 84 | 134 | |

Emitted match-length distribution from `seqstats`, as sequence counts per ML code band (ml 4-7, 8-11, 12-15, 16-19, 20-31, 32-63, 64-255, 256+): `textreal` 637,692 / 1,061,951 / 541,376 / 201,749 / 132,205 / 49,108 / 7,994 / 267; `json` 10,355 / 18,988 / 297,430 / 308,533 / 70,191 / 438,188 / 0 / 0. Prose's mass is at ml 4-19 with a thin tail; json carries 38 percent of its sequences at ml 32-63 and its ml 4-7 band is 62 times smaller. The offset histograms over sequence counts show the same split: prose spreads from 16 B to 2 MiB with 45 percent of sequences at 128 KiB or more, while json holds 44 percent of its sequences at repcode offsets and nothing beyond 4 KiB.

The domain classes the two cells resolve explain both terms without a body change: `textreal` samples 66-79 distinct head symbols, 0 dense twins and 0.34-0.54 percent 32-byte twins, so `bt_domain_class` returns `Dense` (hash log 22, 4 MiB reach, 32 MiB ring), while `json`'s 38-39 symbols return `Near` (`SHRINK_REACH`, 4 KiB reach, 32 KiB ring). The kept candidates sit 474 KB back on prose and 1,013 B back on json, i.e. each cell uses the reach its class chose, and the prose walk is the Dense ring's dependent-load path.

**Reading.** The cell's 6.5x wall gap against `json.best` decomposes multiplicatively on the descent: 3.16x more steps per byte at 2.05x the cycles per step (census 259 against 127; this probe build's `perf stat` reads 15.42G against 6.59G instructions, 258.9M against 42.2M L1d load misses and 67.1M against 0.77M dTLB load misses), and 3.16 x 2.05 = 6.5 matches the 12-15 against 78-79 MiB/s cell ratio. The step-count term is not extra harvesting per sequence — prose searches 0.63x as often per emitted sequence as json — it is prose's 2.30x sequence density at 0.48x the match length, so each short match pays a full search; the per-search depth is the Dense ring's longer path, whose batch-sort backlog is 3.96x per search. The budget is not binding on either cell (0.88 and 0.04 percent), the accept bar is not more rejecting on prose (31.83 against 28.14 percent improving), and the block boundary is inert at the 128 KiB grid (84 of 2.63M emissions end at a block end, no LDM segments, no pre-split). The dead repcode probe set (1.5 percent of searches hit against json's 35.6) is consistent with R142's measured full-to-rep0 diet: 6.48 percent of prose's instructions for a flat wall, which a latency-bound cell cannot convert.

Reproduction. `CARGO_TARGET_DIR=zstdx-targets/r146-x/build cargo build --release -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc 13 1 bench/corpus/textreal.raw bench/corpus/json.raw` prints one `census bt:` block per file; `zstdx-bench seqstats --level 13 <raw>` prints the emitted code histograms. The probe patch is reverted from the tree, and the binaries are the ones quoted.

### The Best tier's compare-volume census (R146)

Two R146 censuses name the same quantity from opposite ends: `dll100.l13` is 98.2 to 98.9 percent job body at every worker count with MT reading 78.62 GiB of DUBT compares over the same 131.8M calls the single-threaded frame reads 9.73 GiB at, and `textreal.l13` is the ladder's top deficit at 3.16x the descent steps per byte of `json`'s Near class. Neither had counted where the compares go. This lane counted them per search at the cell scale: candidates the unsorted-chain phase collects, byte-compares per search in each of the three sites, the share of compares that resolve inside four bytes, and the mean compare length against the inherited prefix the compare starts from. Nothing lands; the three candidate forms are priced in [negative/matchers.md](../negative/matchers.md#the-best-tiers-compare-volume-sits-in-the-batch-sort-r146). **The `x` values on this page are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**Method.** A throwaway `scan_census` block over `DubtFinder`'s three compare sites: `insert_dubt1`'s batch-sort descent, `find_best_inner`'s sorted descent, and the repcode probe's count. Each site records its call count, the resolved length, the inherited prefix (`min(common_smaller, common_larger)` for the two walks, `min_match` for the rep probes), the calls resolving at `ml < 4`, and the calls whose inherited prefix is zero. One `prof enc 13 1` pass per payload in a fresh process, plus one `prof enc-stream-read 13 1 <file> 8 owned` pass for the job grid. The probe is `zstdx-targets/r146-u/r146-cmp-census.patch` (the previous round's `scan_census` patch extended) beside its `build` and the `census-*.log` files; it is reverted from the tree and the binaries are the ones quoted. Corpus: `textreal.raw` 33,554,432 B fingerprint `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

Per encode, 32 MiB payloads except `dll100` (one 100 MiB frame). `chain/search` is the unsorted-chain walk's admitted steps, i.e. the candidates the phase collects, each of which pays exactly one batch-sort descent. `desc`, `sort` and `rep` are the three compare sites; `mean ml` and `mean start` are the resolved length and the inherited prefix; `verified` is their difference, the bytes one call actually reads past the prefix; `lt4` is the share of calls resolving inside the first four bytes:

<!-- prettier-ignore -->
| cell | searches | chain/search | desc/search | sort/search | rep/search | desc mean ml / start | sort mean ml / start | verified B/search | lt4 desc / sort |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal L13 | 10,133,445 | 1.660 | 5.353 | 9.009 | 0.015 | 7.87 / 3.90 | 8.04 / 3.55 | 61.9 | 1.01% / 0.68% |
| text L13 | 658,769 | 2.005 | 4.716 | 9.369 | 0.027 | 9.50 / 3.86 | 12.66 / 3.78 | 153.8 | 0.34% / 0.22% |
| json L13 | 6,977,625 | 0.418 | 2.461 | 2.065 | 0.356 | 17.39 / 7.51 | 13.64 / 6.32 | 43.9 | 0.011% / 0.006% |
| jsonreal L13 | 2,634,976 | 2.167 | 3.679 | 8.864 | 0.086 | 21.63 / 8.99 | 185.93 / 13.26 | 1,579 | 1.95% / 0.63% |
| dll100 L13 bulk-st | 17,593,534 | 1.023 | 3.045 | 4.218 | 0.228 | 8.24 / 3.86 | 134.16 / 3.63 | 566 | 5.20% / 1.65% |
| dll100 L13 stream-mt8 | 17,591,885 | 1.054 | 3.022 | 4.245 | 0.228 | 8.24 / 3.85 | 416.45 / 3.59 | 1,768 | 5.21% / 1.71% |

The same passes as summed matched lengths, which is the counter `job_trace` publishes as `cmp_calls` / `cmp_bytes`:

<!-- prettier-ignore -->
| cell | compares | ml sum | of which batch sort | desc verified B | per input byte |
|---|---:|---:|---:|---:|---:|
| textreal L13 | 145.5M | 1.163 GB | 63.1% | 3.97 | 34.7 |
| text L13 | 9.30M | 107.9 MB | 72.4% | 5.64 | 3.2 |
| json L13 | 36.3M | 536 MB | 36.7% | 9.87 | 16.0 |
| jsonreal L13 | 33.0M | 4.56 GB | 95.2% | 12.64 | 136 |
| dll100 L13 bulk-st | 131.8M | 10.44 GB (9.73 GiB) | 95.4% | 4.38 | 99.6 |
| dll100 L13 stream-mt8 | 131.9M | 31.58 GB (29.41 GiB) | 98.5% | 4.39 | 301 |

**The recorded `cmp_calls` / `cmp_bytes` reconcile exactly and the volume is the batch sort.** `job_trace` sums the resolved length over all three sites, so the two `dll100` rows reproduce their published figures: 131.8M calls and 9.73 GiB at the single-threaded frame, 131.9M and 29.41 GiB at stream-mt8. The batch sort's share of that volume is 95.4 percent single-threaded and 98.5 percent in the job grid, and it is 95.2 percent on `jsonreal`, 63 to 72 percent on the two prose cells and only 36.7 percent on `json`. The bulk-mt cells' published 78.62 GiB over 133.5M calls is a mean of 633 B per call, of which the descent and rep sites carry about 11, so their batch sort reads about 1,114 B per call, derived from the published totals at the measured site shares. The unsorted-chain phase collects 1.02 to 2.17 candidates per search and the batch sort spends 4.1 to 5.4 compares on each; the descent in which the candidates are actually scored is 0.4 to 5.4 calls per search and, on `dll100`, only 4.2 percent of the volume.

**MT multiplies the compare volume by lengthening the batch sort, not by comparing more.** At the same payload the single-threaded and stream-mt8 parses read 17.594M against 17.592M searches, 3.045 against 3.022 descent steps and 1.023 against 1.054 batch-sort descents per search, and the descent's mean compare is 8.24 B on both. The only term that moves is the batch sort's mean resolved length, 134.16 to 416.45 B, i.e. 3.10x, and the descent's verified bytes are 4.38 against 4.39. A freshly filled job tree sorts nodes it has not sorted before, so its order admits longer near twins than the frame-continuous tree that has already sorted the same payload once, which is the mechanism R89's sorted strip fill was built to remove and refused. The published 8.08x volume ratio of bulk-mt8 against bulk-st is therefore a compare-length ratio at equal call counts, and the descent — the site whose compares involve the search position — is flat across every width.

**Compare volume per byte does not predict the wall on its own.** `jsonreal` pays 136 compare bytes per input byte, 3.9 times `textreal`'s 34.7, and reads x0.991 to x1.007 against `textreal`'s x1.285. The two named cells split on what the volume is: `dll100`'s 95 percent is tree maintenance between two stored nodes, and its descent is 4.38 B per call, so the volume is the sort's near-twin compares; `textreal`'s volume is spread over a 5.353-step descent at 259 cycles per step, where the census already measured the term as the Dense class's step count times its ring latency rather than compare length. The 4-byte and prefix filters are priced in the [negative record](../negative/matchers.md#the-best-tiers-compare-volume-sits-in-the-batch-sort-r146).

### The batch sort's compare prefix census (R146)

The [compare-volume census](#the-best-tiers-compare-volume-census-r146) counts the batch sort's bytes but not the shape of their distribution, and its mean suggests the sort walks far past the byte that decides the order. This pass counted the distribution and resolved what the sort's compare uses as its key. **Nothing lands; the prefix-key form the counts price is in the [negative record](../negative/matchers.md#the-batch-sorts-prefix-key-r146).** The `x` values on this page are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.

**What the sort's key is.** `insert_dubt1` orders the inserted node against each walked candidate by the lexicographic order of the window suffix at the two positions, starting from the inherited prefix `min(common_smaller, common_larger)`, and libzstd's `ZSTD_insertDUBT1` carries the same prefix. The compare stops at the first differing byte and the sort reads exactly that byte for its branch, so `ml` is the index where the order is decided, not a span the compare overshoots: the mean `ml` of 134 B on `dll100` is a 134 B common prefix between two near twins, and the walk is the search for the first difference. The prefix question is therefore whether an earlier, cheaper field can decide the order before the window walk, which is a stored key.

**Method.** A throwaway `scan_census` block over `insert_dubt1`'s compare site: call count, resolved length, inherited prefix, the counts resolving inside the first 4, 8, 16 and 32 key bytes, the counts decided inside the compare's own first word (`ml - start < 8`), the counts whose inherited prefix already equals the resolved length (`ml == start`), a 4..64 byte length histogram with an open >64 band, and the bytes summed per band. One `prof enc 13 1` pass per payload and one `prof enc-stream-read 13 1 <file> 8 owned` pass for the job grid, both in a fresh process. The probe is `zstdx-targets/r146-o/r146-sortkey-census.patch` beside its `build` and the `census-*.log` files; it is reverted from the tree and the binaries are the ones quoted. Corpus: `textreal.raw` 33,554,432 B fingerprint `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`. The frames reproduce the census cells at 10,031,681 B (`textreal`), 620,501 (`text`), 4,635,395 (`json`), 2,865,174 (`jsonreal`), 19,565,854 (`dll100` bulk) and 19,574,663 (stream-mt8).

Per 32 MiB payload except `dll100` (one 100 MiB frame). Shares are of the batch sort's own calls and of its summed matched length:

<!-- prettier-ignore -->
| cell | sort calls | lt8 calls / bytes | lt16 calls / bytes | own-word calls | ml == start | mean ml | >64 calls / bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| dll100 L13 bulk-st | 74,210,030 | 61.85% / 3.02% | 88.41% / 4.66% | 77.41% | 30.83% | 134.16 | 1.47% / 93.3% |
| dll100 L13 stream-mt8 | 74,672,315 | 61.90% / 0.97% | 88.38% / 1.50% | 77.27% | 30.56% | 416.45 | 1.48% / 97.8% |
| textreal L13 | 91,290,110 | 65.29% / 55.95% | 95.90% / 84.81% | 85.03% | 30.98% | 8.04 | 0.25% / 4.1% |
| text L13 | 6,171,692 | 51.78% / 29.06% | 85.41% / 52.76% | 72.01% | 27.01% | 12.66 | 1.54% / 22.7% |
| json L13 | 14,411,791 | 23.80% / 14.05% | 74.14% / 65.02% | 60.61% | 28.89% | 13.64 | 0% / 0% |
| jsonreal L13 | 23,352,285 | 30.33% / 1.14% | 52.88% / 2.32% | 52.25% | 25.83% | 185.93 | 11.23% / 90.6% |

**The prefix decides the calls; the tail carries the bytes.** On the prose shapes the mean is the typical call: 96 percent of `textreal`'s sort compares resolve inside 16 bytes and 85 percent of the bytes are there, so the prose sort is a one-word probe and the [search census](#the-prose-best-cells-search-census-r146) already owns its wall. `json` ends at 64 B, with 74 percent of calls and 65 percent of bytes inside 16. The two long-shape cells invert it: on `dll100` 88 percent of 74.2M calls resolve inside 16 bytes and carry 4.7 percent of the 9.96 GB, while the 1.47 percent of calls past 64 B carry 93.3 percent; `jsonreal` reads 53 and 2.3 against 11.2 and 90.6. The census mean is that tail, not the typical call: the median `dll100` sort compare resolves in the 6..7 band and the median `textreal` one in the 4..5 band.

**MT's 3.10x is the tail alone.** Every band at or below 64 B is worker-invariant, 665.4M against 669.4M summed bytes, 1.006x, and the call shares are within 0.06 points: 61.85 against 61.90 percent inside 8 B, 88.41 against 88.38 inside 16. The >64 band grows 9.29 to 30.43 GB, 3.27x, so the mean's 134.16 to 416.45 is the near-twin tail a freshly filled job tree sorts, and no call-shape statistic moves between widths. Any fixed-width prefix key is therefore worker-invariant too, and the volume it would have to answer is the band no fixed width covers.

**Reproduction.** `CARGO_TARGET_DIR=zstdx-targets/r146-o/build cargo build --release -j 3 -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc 13 1 <raw...>` and `zstdx-bench prof enc-stream-read 13 1 bench/big/dll100.raw 8 owned`; the `census bt sort prefix` and `census bt sort ml bytes` lines are the table.

### The window prefix's three consumers (R146)

Three R146 censuses above name one object from three sides: the sort's compares are decided by the first 8 to 16 bytes in 62 to 88 percent of calls, the sort's 95.4 percent of `dll100`'s compare volume sits in a tail that stream-mt8 lengthens 3.27x, and the row's phase-1 filter spends 2 to 6 tag bits per search on what is a prefix match. The same leading bytes of the same positions are read by all three consumers: `find_best_inner` hashes 5 bytes at the search position and then re-reads it in the repcode test and the extend, `insert_dubt1` reads both operands' words at the inherited prefix, and the row's `row_hash_at` reads the scan position's 5 bytes before the phase-2 beat check re-reads `read4(win, idx + probe)`. This pass asked whether one per-position prefix key serves them and what it costs; it prices the form and nothing lands. **The `x` values on this page are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**The tier holds no per-position bytes today.** A DUBT ring entry is 2 u32: the chain link while unsorted and the smaller child once sorted, plus the mark or the larger child — 8 B per position of links, no content. The head table holds one u32 per bucket, a position, not bytes. The row's entry is 4 B: 8 tag bits and the 24-bit biased position, and the tag is extracted from the same 5-byte hash that selected the row, so it is a *hash* prefix and not an order-preserving byte prefix: it answers equality against a candidate set, never the lexicographic order a sort needs, and it is exactly the row's filter, not a spare copy of the window. Nothing in the tree's state is `win[p..p+8]` for any position `p`, so a shared key is new storage on both rows.

**The row cannot read one, and its own prefix filter is already the cheaper form.** The row's candidates are not addressable by position: the 4-byte entries live in a 16-slot row selected by 19 hash bits, and a byte key per position is a second table. Inside the entry it does not fit: an 8-byte entry is the two-line row the [level-6 record](../negative/matchers.md#the-level-6-row-bands-4-byte-entry-is-at-its-floor-r146) refused, and the row's 2 to 6 consumed tag bits per search are 8 bits of a 5-byte hash, i.e. the same prefix relationship at a 4:1 compression. The scan position's own first word has nothing to cache either: the hash read, the beat check and the extend all read the line the scan is currently on, sequentially, so they are L1 hits by construction.

**The sort's key, priced at +32 MiB and a doubled fill.** A key co-located with the ring pair turns the entry 8 into 16 B: the Dense ring is `bt_log 22`, 2 x 2^22 u32 = 32 MiB over 4M positions, so it becomes 64 MiB per finder and the 4 MiB reach span doubles its line count; MT runs one finder per worker, 512 MiB against 256 MiB of ring at eight workers. A key in a table of its own costs the same bytes and cannot share a line, so every compare gains one demand. The fill writes 12 B per position (head, chain link, unsorted mark), and the key is +8 B, +67 percent of the fill's store volume on every position the parse covers.

**The measured read age is the input's own, so the copy is cold exactly where the original is.** A per-position value written at the candidate's fill and read at its batch-sort compare has the compare's candidate age as its reuse distance: on `dll100` L13 over 74.2M single-threaded sort calls and 74.7M stream-mt8 ones the ages read 3.6 percent within 16 B, 5.1 within 64, 8.7 within 256, 10.5 within 1 KiB, 22.9 within 16 KiB, 40.2 within 1 MiB and 9.0 within 8 MiB, with no call past 8 MiB. About half the key's reads are therefore past L1d and 9 percent past L2, which is the coldness of the window line it would replace, because both are written at the same position and read at the same compare. A key can only remove that line's *demand*, and only for calls resolving inside the key: 88.4 percent of `dll100`'s sort calls but 4.7 percent of its bytes, the bound the [prefix-key refusal](../negative/matchers.md#the-batch-sorts-prefix-key-r146) already prices, with R143's landed child prefetches having issued the line a step ahead.

**Verdict: refused, no code lands.** The three consumers share no bytes in the tier, the row's geometry cannot take the key and its tag already is the prefix filter, and the sort's key is the already-refused form: a second table over the 4 MiB reach against a benefit bounded at calls, not bytes. Reopen condition unchanged from the prefix-key record: a key that costs no ring bytes beyond the existing 8 per position.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-q/build cargo build --release -j 3 -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc 13 1 bench/big/dll100.raw` and `zstdx-bench prof enc-stream-read 13 1 bench/big/dll100.raw 8 owned`. The probe is `zstdx-targets/r146-q/r146-keycache-census.patch` beside its `build` and the `census-dll100-st.log` and `census-dll100-w8.log` files; it is reverted from the tree and the binary is the one quoted. Corpus: `textreal.raw` 33,554,432 B fingerprint `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

### The job tree's far compare bucket (R146)

The [compare-volume census](#the-best-tiers-compare-volume-census-r146) reconciles the recorded totals with the sort's mean compare lengthening 134.16 to 416.45 B at an identical search and sort count, and the [prefix census](#the-batch-sorts-compare-prefix-census-r146) shows every band at or below 64 B to be worker-invariant while the >64 B band's bytes grow 3.27x. Nothing had asked *which pairs* the extra bytes are. This pass binned the same compare site by its candidate age (`curr_idx - cidx`, the distance from the search position back to the compared node) and by absolute position, on `dll100` L13 in both widths. Nothing lands. **The `x` values on this page are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**The operands are two input addresses, and the common prefix is the input's repetition.** Every batch-sort compare reads `win[curr..]` against `win[cand..]` in the same window, `cand < curr`, and the only limit is the segment end (`self.block_end_idx`, which reaches tens of MiB here, so 194 and 202 of 74.2M and 74.7M calls stop at it). The common prefix is bytes physically present twice, not an adopted strip: the job's strip is the source view's own `src[strip..job.start]` at its absolute positions, and the sampled tail tuples are byte-identical across the two arms at the frame head — `(curr 4,064,208, cand 716,384, ml 261,168)` in both, with `start` 5 and the same block end 4,325,376. The 3.27x is not a copy read twice.

**It is one age bucket.** Summed resolved length by candidate age, `dll100` L13, single-threaded against stream-mt8:

| candidate age | ST calls | ST bytes | mt8 calls | mt8 bytes |
|---|---:|---:|---:|---:|
| at most 16 B | 3,869 | 919,886 | 3,906 | 976,685 |
| at most 64 B | 5,769 | 784,578 | 5,820 | 789,417 |
| at most 256 B | 98,462 | 8,398,000 | 99,562 | 8,499,512 |
| at most 1 KiB | 189,700 | 22,348,518 | 192,038 | 22,579,496 |
| at most 16 KiB | 311,155 | 75,228,652 | 315,015 | 75,384,664 |
| at most 1 MiB | 332,459 | 6,394,304,540 | 336,029 | 6,466,223,501 |
| at most 8 MiB | 152,576 | 2,788,933,220 | 154,358 | 23,853,601,641 |
| past 8 MiB | 0 | 0 | 0 | 0 |

Every bucket at or under 1 MiB is worker-invariant: 7,455,042,004 against 7,540,860,485, 1.011x, with call counts within 1.2 percent in each. The whole 3.10x sits in the 1 to 8 MiB bucket, 2.79 GB over 152,576 calls at 18,279 B per call against 23.85 GB over 154,358 at 154,534, i.e. **8.55x the bytes at 1.2 percent more calls**, and it is 24 percent of the frame-continuous volume against 76 percent of the job grid's. The sort's compares live within an 8 MiB reach in both widths, and the >64 B tail's other statistics are flat: the equal-tail break fires 194 and 202 times, and the calls whose resolved length exceeds their own age are 0.03 percent of both.

**The extra bytes are localized where the schedules cut differently.** Summed resolved length per 4 MiB of absolute position, the same cells: stream-mt8 pays 8.86 GB in [4, 8 MiB) and 14.39 GB in [8, 12 MiB) against the frame-continuous 66.6 MB and 439.7 MB, and 5.52 GB in [68, 72 MiB) against 44.2 MB, while the frame-continuous tree's own hot spot, 5.39 GB in [88, 92 MiB), has no mt8 counterpart. In [4, 8 MiB) the frame-continuous parse spends 329 compares against mt8's 35,865, at 202 KB and 247 KB per call: the same class of near-twin compare, entered a hundred times more often. The positional split locates the delta and is not a schedule model: the job grid's recorded positions stop at about 80 MiB while its frame is the full 100, so the view bases of the tail jobs are not frame-absolute in this census. What the split shows is that both arms compare the same kind of twin (means within 20 percent) and that the job grid enters that region about a hundred times more often.

**What this fixes for any cache or key form.** The near buckets — the ones every fixed-width prefix key can answer — are already identical between the two widths, so no key of any width touches the MT term; that term needs the descent to not admit the 1 to 8 MiB twin, which is an order and admission-span question, not a storage question. `insert_dubt1`'s descent admits `min(curr_idx, max_window)` while the chain walk that feeds it admits only `ring_half`, so the tree links can be followed past the ring's own reach; that asymmetry is the named next measurement, filed as `best-tier-far-sort-bucket`.

Reproduction. Same build and binary as the section above: `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-q/build cargo build --release -j 3 -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc 13 1 bench/big/dll100.raw` and `zstdx-bench prof enc-stream-read 13 1 bench/big/dll100.raw 8 owned`; the `census bt sort age` and `census bt sort pos` lines are the two tables. The patch is `zstdx-targets/r146-q/r146-keycache-census.patch`, reverted from the tree, beside its `census-dll100-st.log` and `census-dll100-w8.log`.

### The Best tier's tree-domain frontier, swept (R146)

The R146 census names `textreal.l13` as the ladder's single largest deficit and records its mechanism as the frame's `BtDomain` class: prose resolves `Dense` (a 4 MiB reach and a 32 MiB ring) where `json` resolves `Near` (4 KiB and 32 KiB), and the difference is 3.16x descent steps per byte at 2.05x cycles per step. The frontier behind that class was quoted from single arms across three rounds, so this lane swept it. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** Nothing lands; the recommendation and its two currencies are the round's output and the operator owns the choice.

**The knob is the class's geometry, and one number moves both sides.** `params_for_row` (`crates/zstdx/src/encoding/match_generator/params.rs`) resolves the btlazy rows 13-15 by `BtDomain` and every class sets the same pair: `OptKnobs::bt_log` (the ring is 8 B per position, so ring bytes = 8 x 2^bt_log) and `LevelParams::chain_reach` (the tree's search domain). The three classes are three points of one lattice, `bt_log = log2(chain_reach)`: `Near` is `SHRINK_REACH` (4 KiB reach, 32 KiB ring), `Dense` is `bt_log: 22` (4 MiB, 32 MiB) and the stock `Far` row is `bt_log: 23` (8 MiB, 64 MiB). The sweep drives that lattice directly, so its arms are reach logs, and the five arms are 12 (`Near`, `json`'s shipped geometry), 21 (2 MiB, one step under `Dense`), 22 (`Dense`, `textreal`/`text`'s shipped geometry), 23 (`Far`, the stock row and `jsonreal`'s shipped geometry) and 24 (16 MiB, the pre-R135 stock point). The shipped arm is therefore not a sixth geometry but the per-shape class mix, and each shape's shipped reading is its own class's arm, byte for byte.

The arm latch is one throwaway `ZSTDX_BT_REACH_LOG` override in `MatchGeneratorDriver::apply_level` (`patch r146-bt-reach-log-latch.patch` in `zstdx-targets/r146-v/`, binary `zstdx-bench-latch`), one process per arm. It is validated against the record rather than assumed: at level 13 the arms read 10,031,681 / 9,869,358 / 9,746,812 B on `textreal`, i.e. the landed `Dense` point and R134's 8 and 16 MiB points exactly, 3,011,620 / 2,865,174 / 2,749,265 B on `jsonreal`, and the class mix reproduces the shipped frames on all four shapes, so `shipped == {textreal 22, text 22, json 12, jsonreal 23}` is measured identity and not an inference. The `ratio` rows read the same frontier R134 recorded: +0.44 / +2.10 / +3.38 percent on `textreal` and +3.10 / +8.37 / +12.94 on `jsonreal` for the 4 / 8 / 16 MiB points, and the reference side is the zstd crate at level 13 throughout.

**Method.** One exclusive lock hold, two position-alternating passes (arm order 22 23 24 12 21, then 21 12 24 23 22), `matrix --mode enc-st --level best --shape textreal,json,text,jsonreal --parallel 1 --budget-ms 200` for the bulk cells and `matrix --mode enc-stream --no-mt --level best --shape textreal --parallel 1 --budget-ms 200` for the streaming cell, then `ratio --level best --mode bulk-st,stream-st --shape textreal,json,text,jsonreal --parallel 2` per arm for the sizes and the geo-means. Corpus fingerprints (FNV-1a over the stored bytes, the `ratio` header's own fold at `893e216440850c4c`): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `json.raw` 33,554,523 B `7630a167b1692a09`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`. The `x` column is the two passes' median ratio; the wall multiple is that ratio over the same shape's shipped arm in the same session, so both sides of the exchange carry the session's drift.

Bulk single-thread, level 13, raw MiB/s and the duration ratio:

<!-- prettier-ignore -->
| arm (reach / ring) | textreal | json | text | jsonreal |
|---|---:|---:|---:|---:|
| 12 · Near 4 KiB / 32 KiB | 63 x0.239 | 81 x0.447 | 57 x3.643 | 98 x0.454 |
| 21 · 2 MiB / 16 MiB | 17 x0.917 | 36 x0.993 | 21 x9.877 | 59 x0.762 |
| 22 · Dense 4 MiB / 32 MiB | 11 x1.272 | 27 x1.300 | 185 x1.111 | 51 x0.873 |
| 23 · Far 8 MiB / 64 MiB | 9 x1.671 | 20 x1.767 | 190 x1.097 | 45 x0.988 |
| 24 · 16 MiB / 128 MiB | 8 x1.990 | 15 x2.405 | 188 x1.094 | 40 x1.135 |

The exchange, in the two currencies the operator owns — wall multiple against the shipped arm and frame-size delta against the shipped frame (positive = sparser):

<!-- prettier-ignore -->
| arm | textreal wall / size | json wall / size | text wall / size | jsonreal wall / size |
|---|---:|---:|---:|---:|
| 12 | 0.19x / +44.17% (14,462,860 B) | 1.00x / 0 (4,635,395 B) | 3.28x / +1,586.9% (10,467,018 B) | 0.46x / +150.21% (7,168,829 B) |
| 21 | 0.72x / +2.04% (10,235,903 B) | 2.22x / +2.83% (4,766,366 B) | 8.89x / +1,005.9% (6,861,858 B) | 0.77x / +11.50% (3,194,789 B) |
| 22 | 1.00x / 0 (10,031,681 B) | 2.91x / +3.41% (4,793,396 B) | 1.00x / 0 (620,501 B) | 0.88x / +5.11% (3,011,620 B) |
| 23 | 1.31x / -1.62% (9,869,358 B) | 3.95x / +3.94% (4,817,945 B) | 0.99x / 0 (620,501 B) | 1.00x / 0 (2,865,174 B) |
| 24 | 1.56x / -2.84% (9,746,812 B) | 5.38x / +4.43% (4,840,793 B) | 0.99x / 0 (620,501 B) | 1.15x / -4.05% (2,749,265 B) |

Streaming single-thread at 64 KiB pulls repeats the bulk pair on prose: `textreal` reads 63 x0.229, 17 x0.845, 12 x1.206, 9 x1.597 and 8 x1.866 over the same five arms at 14,462,863 / 10,235,906 / 10,031,684 / 9,869,361 / 9,746,815 B, i.e. 0.19x / 0.70x / 1.00x / 1.32x / 1.55x of the shipped wall for the same size deltas, and the harness's own `json` and `text` rows follow their bulk geometry (81 x0.433 to 16 x2.241 and 21 x9.739 to 57 x3.615 against 181 x1.109). `ratio`'s geo-mean over the eight level-13 cells (four shapes x bulk-st/stream-st) reads +6.57% at the shipped mix, +7.28 at 24, +5.98 at 23, +4.37 at 22, -43.81 at 21 and -61.84 at 12.

**The frontier is monotone, and its two cliffs are the class keys.** Prose converts footprint to wall at a decelerating rate with no knee inside [2, 16] MiB: each ring doubling buys 1.39x, 1.31x and 1.19x of wall for 2.04, 1.64 and 1.24 points of size, so the ring's residency is the wall (R133's `Dense`-to-`Far` flip moved DRAM fills 2.74x and dTLB load misses 36.6x at 22.63G to 14.64G cycles) and the ratio side is the largest offset class the tree can serve. The 4 KiB arm runs 0.19x the shipped wall (5.3x faster) for 44.17 points of size, which is prose paying its multi-megabyte candidate band to nothing. The two cliffs are class-keyed rather than payload-keyed and they land on the same `Dense` class: `text` is byte-identical at 4, 8 and 16 MiB (620,501 B, flat within the cell's spread) but +1,005.9 percent at 2 MiB and +1,586.9 at 4 KiB, because its 2,932,084 B tile period needs a domain wider than the period, and `jsonreal` needs the 8 MiB far class, reading +11.50 percent at `Dense` and +150.21 at `Near`. Since no head statistic separates `text` from `textreal` (R134's blind spot) and both resolve `Dense`, the 2 MiB point cannot be taken for prose alone today.

**Recommendation, with both currencies and the shipped arm as the baseline.** The one arm that buys the census's named cell and nothing else is **`Dense` at 2 MiB (arm 21)**: `textreal.best` bulk reads **0.72x the shipped wall** (x1.272 to x0.917, 11 to 17 MiB/s) for **+2.04 percent of size** (10,031,681 to 10,235,903 B, +204,222 B), and the streaming twin 0.70x (x1.206 to x0.845) for the same +2.04 points. Its veto is its own class mate: `text.best` at the same arm reads 6,861,858 B (+1,005.9 percent) at 8.89x the wall, and the level-13 geo-mean goes +6.57 to -43.81 percent, so the arm is takeable only behind a prose/record discriminator (`best-tree-domain-head-blind-spot`). The sibling prices are the operator's other two decisions: `jsonreal`'s far class at 16 MiB pays 1.15x wall for -4.05 points (2,749,265 B) and at `Dense` buys 0.88x wall for +5.11 points (3,011,620 B), the flip R134 refused, and `json`'s `Near` is the wall floor of the whole tier, since every step up costs 2.22x to 5.38x of wall for at most 4.43 points. No arm improves both currencies on a shipped shape except `jsonreal` at `Dense`, and the shipped class mix stays the densest uniform-free point of the five (geo-mean +6.57 percent against +4.37 for uniform `Dense`): **the knob is exhausted as a per-class constant, and the residue is the content key, not another domain point.** Todograph item `r146-best-tree-domain-frontier-swept` carries the decision.

The proposed arm is left as `r146-domainfront-2mib-dense.patch` in `zstdx-targets/r146-v/` (the `BtDomain::Dense` pair at 21) with its measured binary `zstdx-bench-2mib-dense`: it reproduces the latch arm's bytes exactly (10,235,903 bulk and 10,235,906 stream on `textreal`, 6,861,858 on `text`, unchanged 4,635,395 on `json` and 2,865,174 on `jsonreal`) and its own A/B reads x0.900 bulk and x0.828 stream against the same shipped 1.272 and 1.206. Both dumps are recorded as sizes, and the patch is byte-diffable from the shipped arm by construction on `textreal`, `text` and `jsonreal`.

### The level-6 row probe's split (R146)

The cascade above prices level 6 as per-probe instruction volume (3.55x the level-3 row's instructions at 2.50x its cycles on textreal) without splitting the probe. `perf record -F 4000 -g` over `prof enc 6 8` on textreal (10,421 samples, 11.85G cycles) attributes 46.9 percent of the cell to the row search's closure (`start_matching_row::<4,false,false>::{closure#0}`), 43.5 to the scan body with the emit-and-fill inlined, and 4.7 to `encode_sequences`. `perf annotate` over the closure's 800-byte body splits the probe, percent of the cell's cycles:

| probe piece | percent of cell |
|---|---:|
| closure entry and exit (six register saves, frame, `ret`) | 4.9 |
| hash, SSE tag mask, head byte load, head rotation | 4.2 |
| reach and `pos32` setup, loop-head guards | 2.8 |
| phase-1 collection (`tzcnt`, mask clear, slot, entry load, sentinel test, 24-bit distance, reach compare, prefetch, buffer store) | 17.1 |
| phase-2 setup (buffer bound, carried probe) | 5.5 |
| per-candidate beat-check, extend and best update | 12.4 |
| per-probe insert and the loop-top hash (scan body) | 10.3 |

The largest piece is phase 1 at 20 instructions per collected candidate against libzstd's `ZSTD_RowFindBestMatch` prefilter at 11. The reference compares the stored u32 position against a hoisted `lowLimit` (load, compare, prefetch, store, decrement), while the packed 24-bit entry costs a `sub` and `and` for the distance, a `lea -1` plus `cmp` for the reach and a `sub` for the candidate index, and the sentinel is an explicit `test`/`je`: eight instructions a candidate the packing's single cache line buys and the reference does not pay. The second piece is the call itself: the closure's own comment records the intent to inline the search at both call sites, and LLVM outlined it, so every probe paid the save/restore and stack frame.

**Landed.** The `search` closure is gone from `start_matching_row`; both sites call `row_search::<ROW_LOG, RAMPED>` directly, whose `#[inline(always)]` then binds (`nm` shows no `row_search` symbol and `start_matching_row::<4,false,false>` grows from 18,838 to 21,879 B for the two copies). The head rotation lost its `head != 0` branch: at 0 the `ROW_LOG < 6` shift pair shifts by the full row width, which the mask drops, and `rotate_right(0)` is the identity. Wall, x is `AbReport::print`'s zstdx-over-libzstd duration ratio so x > 1 is our deficit, three position-balanced interleaved rounds of `matrix --mode enc-st --full-ladder --level 3,6 --shape textreal,text,jsonreal --file bench/big/dll100.raw --parallel 1 --budget-ms 200`:

<!-- prettier-ignore -->
| cell | base x | landed x | delta |
|---|---:|---:|---:|
| textreal.l6 | 1.219 | 1.203 | -1.3% |
| text.l6 | 1.212 | 1.197 | -1.2% |
| jsonreal.l6 | 1.097 | 1.070 | -2.5% |
| dll100.l6 | 1.120 | 1.123 | flat |
| textreal.l3 | 1.076 | 1.088 | inside the overlapping ranges |
| text.l3 | 1.042 | 1.043 | flat |
| jsonreal.l3 | 1.170 | 1.191 | +1.8%, placement: no level-3 code path moves |
| dll100.l3 | 0.964 | 0.985 | inside the overlapping ranges |

`perf stat -e instructions,cycles` over `prof enc 6 2` on textreal reads 11.54G in 3.81G cycles to 11.01G in 3.77G, -4.6 percent of the instructions for -1.1 of the cycles, and the wall is -1.2 to -2.5 percent. The cycle conversion is short of the instruction cut because the closure's save/restore was cheap independent work the core overlapped.

The residue is the phase-1 per-candidate bookkeeping the packing forces (distance `sub`/`and`, reach `lea`/`cmp`, candidate `sub`, sentinel `test`), eight instructions a candidate on a 17.1 percent piece, which is the reopening: a 24-bit entry form whose distance check is one compare, without widening the row off its single cache line or moving the entry's tag. Reopen condition unchanged otherwise: a byte-identical form that cuts level 6's instructions per prose probe without moving the attempts budget or the row's storage.

The named 24-bit form was built and refused on its instruction arithmetic; the line budget, the per-search census and the proof that the sentinel test cannot fold into the distance compare are in [negative/matchers.md](../negative/matchers.md#the-level-6-row-bands-4-byte-entry-is-at-its-floor-r146).

Byte identity. `dump <dir> --all-levels` and `--stream --all-levels` (98 plus 392 frames) intersect empty against the base binary, and `dump --levels 5,6,7,8` and `--stream --levels 5,6,7,8` (56 plus 84 frames) were dumped explicitly because `DUMP_ROWS` covers 1, 3 and 9 through 22 and leaves the always-row band 5-8 outside the all-levels gate.

### The Best tier's prose key, repeat-proven (R146)

The frontier above leaves the 2 MiB `Dense` point refused only by its own class mate, and names the missing piece as a prose/record discriminator. This lane re-measured the trade in two independent sessions and built that discriminator out of a statistic the tree already runs. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** A *wall multiple* is the arm's `x` over the same cell's shipped-arm `x` in the same session, so 0.70 means 30 percent faster, and every size delta is against the same session's shipped frame.

**Method.** The latch binary `zstdx-targets/r146-v/zstdx-bench-latch` forces the btlazy rows' (`bt_log`, `chain_reach`) pair from `ZSTDX_BT_REACH_LOG` in one process per arm; the shipped arm is the same binary with the variable unset, so both arms differ in the knob alone. Each session ran `matrix --mode enc-st --full-ladder --level 13,14,15 --shape textreal,text` and `matrix --mode enc-stream --no-mt --full-ladder --level 13,14,15 --shape textreal,text`, `--parallel 1 --budget-ms 200`, in position-alternating arm order (`shipped 21`, then `21 shipped`, ...), all inside one exclusive hold. Session 1 ran 4 such rounds (8 `x` values per cell per arm), session 2 ran 2 (4 values) in a later window. Corpus fingerprints (FNV-1a over the stored bytes, the `ratio` header's own fold): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, and the controls' `dll100.raw` 104,857,600 B `5ef484e5138aa800`, `dll32.raw` 33,554,432 B `3c68209f75265e8f`.

Session 1, level 13 row, 32 MiB. `x` is the median of the 8 readings per cell per arm, brackets are that arm's full range, and the size column is the arm's frame against the shipped one:

<!-- prettier-ignore -->
| cell | shipped x [range] | arm 21 x [range] | wall multiple | size delta |
|---|---:|---:|---:|---:|
| textreal l13 bulk | 1.385 [1.325..1.419] | 0.932 [0.872..0.987] | 0.673 | +2.04% (10,235,903 B) |
| textreal l13 stream | 1.343 [1.305..1.416] | 0.917 [0.865..0.969] | 0.683 | +2.04% (10,235,906 B) |
| textreal l14 bulk | 1.516 [1.423..1.573] | 0.942 [0.907..0.973] | 0.621 | +2.29% (10,191,348 B) |
| textreal l14 stream | 1.470 [1.444..1.503] | 0.901 [0.862..0.933] | 0.613 | +2.29% (10,191,351 B) |
| textreal l15 bulk | 1.020 [1.015..1.041] | 0.616 [0.602..0.639] | 0.604 | +2.35% (10,184,501 B) |
| textreal l15 stream | 1.018 [0.995..1.036] | 0.609 [0.579..0.646] | 0.599 | +2.35% (10,184,504 B) |
| text l13 bulk | 1.293 [1.201..1.386] | 10.361 [10.08..10.747] | 8.01 | +1,005.9% (6,861,858 B) |
| text l13 stream | 1.426 [1.317..1.547] | 10.215 [9.436..10.718] | 7.16 | +1,005.9% (6,861,861 B) |
| text l14 bulk | 1.358 [1.347..1.412] | 10.674 [10.379..11.435] | 7.86 | +1,003.2% (6,779,778 B) |
| text l14 stream | 1.370 [1.344..1.465] | 11.005 [10.292..11.644] | 8.03 | +1,003.2% (6,779,781 B) |
| text l15 bulk | 1.257 [1.231..1.292] | 10.711 [9.719..11.191] | 8.52 | +1,001.4% (6,744,148 B) |
| text l15 stream | 1.300 [1.285..1.310] | 10.813 [10.310..11.114] | 8.31 | +1,001.4% (6,744,151 B) |

Session 2, a separate window, reads the same sign and magnitude on every textreal cell and the same veto: wall multiple 0.700 (l13 bulk, shipped 1.276 [1.276..1.294] against 0.885 [0.885..0.915]), 0.756 (l13 stream, 1.115 [1.115..1.164] against 0.855 [0.855..0.869]), 0.684 / 0.678 (l14 bulk / stream), 0.658 / 0.649 (l15 bulk / stream); text reads 8.69, 8.27, 8.94, 8.63, 9.43 and 8.95 times the shipped wall at its six cells. So the 0.72x claim reproduces twice, here at 0.60 to 0.76x, and the `text` veto reproduces twice at 7.2x to 9.4x the wall for more than ten times the size.

**The mission's premise was wrong: `text` cannot take the arm.** The frontier's phrasing "the prose cells alone" covers two shapes, and the repeat sessions price them in opposite directions: the arm buys `textreal` 24 to 40 percent of wall for 2.04 to 2.35 points of size and costs `text` 7.2x to 9.4x of wall for 1,001 to 1,006 points. A uniform arm 21, which is what `r146-domainfront-2mib-dense.patch` holds, stays vetoed.

**The prose key is the existing far-twin screen.** `far_screen::far_twin_density` over `far_screen::SCREEN_SPAN` (4 MiB) separates the two classes with an order of margin, and no new statistic is needed. Measured on the stored heads, the twin walk's verdict by span:

<!-- prettier-ignore -->
| shape | 128 KiB | 512 KiB | 1 MiB | 2 MiB | 4 MiB |
|---|---|---|---|---:|---:|
| textreal | false | false | false | false | false |
| text | false | false | false | **true** | **true** |
| json | false (Near) | false | false | false | false |
| jsonreal | false (Far) | false | true | true | true |
| dll100 | false (Dense) | false | false | false | true |
| dll32 | false (Dense) | false | false | false | true |
| random | false | false | false | false | false |

`text`'s 2,932,084 B tile period flips the screen at the 2 MiB mark and it stays over the bar at the screen's own 4 MiB span; `textreal`'s prose-length repeats never clear it. The existing 128 KiB head statistic cannot do this job, which is the documented blind spot: `head_twins` reads `textreal`'s 32-byte band at 6/2048 samples (0.29 percent) against `text`'s 10/2048 (0.49 percent), a 1.67x separation below the project's 2x margin, and the ordering is the wrong way round for a monotone bar.

**The patch.** `zstdx-targets/r146-m/r146-prose-dense-21.patch` beside its measured binary `zstdx-bench-prose` adds `BtDomain::Prose` (the same pair at `bt_log: 21`, `chain_reach: 1 << 21`) and `bt_domain_class_wide`, which is `bt_domain_class`'s 128 KiB verdict refined to `Prose` when the head holds the screen's span and `far_twin_density` rejects it. It resolves where the calling entry point already holds that span: the bulk slice entry (`frame_compressor.rs`), the bulk-mt dispatch and its three `mt_job_size_for`/`mt_job_overlap_for`/`mt_frame_strip_for` analysis twins (`mt.rs`), and the stream-mt job grid (`encoder_mt.rs`'s `frame_bt_domain`). The predicate is exactly `BtDomain::Dense` and no far-twin density over the screen's span; there is no new tuning constant.

**The single-threaded streaming cell is the arm's cost.** `MatchGeneratorDriver::resolve_bt_domain` runs at the frame's first matching entry, where the window holds the frame's first 128 KiB block, so the stream-st cell keeps `BtDomain::Dense` today and the uniform arm's 0.683x stream multiple does not land. With the same key the cell would read the arm-21 stream number, 0.683 session 1 and 0.756 session 2; taking it needs a head staging gate for the btlazy rows in `stream/encoder_core.rs` (reserve and stage the screen's span before the first block, 25 to 40 lines in the stream core), which this lane does not carry because the trade is not yet operator-approved and the gate has to land with the full ladder and a repeat session behind it.

**The patch's own sizes, one session, shipped and patch side by side.** `ratio --level best --shape textreal,text,json,jsonreal --mode bulk-st,stream-st --parallel 2`: `textreal.best.bulk-st` 10,031,681 to 10,235,903 (+2.04 percent, its `Δ%` against libzstd +0.44 to -1.56) and `textreal.best.stream-st` 10,031,684 to 10,031,684, the stream cell's unresolved class; `text` 620,501 and 620,504 byte-identical; `json` 4,635,395 byte-identical; `jsonreal` 2,865,174 and 2,865,177 byte-identical. The eight-cell Best geo-mean moves +6.57 to +6.30 percent, i.e. the prose cell trades 0.27 points of the tier's lead over libzstd for its 28 percent of wall. The controls at level 13, `prof enc 13 1` on both arms: `dll100` 19,565,854 both, `dll32` 4,229,955 both, `textreal` 10,031,681 stock against 10,235,903 patch, `text` 620,501 both, so the compare-volume and far classes' arms do not move and the record class is protected.

**The corpus-wide price of the uniform arm.** The full 120-cell sweep (six tiers x five core shapes x four modes, `--parallel 6 --mt-workers 2`, one pass per arm) reads geometric mean `Δ%` **+4.04 percent shipped against -4.08 percent at uniform arm 21**, so a uniform 2 MiB `Dense` gives up 8.1 points of the corpus lead, and its worst cell is the tiled record `text.best.stream-st` at -90.97 percent. The shipped +4.04 is the source-tree corpus class the R133 gate reconciles against the recorded +9.51. The prose patch is not swept corpus-wide: it resolves only the `textreal` Best cells (bulk-st and bulk-mt; the stream-st cell keeps `Dense` and the stream-mt grid resolves from its buffered head), so its corpus-wide delta is bounded by the eight-cell reading above, 0.27 points over the tier's eight cells.

**What is not measured in this lane.** The four controls' *wall* multiples were not re-run; their arms are pinned by the sizes above, and their classes cannot move by construction (the 128 KiB `Near` and `Dense` verdicts stand ahead of the prose refinement, and `far_twin_density` accepts dll100's and dll32's heads). The prose patch's own bulk-mt and stream-mt walls and the full-ladder dumps are the landing round's. The todograph item `r146-best-tree-domain-frontier-swept` carries the open decision and `best-tree-domain-head-blind-spot` stays open for the stream-side staging gate.

### The far sort bucket is inside the tier's own reach (R146)

The [job tree's far compare bucket](#the-job-trees-far-compare-bucket-r146) located the whole stream-mt8 lengthening in the census's (1, 8 MiB] candidate-age bucket and named `insert_dubt1`'s `min(curr_idx, max_window)` admission against the chain walk's `ring_half` as the asymmetry to measure. This pass read that structure, the reference's, the emitted offsets the bucket produces, and priced the one form that removes it. The form moves bytes, so it is saved and refused here; the operator owns the trade. **The `x` values below are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**The tree structure puts the bucket inside the domain.** `dll100` resolves `BtDomain::Dense`, and every class of the lattice sets `bt_log` equal to `log2(chain_reach)` — `Near` 12/12, `Dense` 22/22, `Far` 23/23 — so the ring half and the tree's reach are the same number, 4 MiB on `dll100`. `find_best_inner` passes `insert_dubt1` the prune bound `unsort_idx = unsort_limit - win_base` with `unsort_limit = pos - ring_half`, i.e. the *search position's* ring floor, and the descent's own span is `min(curr_idx, max_window)` from the node. Every candidate the batch sort admits is therefore within one ring reach of the search and within one span of the node; the census bucket labelled (1, 8 MiB] holds ages (1, 4 MiB] from the node, all in-domain. A filter at the tier's own reach is a no-op, and the far domain's own tree level cannot tighten it, because its level *is* its reach. The bucket's bytes are genuine multi-KB twins: the census's tail tuples read `curr=6913776 cand=5176800 ml=1737110` and `curr=8363831 cand=6626855 ml=3668897`, i.e. a 1.7 to 3.7 MB common prefix between two positions 1.7 MB apart.

**The reference compares the same bucket.** `ZSTD_DUBT_findBestMatch` computes `unsortLimit = MAX(btLow, windowLow)` from the search position and passes it as `ZSTD_insertDUBT1`'s `btLow`, whose loop is `matchIndex > windowLow` with `windowLow = curr - (1 << windowLog)` from the node — the same construction as ours, with `btLog = chainLog - 1` giving the same 4 MiB ring. Its fill is per job too, so the lengthening is inherited, not introduced. `perf record -F 3000` on the two cells confirms the site carries the wall on both sides: at `bulk-mt8` the reference's inlined `ZSTD_DUBT_findBestMatch` is 30.3 percent of cycles against our `find_best_inner` 15.3 plus `count_from_avx512` 7.9, and at `bulk-st` 42.0 against 20.1 plus 2.0, so the compare volume's 3.9x MT ratio is visible as a 3.9x cycle share.

**What the emitted sequences look like.** `seqstats --level 13` plus `offhist` on the single-threaded 100 MiB frame reads 3,239,359 sequences, 90,866,213 matched bytes (86.7 percent) and 13,991,387 literals. The match mass at offsets past 1 MiB is 56.6 percent of all matched bytes, with a single top offset 3,347,824 carrying 1,736,964 B — the 1.7 MB twin the batch sort orders — and 20.9 percent of the mass at 2^25. The far candidates are not junk: they are the frame's largest matches, and they clear the offset price by three orders of magnitude, so the tree's failing is the cost of *ordering* them, not of emitting them.

**The priced form: cap the batch sort's candidate age.** One throwaway latch, `ZSTDX_BT_SORT_CAP` bytes fed into `insert_dubt1` as `span_d = curr_idx.min(max_window).min(cap)`; unset means the tier's own span. Base binary and latch binary alternate position-balanced rounds of the named cells at `--budget-ms 100`, medians over five or six rounds a side. The cap of 4 MiB is the semantic no-op control on the `Dense` cells (bytes identical, wall identical within the cell's spread) and bites only `jsonreal`'s `Far` 8 MiB reach, which proves the latch itself is free.

<!-- prettier-ignore -->
| cell | base x | 2 MiB cap x | 1 MiB cap x | size, 2 MiB cap | size, 1 MiB cap |
|---|---:|---:|---:|---:|---:|
| dll100.best bulk-st | 1.088 | 1.053 | 0.974 | +0.058% | +0.216% |
| dll100.best bulk-mt8 | 1.508 | 1.091 | 1.031 | +0.060% | +0.233% |
| dll100.best bulk-mt16 | 1.508 | 1.074 | 1.016 | +0.060% | +0.233% |
| textreal.best bulk | 1.261 | 1.106 | 0.990 | +0.348% | +1.275% |
| textreal.best stream | 1.171 | 1.048 | 0.928 | +0.348% | +1.275% |
| jsonreal.best bulk | 0.990 | 0.915 | 0.877 | +0.380% | +0.713% |
| text.best bulk | 1.107 | 1.087 | 1.097 | +0.032% | +0.239% |
| json.best bulk | 0.445 | 0.446 | 0.454 | 0 | 0 |

Sizes are the matrix's own deterministic frame lengths on `json` 4,635,395 B, `text` 620,501, `jsonreal` 2,865,174, `textreal` 10,031,681, `dll100` 19,565,854 bulk and 19,554,295 mt8. The 1 MiB cap is the version the census's worker-invariant/A-B split points at: it removes the whole 8.55x bucket and buys 1.46x on the MT8 deficit cell for +0.23 percent of `dll100` size, while `jsonreal` pays +0.71 points for 11 percent of wall, `textreal` +1.28 points for 21 percent, and `json` is untouched because its `Near` class reaches 4 KiB. The 2 MiB arm is the intermediate price: 0.06 points on `dll100` for half of the wall cut and 0.35 points on `textreal`. The 2 MiB wall column in this table is the mixed session's; the arm was re-measured alone below.

**The ratio sweep.** `ratio --level best --mode bulk-st,stream-st --shape json,jsonreal,text,textreal --parallel 2` moves the eight level-13 cells' geo-mean from +6.57 percent to +5.98 percent denser than libzstd: `textreal` +0.46 to -0.81, `jsonreal` +8.40 to +7.63, `text` -0.18 to -0.42, `json` +18.66 unchanged. The tree's far bucket is therefore 0.59 points of the tier's 6.57-point density surplus, and the rest of the surplus (`json`, `jsonreal`) sits elsewhere.

**Landed: the 2 MiB cap, re-measured alone.** The operator accepted the size-for-wall trade and the constant is in the tree as `SORT_AGE_CAP` (`crates/zstdx/src/encoding/dubt.rs`, `2 << 20` bytes into `insert_dubt1`'s `span_d`). The form was re-measured from one binary with the arm env-flipped, so both arms differ in the cap alone: session 1 ran two position-alternating rounds (`base cap cap base`, two `x` values per cell per arm) and session 2 repeated the five landing cells in two later holds written in opposite orders (`cap base`, then `base cap`). `--budget-ms 100`, `--parallel 1`, corpus fingerprints as below.

<!-- prettier-ignore -->
| cell | session 1 base x | 2 MiB x | wall multiple | 2 MiB size (delta) |
|---|---:|---:|---:|---:|
| dll100.best bulk-st | 1.098 | 1.039 | 0.946 | 19,577,206 (+0.058%) |
| dll100.best bulk-mt8 | 1.530 | 1.084 | 0.708 | 19,565,947 (+0.060%) |
| dll100.best bulk-mt16 | 1.498 | 1.074 | 0.717 | 19,565,947 (+0.060%) |
| dll100.l14 bulk-st | 1.061 | 1.002 | 0.945 | 19,523,903 (+0.075%) |
| dll100.l15 bulk-st | 0.868 | 0.811 | 0.935 | 19,507,115 (+0.084%) |
| textreal.best bulk-st | 1.281 | 1.106 | 0.863 | 10,066,586 (+0.348%) |
| textreal.best stream-st | 1.192 | 1.048 | 0.879 | 10,066,589 (+0.348%) |
| textreal.l14 bulk-st | 1.325 | 1.100 | 0.831 | 10,009,280 (+0.468%) |
| textreal.l15 bulk-st | 0.930 | 0.749 | 0.805 | 9,999,699 (+0.494%) |
| jsonreal.best bulk-st | 1.000 | 0.931 | 0.931 | 2,876,056 (+0.380%) |
| text.best bulk-st | 1.139 | 1.149 | 1.009 | 620,701 (+0.032%) |
| text.best stream-st | 1.147 | 1.157 | 1.009 | 620,704 (+0.032%) |
| json.best bulk-st | 0.438 | 0.448 | 1.023 | 4,635,395 (0) |
| json.best stream-st | 0.430 | 0.435 | 1.010 | 4,635,395 (0) |

Session 2 repeats the arm on the five landed cells at 0.946 to 0.963 (`dll100.best bulk-st` 1.089 to 1.049), 0.723 and 0.728 (the two MT cells, 1.551 to 1.121 and 1.527 to 1.111), 0.865 (`textreal.best` bulk, 1.300 to 1.124) and 0.867 (its stream twin, 1.206 to 1.045), so the MT8 wall cut is proven three times at 0.71 to 0.72 and nothing contradicts session 1. **Two cells pay and neither is a `Dense` or `Far` class:** `json.best` reads +2.3 percent (`Near`, a 4 KiB reach, where the cap never binds, so this is the extra `min` in the descent prologue and spreads over ±2 percent between sessions) and `text.best` +0.9 percent, both inside the cells' own spread and both byte-identical. The 2 MiB arm is free on every cell it bites.

Session 1's sizes for the two recorded levels are `dll100.l14` 19,509,291 to 19,523,903 and `l15` 19,490,771 to 19,507,115, `textreal.l14` 9,962,693 to 10,009,280 and `l15` 9,950,553 to 9,999,699. The eight level-13 cells move `ratio`'s geo-mean from +6.57 to **+6.37 percent** denser than libzstd (`textreal` +0.46 to +0.11, `jsonreal` +8.40 to +7.99, `text` -0.18 to -0.22, `json` +18.66 unchanged), and the corpus-wide 120-cell sweep (six tiers x five core shapes x four modes, `--parallel 6 --mt-workers 2`) reads **+4.04 percent on both arms**, because the five core shapes touch the btlazy rows only at `text.best`, the one cell that moves there (620,501 to 620,701 B, four cells, 0.03 points of ratio).

**Gate and artifacts.** The change moves bytes, so the gate is a decode proof per frame: `dump --all-levels` emitted 98 frames and `dump --stream --all-levels` 392, every one gated inline by `assert_roundtrip` (both in-process decoders re-produce the raw input) and by the libzstd CLI's decode byte-compared against it, with no assertion. `parity --cases 1000 --mt 2,4` reads 0 hard divergences with the corpus's 15 oneshot-asymmetry and 14 block-cap permissiveness classes, `mtcheck bench/corpus` and `mtcheck bench/big` read ALL OK. The landed form is `zstdx-targets/r146-cp/r146-farage-sort-cap-2mib.patch` beside its measured binary `zstdx-bench-farage` and the base `zstdx-bench-base`; `zstdx-bench-farage`'s frames reproduce the latch's 2 MiB arm byte for byte (4,635,395 / 620,701 / 2,876,056 / 10,066,586 / 19,577,206 B at level 13 and 19,565,947 at mt8). Reopen condition: a tree order that skips the far compares without a cap, so the size cost returns to zero.

Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-j2/build cargo build --release -j 3 -p zstdx-bench` on the patched tree, then `ZSTDX_BT_SORT_CAP=1048576 zstdx-bench matrix --mode enc-mt --mt-grid --level best --file bench/big/dll100.raw --mt-workers 8 --parallel 1 --budget-ms 100`; the profiles are `perf record -q -F 3000 -g -o perf-mt8.data -- zstdx-bench-base matrix --mode enc-mt --mt-grid --level best --file bench/big/dll100.raw --mt-workers 8 --parallel 1 --budget-ms 150` and its `--mode enc-st` twin; `offhist` is over the `seqstats --level 13` frame with its raw counterpart linked beside it. The landing round's reproduction is the same latch build (`CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-cp/build cargo build --release -j 3 -p zstdx-bench`) and the same matrix commands with `ZSTDX_BT_SORT_CAP=2097152` against the variable unset, one process per arm, written into `zstdx-targets/r146-cp/wall-s1.log`, `wall-s2.log` and `wall-s2b.log`, with the size sweeps in `ratio-120-base.log` / `ratio-120-cap.log` and the ladder dumps' gate logs `gate-dump-bulk.log` / `gate-dump-stream.log`.

### The level-9 prose row's per-search arithmetic (R146, l9ladder)

The [level-9 decomposition](#the-level-9-row-on-prose-is-the-row-search-with-both-level-9-extras-dormant-r146) left the cell on the row search with both level-9 extras dormant, and read the two payloads' sequence volume as the wall's axis (2,948,256 sequences at mean ML 10.21 on `textreal` against 195,252 at 171.12 on `text`). This pass asked the question that volume does not answer: what each side spends per search on the same payload. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

Corpus, as this lane read it: `textreal.raw` 33,554,432 B fingerprint `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,545,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

**Search volume is at parity; the per-search price is not.** Callgrind over an 8 MiB `textreal` prefix, ours through `prof enc 9 1` and the reference through `zstd -9 -T1` (no cache or branch sim), our search count from the `scan_census` probe and the reference's from the callgrind call count of `ZSTD_RowFindBestMatch_noDict_5_4`:

<!-- prettier-ignore -->
| 8 MiB textreal, level 9 | ours | libzstd |
|---|---:|---:|
| row searches | 2,824,001 | 2,860,541 |
| whole-program Ir | 2,065,918,039 | 1,816,338,217 |
| Ir per search, whole program | 731.6 | 635.0 (x1.152) |
| Ir per search, parse body | 697.7 | 574.3 (x1.215) |
| Ir per search, the row search itself | inlined into the body | 518.1 |
| Ir per search, the block loop | inlined into the body | 56.2 |
| Ir per search, `encode_sequences` | 25.7 | 28.6 |

The two sides search the same positions (ours 1.3 percent fewer) at the same row geometry: both hash 5 bytes into 25 bits, 17 of them selecting one of 2^17 rows and 8 the tag, with 2^21 four-byte slots, so the candidate multiplicity per search is the same object. Ours, exactly: 10.05 collected candidates per search, 10.05 verifies, 1.37 beat-check gates, 1.36 improving candidates at a mean best of 8.44 bytes, gate per verify 0.136.

**Per-search Ir on the named cells, 32 MiB `perf stat` over `prof enc 9 1` and `zstd -9 -T1`:**

<!-- prettier-ignore -->
| 32 MiB level 9 | searches | searches per byte | ours Ir/search | reference Ir/search |
|---|---:|---:|---:|---:|
| textreal | 11,009,095 | 0.328 | 762 | 218 per input byte (7.325G) |
| text | 708,950 | 0.021 | 916 | 33.8 per input byte (1.133G) |

The payloads differ 15.5x in searches per byte at a comparable per-search price, which is the volume axis the decomposition named. The cell ratio moves with the *share* of the cell the search owns, so a per-search cut lands on `textreal.l9` almost 1:1 and on `text.l9` hardly at all.

**Where our extra per-search instructions sit** (Ir-exact from the same callgrind run, ours, per search; the reference's split is not measurable without a latched probe inside C):

<!-- prettier-ignore -->
| term | ours Ir/search | share of the body |
|---|---:|---:|
| the body's own code (`parse_row.rs`) | 376.8 | 54.0% |
| u32/u64 arithmetic (`uint_macros`: `tzcnt`, wraps, rotate) | 81.6 | 11.7% |
| pointer and bounds arithmetic (`mut_ptr`, `non_null`, `const_ptr`, `ptr/mod`) | 79.0 | 11.3% |
| `extend_match` (the two-copy asm loop) | 47.5 | 6.8% |
| slice iteration and `MaybeUninit` stores | 32.8 | 4.7% |
| `price_of` | 24.4 | 3.5% |
| the SIMD tag mask (`sse`, `sse2`, `simd`) | 23.4 | 3.4% |
| `pays_for_offset_lit` | 5.5 | 0.8% |
| `cmp`, `nonzero`, `tables`, `seq_codes` | 20.3 | 2.9% |
| **body total** | **697.7** | 100% |

Two of those terms have no counterpart in the reference at all: `price_of` and the offset-pays store gate are this crate's literal-value selection, 29.9 Ir/search or 15.2 percent of the body, and both are byte-bearing ratio devices rather than waste. The residue of about 95 Ir/search is the packed four-byte entry's phase-1 bookkeeping (the [level-6 record](#the-level-6-row-probes-split-r146) prices the collection at 20 instructions per candidate against the reference's 11, and both sides collect about ten) plus the tag mask's four u32-lane chunks against the reference's one 16-byte tag-byte compare: the packing buys the second cache line per search and pays it back in mask and distance arithmetic.

Version check. The reference's numbers are the system CLI's libzstd 1.5.7 while the harness's own zstd side is the bundled 1.6.0 (the matrix header prints `libzstd 1.6.0, binding 10600`). `ZSTD_RowFindBestMatch` and the `lazy2` row block loop are identical between `zstd-sys-2.1.3+zstd.1.5.7` and `zstd-sys-2.2.0+zstd.1.6.0` — a `diff` over both bodies returns nothing, and the mask helper gains only a RISC-V arm — so the per-search figures carry across.

**The insertion skip, priced.** At level 9's dense prose parse most searches emit nothing: the store gate rejects them (`best_len` below the tier's minimum or the offset not paid), yet the position is inserted and later harvested as a candidate that can only extend short. The throwaway latch `ZSTDX_L9_SKIP_FAIL_INS` (`zstdx-targets/r146-ll/l9-skipinsert-and-census.patch`) skips the scan's insert at every position whose incumbent best is below `min_match`, leaving the covered fill untouched. Bytes from `ratio --level balanced --no-ref`, wall from four alternating pairs of `matrix --full-ladder --level 9 --parallel 1 --budget-ms 200` per arm on one binary, medians:

<!-- prettier-ignore -->
| cell | shipped | skip | frame |
|---|---:|---:|---:|
| textreal.l9 bulk | x1.211 | x1.214 | 10,388,175 → 10,500,291 (+1.080%) |
| textreal.l9 stream | x1.056 | x1.050 | 10,388,178 → 10,500,294 (+1.080%) |
| text.l9 bulk | x0.866 | x0.864 | 642,448 → 659,049 (+2.583%) |
| text.l9 stream | x0.962 | x0.958 | 642,451 → 659,052 (+2.583%) |
| jsonreal.l9 bulk | x0.993 | x0.970 | 2,829,985 → 3,575,722 (+26.35%) |
| dll100.l9 bulk | x0.956 | x0.907 | 19,570,844 → 20,198,086 (+3.20%) |

The skip is inert on `json` (its head resolves `BalancedStore::Chain`, so no row scan runs) and it sells wall only on the two cells this tier already wins: 5.1 percent on `dll100.l9` and 2.4 on `jsonreal.l9`, for 3.2 and 26.4 points of size, and nothing at all on either prose cell. The controls on the same binary read `textreal.l3` x1.079, `textreal.l6` x1.197, `text.l3` x1.047 and `text.l6` x1.190.

**Verdict: nothing lands.** The search volume is at the reference's, the reference's own insertion runs from `nextToUpdate` over every position while ours inserts once per scan iteration and never at the lazy-stepped positions (3,930,753 scan inserts against 31,530,105 covered-fill inserts on `textreal`), so the insertion policy is below the reference's volume already and the skip prices as a ratio trade the operator has not authorized. The cell's lever is per-search arithmetic inside the row search, which the row-scan lane owns. Reopen on a byte-identical form that cuts the phase-1 per-candidate bookkeeping or the tag mask, priced on `textreal.l9` and `text.l9` with `textreal.l6` as the control; the skip trade above is the operator's pick and is recorded on item `textreal-l9-row-search-handoff`. The refusal is in [negative/matchers.md](../negative/matchers.md#the-level-9-prose-rows-insertion-skip-r146).

**Re-attribution: the `price_of` row is the whole `price.rs` share.** The [offset-price record](../negative/matchers.md#the-level-9-rows-offset-price-is-at-its-floor-r146-priceof) splits that row on the same 8 MiB prefix: the offset log `ilog2(offset + 1)` is 6.3 Ir per search and the offset-pays gate 3.7, so the pair is 10.1 per search where this table sizes it at 29.9, and its removal ceiling, measured by ablation, is 1.13 percent of the whole encode. The rest of the row is `lit_value` at 4.2 and the inlined block's moves at 2.7, the literal-value model the walk needs to make the same decisions. The row's number stands as the `price.rs` file share under a `--profile bench` build (25.3 per search), not as the offset log alone, and the tag-mask row is that layout's price whose alternative is already refused in the [level-6 record](../negative/matchers.md#the-level-6-row-bands-4-byte-entry-is-at-its-floor-r146).

Reproduction. `CARGO_TARGET_DIR=zstdx-targets/r146-ll/build cargo build --release -j 3 -p zstdx-bench` for the timing binary and the same with `--features scan_census` for the probe; `valgrind --tool=callgrind --cache-sim=no --branch-sim=no` over `prof enc 9 1` on `head -c 8388608 bench/corpus/<shape>.raw` and over `zstd -9 -T1 -q -f -c` on the same prefix, with the reference's call count read from the `cfn=(N) ZSTD_RowFindBestMatch_noDict_5_4` `calls=` fields; `perf stat -e instructions,cycles` over `prof enc 9 1` and `zstd -9 -T1 -c` for the 32 MiB cells.

### The scan census harness: the insert path against the search path (R146, parityscore)

Four R146 lanes hand-built a `scan_census` counter patch for one question each (Best-tier compare volume, row phase-1 per-candidate cost, level-9 per-search split, level-6 probe attribution) and every patch was reverted, so this round folded the counter set into the compiled-out `scan_census` feature and used it once. The additions are test-and-tooling only: no encoder branch moves, and the feature-off release binary emits the same frames as the base commit. Where this page quotes a wall ratio, it is `AbReport::print`'s zstdx-over-libzstd duration ratio, so x > 1 is our deficit; the tables in this section carry no wall ratio.

**Interface.** The counters live in `crates/zstdx/src/encoding/match_generator/census.rs` behind `#[cfg(feature = "scan_census")]`, with the row sites in `parse_row.rs`, the price sites in `price.rs` and the DUBT compare sites in `dubt.rs`. Build with `CARGO_TARGET_DIR=<dir> cargo build --release -j 3 -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc <level> <iters> <file...>` prints one `census <path>:` block per file and resets the counters after each file. The report lines and what each field counts:

| line | fields |
|---|---|
| `census blocks=...` | the existing fast-family scan block, per-pair and per-sequence means, including the seed-offset probe counts and the second-position repcode probe and emit counts |
| `census row:` | `searches` row-search calls including lazy steps, `cands` phase-1 admitted candidates, `cands/search`, `gates/search` collected candidates whose 4-byte beat check passed (extend calls), `improves/search` candidates that extended the best, `ins` every `row_insert` (scan and block-start paths), `fill` `row_insert_fill` (covered fill, LDM catch-up, rep continuation), `scan_ins/search` = `(ins - fill) / searches`, `fill/scan` |
| `census spec:` | `steps` row scan-body iterations, and the share of them whose speculated `pos + 1` row fault the lazy walk's first attempt took (`lazy`), whose store-gate miss stepped one position (`step1`), and whose miss stepped further (`gone`, nothing faulted that position under the shipped form); `used` is `lazy + step1`. The second group is the loop-top ramp-step class (`miss_count >= 3`, so a miss would step past one): `ramp` its share of `steps`, `ramp_emit` the share of that class the store gate then passed, i.e. the share a ramp-target fault wastes, and the covered total is `used + gone` |
| `census tail:` | `steps` loop tops within `SPEC_TAIL_BYTES` (256 B) of the segment end, `tail` their share of all steps, `tail_ramp` the ramp-class share of those steps, `tail_ramp_emit` the share of that tail class the store gate passed against `body_ramp_emit` for the rest of the segment, `emits` every store-gate pass and `emit_ext` the share of emissions whose `rep1_row` continuation returned past the emitted match end, i.e. the share the pre-emit `start + ml` fault misses |
| `census dubt:` | `searches` `find_best_inner` entries, `sorts/search` `insert_dubt1` batch-sort descents, `desc/search` sorted-descent compares, `rep/search` repcode-probe compares |
| `census cmp:` | per-site mean resolved length `ml`, inherited prefix `start`, `verified = ml - start`, `lt4` calls resolving inside four bytes; `sortcmp/search` is the batch sort's compare count per search |
| `census sort:` | the batch-sort resolved-length histogram in bands [0,4), [4,8), [8,16), [16,32), [32,64), [64,inf) and the summed bytes per band |
| `census price:` | `price_of` calls, `pays_for_offset_lit` calls, and its rejects (rep hits count as calls and never reject) |

**Band edges.** The `census sort` bands are half-open and a compare resolving exactly on an edge belongs to the upper band, so an `ml` of 4 is band 1. The predicate is `partition_point(|&b| b <= ml)` over the five edges, which leaves the [64, inf) band open without a sentinel entry. `lt4` on `census cmp` is the separate `ml < 4` counter. The R147 review's reading was a 1 MiB `textreal` L13 pass, not L1: the Fastest row runs no DUBT compare, so its `census sort` line is empty. At the corrected predicate that L13 pass reads `bands=9741/1080463/456970/60235/21963/7395 bytes=578/6193156/4474379/1284163/999075/913601`; the old predicate read `bands=9741/1232434/314724/51914/20807/7147`, because 151,971 compares resolved exactly at 8 and stayed one band low there, and its `lt4` was unchanged. No table on this page quotes a band histogram, so no recorded row moves: the [compare-volume census](#the-best-tiers-compare-volume-census-r146) `lt4` columns count `ml < 4`, and the [prefix census](#the-batch-sorts-compare-prefix-census-r146) `lt8` and `lt16` shares came from a throwaway half-open histogram of its own.

The counters are relaxed atomics, so a census build is for one single-threaded pass and never for timing; they add about 3 percent of the instructions and must stay out of every timing binary. The feature is a no-op codegen-wise: a base binary at `ee0da7bf` and a feature-off build of this tree dump `dump <dir> --all-levels --parallel 2` (98 frames) and `dump <dir> --stream --all-levels --parallel 2` (392 frames) with an empty `diff -r`.

**The level-6 and level-9 cells, full payload.** Counts per named cell: 32 MiB bulk single-thread for `textreal` and `json`, one 100 MiB frame for `dll100` (`bench/big/dll100.raw`). `scan ins` = `ins - fill`; `price/search` = `price_of / searches`; the gate reject share is of the gate calls.

<!-- prettier-ignore -->
| cell | searches | cands/search | gates/search | scan ins/search | fill ins | price/search | gate/search | gate rejects |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal.l6 | 8,757,162 | 4.87 | 1.070 | 0.563 | 31,229,887 | 0.770 | 0.380 | 40,290 (1.2%) |
| textreal.l9 | 11,009,095 | 10.05 | 1.367 | 0.357 | 31,530,105 | 0.870 | 0.276 | 82,038 (2.7%) |
| json.l6 | 5,831,390 | 2.00 | 0.931 | 0.594 | 28,503,968 | 0.581 | 0.324 | 819,401 (43.4%) |
| dll100.l9 | 17,867,456 | 3.68 | 0.778 | 0.548 | 47,984,604 | 0.541 | 0.164 | 66,207 (2.3%) |

The level-9 cells run `price_of` on 0.87 and 0.54 of their searches and the offset gate on 0.28 and 0.16; at level 6 the prose cell gate is on 0.38 of searches, while `json.l6` rejects 43.4 percent of its gates, which is the lazy band's literal-price filter doing the work the prose cells do not need.

**The insert path against the search path.** Instruction attribution is callgrind over an 8 MiB prefix per cell, on a build of this tree **without** the feature so the atomics do not inflate the count (`RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none" cargo build --release -j 3 -p zstdx-bench`), one `prof enc <level> 1` pass per cell and `callgrind_annotate --inclusive=no --auto=yes --threshold=100`. Sum the annotated self costs of the search path (`row_match_mask`, `row_search`/`row_search_cap`, the `head` lookup) and of the insert path (`row_entry`, `head_ptr`, `row_insert`, and the covered fill's loop control in `RowEmit::emit`); the shared `row_hash_at` inlined lines are excluded from both, and the parse-body denominator is every `parse_row.rs` self line plus callgrind's `<counts for unidentified lines>` row, so it equals the function's own self cost. Line ranges at this commit: search 175-201, 223-394 and 115-121; insert 157-160, 126-133, 402-418 and 546-560.

<!-- prettier-ignore -->
| cell (8 MiB) | search Ir/search | insert Ir/insert | insert/search | insert share of search+insert | insert share of parse body | search share of parse body | phase-1 Ir/cand |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal.l6 | 118.9 | 14.2 | 0.488 | 32.8% | 19.0% | 39.0% | 15.1 |
| textreal.l9 | 200.5 | 14.3 | 0.223 | 18.2% | 11.9% | 53.2% | 14.5 |
| json.l6 | 70.6 | 13.8 | 1.069 | 51.7% | 28.7% | 26.8% | 16.7 |
| dll100.l9 | 84.6 | 13.6 | 0.384 | 27.8% | 15.2% | 39.5% | 15.8 |

**Reading.** The insert path is a roughly constant 13.6 to 14.3 Ir per stored entry across every cell and level, and it is cheaper than the search on three of the four cells: at `textreal.l6` it is 0.49 of the search's instructions, at `textreal.l9` 0.22 and at `dll100.l9` 0.38. Only `json.l6` inverts the ratio, where the search finds 2.00 candidates per call and the insert path pays the fixed per-entry price 1.07 times over. The level-6 to level-9 step lengthens the search per call from 118.9 to 200.5 Ir on prose while the entry store stays flat, so the level-9 deficit sits in the search's per-search work, not in the insert path. The phase-1 collection is also flat across the cells at 14.5 to 16.7 Ir per collected candidate, so it is a level-6-and-9 constant rather than a level-9-only term. The harness answers the four lanes' questions with one build: compare volumes and the sort histogram from `census dubt`/`census cmp`/`census sort`, the per-candidate phase-1 price from `cands` and the callgrind ranges, the per-search split from `census row`, and the level-9 `price_of`/gate volume from `census price`.

Reproduction. `CARGO_TARGET_DIR=zstdx-targets/r146-sc/census cargo build --release -j 3 -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc <level> 1 bench/corpus/<shape>.raw` and `zstdx-bench prof enc 9 1 bench/big/dll100.raw`; the Ir split build is the same tree without the feature and with `RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"`, run under `valgrind --tool=callgrind --cache-sim=no --branch-sim=no` over an 8 MiB `head -c 8388608` prefix. Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

### The ladder-wide ratio-speed curve under the prose key (R146)

The Best-tier trade recorded above is priced from four Best cells, and the operator's bar on it is the whole ladder. This pass builds both arms once and sweeps the seven ladder rows on the five payloads in one batch per arm, so the trade reads as a movement of the ratio-speed curve instead of four isolated cells. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** `ratio` is ours, raw bytes over frame bytes, and `Δ%` is `ratio`'s own sign at the paired libzstd level, positive = denser than libzstd.

**Method.** Two release builds of base `2c8c6d69`, `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-cv/build-a` for the shipped arm and `build-b` with `zstdx-targets/r146-m/r146-prose-dense-21.patch` applied for the prose-`Dense`-21 arm; the binaries sit at `zstdx-targets/r146-cv/zstdx-bench-shipped` and `zstdx-bench-prose` beside the patch. Two position-balanced rounds (`shipped`, `prose`, `prose`, `shipped`), each arm's batch in one exclusive `flock -x` hold under `timeout`:

```
zstdx-bench-$ARM matrix --mode enc-st --full-ladder --level 1,3,6,9,13,17,19 \
  --shape textreal,text,jsonreal,json --file bench/big/dll100.raw --parallel 1 --budget-ms 300
zstdx-bench-$ARM ratio --level fastest,fast,balanced,best,opt,ultra --mode bulk-st,stream-st \
  --shape textreal,text,jsonreal,json --parallel 4
```

`matrix` carries the level-6 row and the 100 MiB `dll100` payload that `ratio`'s six-tier corpus does not reach. The MiB/s and `x` columns are the mean of the two rounds' printed values; every frame size is deterministic and identical across rounds, so both ratio columns are exact. Corpus fingerprints (FNV-1a over the stored bytes, the `ratio` header's own fold): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

<!-- prettier-ignore -->
| payload | level | shipped ratio | shipped Δ% | shipped MiB/s | shipped x | prose ratio | prose Δ% | prose MiB/s | prose x |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal | l1 | 2.47 | +0.93 | 295 | 1.536 | 2.47 | +0.93 | 294 | 1.546 |
| textreal | l3 | 2.82 | -0.01 | 240 | 1.091 | 2.82 | -0.01 | 240 | 1.087 |
| textreal | l6 | 3.05 | -0.45 | 94 | 1.217 | 3.05 | -0.45 | 93 | 1.220 |
| textreal | l9 | 3.23 | +0.53 | 61 | 1.236 | 3.23 | +0.53 | 61 | 1.235 |
| textreal | l13 | 3.33 | +0.10 | 13 | 1.137 | 3.28 | -1.56 | 16 | 0.999 |
| textreal | l17 | 3.57 | -0.73 | 6 | 0.835 | 3.57 | -0.73 | 6 | 0.875 |
| textreal | l19 | 3.68 | +0.00 | 4 | 0.966 | 3.68 | +0.00 | 3 | 1.034 |
| text | l1 | 3.60 | +2.35 | 342 | 1.448 | 3.60 | +2.35 | 341 | 1.451 |
| text | l3 | 4.00 | +0.12 | 330 | 1.040 | 4.00 | +0.12 | 326 | 1.049 |
| text | l6 | 4.50 | -0.34 | 117 | 1.200 | 4.50 | -0.34 | 116 | 1.212 |
| text | l9 | 52.23 | -0.33 | 845 | 0.883 | 52.23 | -0.33 | 816 | 0.937 |
| text | l13 | 54.06 | -0.21 | 187 | 1.142 | 54.06 | -0.21 | 165 | 1.330 |
| text | l17 | 58.28 | -0.68 | 118 | 0.803 | 58.28 | -0.68 | 116 | 0.817 |
| text | l19 | 59.23 | +0.04 | 72 | 0.847 | 59.23 | +0.04 | 72 | 0.867 |
| jsonreal | l1 | 7.94 | +0.70 | 920 | 1.224 | 7.94 | +0.70 | 922 | 1.217 |
| jsonreal | l3 | 9.11 | +0.18 | 730 | 1.185 | 9.11 | +0.18 | 730 | 1.184 |
| jsonreal | l6 | 10.02 | +1.36 | 277 | 1.085 | 10.02 | +1.36 | 274 | 1.079 |
| jsonreal | l9 | 11.86 | +10.94 | 222 | 1.008 | 11.86 | +10.94 | 216 | 1.038 |
| jsonreal | l13 | 11.67 | +7.96 | 46 | 0.974 | 11.67 | +7.96 | 46 | 1.027 |
| jsonreal | l17 | 12.16 | -0.25 | 16 | 0.857 | 12.16 | -0.25 | 16 | 0.875 |
| jsonreal | l19 | 12.75 | -0.03 | 8 | 0.789 | 12.75 | -0.03 | 8 | 0.831 |
| json | l1 | 6.41 | +5.03 | 680 | 1.207 | 6.41 | +5.03 | 683 | 1.207 |
| json | l3 | 5.30 | +0.05 | 438 | 1.059 | 5.30 | +0.05 | 428 | 1.092 |
| json | l6 | 6.67 | +15.81 | 172 | 1.070 | 6.67 | +15.81 | 172 | 1.078 |
| json | l9 | 7.20 | +20.99 | 148 | 0.794 | 7.20 | +20.99 | 148 | 0.792 |
| json | l13 | 7.24 | +18.66 | 78 | 0.427 | 7.24 | +18.66 | 78 | 0.439 |
| json | l17 | 7.48 | -0.13 | 8 | 0.843 | 7.48 | -0.13 | 8 | 0.884 |
| json | l19 | 7.42 | +0.07 | 3 | 0.964 | 7.42 | +0.07 | 3 | 1.049 |
| dll100 | l1 | 4.36 | +99.13 | 572 | 0.907 | 4.36 | +99.13 | 558 | 0.932 |
| dll100 | l3 | 4.98 | +46.69 | 440 | 0.948 | 4.98 | +46.69 | 439 | 0.948 |
| dll100 | l6 | 3.70 | -1.89 | 158 | 1.119 | 3.70 | -1.89 | 158 | 1.118 |
| dll100 | l9 | 5.36 | +16.00 | 152 | 0.953 | 5.36 | +16.00 | 154 | 0.963 |
| dll100 | l13 | 5.36 | +14.71 | 35 | 1.085 | 5.36 | +14.71 | 36 | 1.112 |
| dll100 | l17 | 6.03 | +19.15 | 16 | 0.875 | 6.03 | +19.15 | 16 | 0.901 |
| dll100 | l19 | 6.32 | +19.85 | 9 | 0.954 | 6.32 | +19.85 | 9 | 1.001 |

**The arm's write side is `textreal`'s Best row alone.** Levels other than 13 are code-identical between the arms, and the four Best cells that the prose key rejects or that already resolve another class carry identical frames (620,701 B `text`, 4,635,395 B `json`, 2,876,056 B `jsonreal`, 19,577,206 B `dll100`), so their Δx column samples the binary-placement lottery and the machine's spread rather than the arm: the two prose rounds read `text.l13` at x1.521 and x1.140 on identical bytes, and the level-9 and level-19 cells move by more than 10 percent between rounds. The one movement in the table is `textreal.l13`: 10,066,586 to 10,235,903 B (+1.68 percent of frame, Δ% +0.10 to -1.56), 13 to 16 MiB/s, x 1.137 to 0.999, a wall multiple of 0.88 with the two rounds at 0.951 and 0.805.

**1. The curve does not move right at the ladder level.** At the arm's own density 3.28:1 the shipped ladder interpolates log-linearly to 28 MiB/s between `l9` (3.23:1 at 61 MiB/s) and `l13` (3.33:1 at 13 MiB/s), 1.8x the arm's 16 MiB/s; at a fixed 16 MiB/s the same segment reads 3.32:1, so the arm's point is 1.2 percent sparser. The arm is a movement along the Best row's own trade and it lands under the ladder's own cheaper point. The table also shows why the recorded 0.72x does not reproduce: the landed 2 MiB far-sort cap already recovered most of the row's wall, `textreal.best` reading x1.137 here against the record's pre-cap x1.276 to x1.385, which leaves 0.88x for +1.68 points as the current exchange rate.

**2. The knee sits at the Best row, and the arm does not move it.** Marginal ladder steps on the shipped arm, density bought over the speed multiple paid:

<!-- prettier-ignore -->
| step | textreal | text | jsonreal | json | dll100 |
|---|---:|---:|---:|---:|---:|
| l1 to l3 | +14.0% / 1.23x | +11.3% / 1.04x | +14.6% / 1.26x | -17.4% / 1.55x | +14.3% / 1.30x |
| l3 to l6 | +8.1% / 2.56x | +12.3% / 2.82x | +10.0% / 2.64x | +25.9% / 2.56x | -25.7% / 2.79x |
| l6 to l9 | +5.9% / 1.54x | +1061% / 0.14x | +18.3% / 1.25x | +8.0% / 1.15x | +44.7% / 1.04x |
| l9 to l13 | +3.2% / 4.69x | +3.5% / 4.52x | -1.6% / 4.76x | +0.6% / 1.89x | -0.0% / 4.33x |
| l13 to l17 | +7.0% / 2.17x | +7.8% / 1.58x | +4.3% / 2.82x | +3.3% / 10.47x | +12.5% / 2.19x |
| l17 to l19 | +3.3% / 1.50x | +1.6% / 1.65x | +4.8% / 1.94x | -0.7% / 2.50x | +4.9% / 1.78x |

The l9 to l13 step owns the ladder's minimum return, density points per speed doubling (points bought over log2 of the time multiple): `textreal` 1.4, `text` 1.6, `json` 0.7, `dll100` 0.0 and `jsonreal` -0.7, against 2.2 to 47 on every other step, which puts the knee on the Best row. `jsonreal`'s l13 point is dominated by its own l9 at 1.6 points sparser for 4.8x. The landed cap lifted that point, `textreal.best` x1.137 against x1.276 to x1.385 pre-cap and `jsonreal.best` 0.974 against 1.000, and left it the worst step, so the knee stays on the Best row. The arm moves the `textreal` endpoint inside that row and leaves the segment and the other four payloads' l13 points unchanged, so the knee is unmoved: the 48-cell `ratio` geo-mean reads +2.62 percent shipped against +2.58 percent at the arm, its level-13 subset +6.36 against +5.92.

**Verdict.** The prose-`Dense`-21 arm moves the Best row's endpoint on `textreal` alone, +1.68 percent of frame for 13 to 16 MiB/s (x 1.137 to 0.999), and it does not move the ladder-wide curve right, since the shipped ladder interpolates 1.8x faster at the arm's density and 1.2 percent denser at its speed. The knee after `2c8c6d69` sits on the l9 to l13 step (0 to 3.5 points for 1.9x to 4.8x, negative on `jsonreal`), the 2 MiB far-sort cap lifted that point 11 percent of wall on `textreal` and 1 to 3 percent on the others without moving it off the Best row, and the arm changes the endpoint, not the knee.

Not measured here: the single-threaded streaming Best cell keeps `BtDomain::Dense` because its first block is 128 KiB (the prior record's staging-gate note), so the arm's stream-st frames are byte-identical and the bulk-mt/stream-mt walls stay the landing round's. The arm is not landed; the operator decides on the table above.

### The level-9 row search's delta is candidate volume, and its per-candidate price is flat (R146, l9search)

The [census harness record](#the-scan-census-harness-the-insert-path-against-the-search-path-r146-parityscore) settled that the level-9 deficit is not the insert path (a flat 13.6 to 14.3 Ir per stored entry, 11.9 percent of the prose parse body) and left the row search as the term: 118.9 Ir per search at level 6 against 200.5 at level 9 on the same payload. This lane asked the census which counter carries that 81.6-instruction step, then priced one change against each candidate term. **The `x` values on this page are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit; this lane reports no wall ratio (see the gate note).**

Corpus, as this lane read it: `textreal.raw` 33,554,432 B fingerprint `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

**The census diff names the candidate count.** `prof enc` on the full 32 MiB `textreal` payload and on the 8 MiB prefix the Ir split uses, base commit 141552bf:

<!-- prettier-ignore -->
| cell | searches | cands/search | gates/search | improves/search | scan ins/search | fill ins | price/search |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal.l6, 32 MiB | 8,757,162 | 4.87 | 1.070 | 1.069 | 0.563 | 31,229,887 | 0.770 |
| textreal.l9, 32 MiB | 11,009,095 | 10.05 | 1.367 | 1.364 | 0.357 | 31,530,105 | 0.870 |
| textreal.l6, 8 MiB | 2,212,897 | 4.78 | 1.057 | 1.055 | 0.567 | 7,774,647 | 0.761 |
| textreal.l9, 8 MiB | 2,824,001 | 9.52 | 1.314 | 1.311 | 0.372 | 7,797,321 | 0.845 |

Every other counter is flat or nearly so: the gate and improve volumes move with the candidate count (1.057 to 1.314, i.e. 13 percent of the collection passes the four-byte beat check on both rungs), the scan insert count *falls* at level 9, and `price_of` moves from 0.76 to 0.85 per search. The insert path's per-entry price is level-invariant by the census record. The one counter that doubles is `cands/search`.

**Per-line Ir puts 92 percent of the step on that doubling.** Callgrind over the 8 MiB `textreal` prefix at both rungs, `callgrind_annotate --inclusive=no --context=0` on `parse_row.rs` (the whole row search inlines into `start_matching_row::<4, false, false>`; `row_search_cap` self cost 305.0 Ir/search at level 6 and 376.8 at level 9):

<!-- prettier-ignore -->
| phase-1 site | Ir/cand l6 | Ir/cand l9 |
|---|---:|---:|
| the `matches != 0` / `remaining > 0` loop guard | 4.07 | 3.50 |
| mask clear (`matches &= matches - 1`) and slot resolve | 2.00 | 2.00 |
| entry load and the sentinel `test` | 2.00 | 2.00 |
| distance `sub`/`and`, reach `lea`/`cmp`/`jae` | 2.00 | 2.00 |
| candidate `sub`, buffer store, `n` increment | 1.00 | 1.00 |
| **phase-1 total per collected candidate** | **15.1** | **14.5** |
| phase-2 iteration and the four-byte beat check | 3.0 | 3.0 |

The candidate-scaling lines move +65.9 Ir/search and phase 2's beat check +9.5, which is the 71.8 of the 71.8 (the remaining lines of the file are the level-9 insert and the parse-body deltas, which subtract). The per-candidate price is therefore level-invariant at 18.1 against 17.5 Ir, and the step is the collection's *volume*: 4.78 to 9.52 candidates per search. That volume is the level's own reach, not a search-side term: level 6 is `row(19, 4, W21, 8, 1)` with a 2 MiB window, level 9's row twin is `row(21, 4, W26, 16, 2)` under `with_chain_reach` at `BALANCED_ROW_REACH` (16 MiB), so the same 16-slot, one-line row admits three to four times the in-window share. The row layout and the reach belong to the row-layout and domain-frontier lanes, and narrowing the reach moves bytes, which this row's geometry may not.

**Refused: the two bookkeeping terms outside the packing, priced at both rungs.** The [level-6 record](../negative/matchers.md#the-level-6-row-bands-4-byte-entry-is-at-its-floor-r146) fixed the entry's own five instructions (the sentinel `test`, the distance `and`, the reach `lea`, the candidate `sub`) as the packing's price. Two loop terms it listed as outside that set were built and priced byte-identically:

- The mask rotation after the head lookup ran as `(m >> head) | (m << (row_mask + 1 - head)) & field_mask`, three instructions, 8.0 Ir/search at level 9. At `ROW_LOG` 4 and 5 the field is exactly the low 16 or 32 bits of the `u64` mask, so `rotate_right` inside that width is the same permutation with one `ror`, and 0 is the identity in both forms.
- The window base pointer is read through the slice inside the collection loop, where the base build rematerializes it as a stack reload per candidate (`mov 0x8(%rsp),%r10` in the `objdump`). Hoisting it out of the loop was priced as a register.

Whole-program Ir on the 8 MiB `textreal` prefix, one fresh process per rung and one build per arm:

<!-- prettier-ignore -->
| arm | level 6 | level 9 |
|---|---:|---:|
| base | 1,367,150,737 | 2,065,762,625 |
| rotate + hoist | 1,359,731,677 (-0.54%) | 2,076,182,427 (+0.50%) |
| rotate only | 1,359,727,194 (-0.54%) | 2,076,177,996 (+0.50%) |

The hoist is inert; the rotate is the whole delta, and it changes sign between the two rungs. Level 6 and level 9's row twin share `row_log` 4 but are different instantiations (`<4,false,false>` against the LDM-enabled `<4,false,true>`), so the same one-instruction permutation moves different registers in the surrounding loop — the placement class this page keeps hitting. **Nothing lands**: the form buys 0.54 percent at the control rung and costs 0.50 percent on the cell the lane was opened for. The patch is `zstdx-targets/r146-l9/l9-row-bookkeeping.patch` beside its measured binaries in `zstdx-targets/r146-l9/{ir,build}/release/zstdx-bench`.

**Refused: two restructures of the phase-1 exit test.** The guard is the largest single phase-1 line at 4.07 and 3.50 Ir per candidate, four instructions for two exit conditions, so both byte-identical re-spellings in `parse_row.rs` were built and priced. Taking the attempt budget out of the loop (collect the whole row, truncate `n` to `attempts` afterwards — legal because `CAND_CAP == 1 << ROW_LOG` holds every slot, and the truncation reproduces the budgeted prefix exactly) reads **1,554,935,788 at level 6, +13.7 percent, and 2,162,488,822 at level 9, +4.7 percent**: with `n` no longer bounded by the loop the compiler adds a `cmp $0x10` capacity check and moves the buffer store out of the loop, and the phase-2 loop loses a hoisted base register (`mov 0x30(%rsp),%rcx` per candidate where the base held `lea (%r10,%r8,1),%rcx`). Folding the two `continue`s into one nested admission `if` — which removes the branch back to the loop head and with it the second emitted exit test — reads **1,393,810,727 at level 6, +1.95 percent, and 2,116,546,820 at level 9, +2.4 percent**. Both are the placement effect the [measurement page](../../pitfalls/workflow/measurement.md) warns about: the loop body's instruction shape, not its instruction count, decides. Patches `zstdx-targets/r146-l9/l9-refused-a-budget-tail.patch` and `l9-refused-b-nested-admission.patch` beside the measured binaries.

**Verdict.** The 81-instruction level-6-to-level-9 step is the row's candidate volume at a per-candidate price that is already level-invariant and, inside the packed entry's own five instructions, at floor. Every form this lane built around that price lost: the three byte-identical spellings priced above read +13.7 to +0.50 percent on at least one named rung, and none narrows the step. The search-side levers that remain are the 3.0 Ir of phase 2 per collected candidate and the guard's four instructions; any form that changes or perturbs the collection loop has to beat the base layout's placement, so the next attempt should be priced with `objdump` on the whole 27-instruction loop before a build. Reopen condition: a byte-identical form that removes one instruction from the collection loop *at the same loop layout* (the base asm is the reference: 27 instructions per collected candidate), priced on both rungs and gated by the batched dump.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-l9/build cargo build --release -j 3 -p zstdx-bench --features scan_census` for the census, the same without the feature for a timing binary and with `RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"` for the Ir split into `.../r146-l9/ir`; `zstdx-bench prof enc <6|9> 1 <file>`, `head -c 8388608 bench/corpus/textreal.raw` for the prefix, `valgrind --tool=callgrind --cache-sim=no --branch-sim=no` for the Ir counts and `objdump -d --demangle` on the `start_matching_row::<4, false, false>` symbol for the loop.

### The row's tag stripe, priced as a wall trade (R146, rowlayout)

The [level-9 per-search census](#the-level-9-prose-rows-per-search-arithmetic-r146-l9ladder) splits the cell's per-search excess into the phase-1 bookkeeping the packed 4-byte entry forces and a 23.4 Ir/search SIMD tag mask that the reference replaces with one 16-byte tag-byte compare, and the [level-6 record](../negative/matchers.md#the-level-6-row-bands-4-byte-entry-is-at-its-floor-r146) leaves that mask as the packing's own price. This lane built the layout the comparison implies — the tag byte moved out of the packed entry into a row-contiguous stripe, so the mask is libzstd's one vector compare — and priced the full swap as a trade: wall on every level-9 and level-6 cell plus the corpus-wide ratio. Nothing lands; the form is byte-identical, so the trade is wall against wall. **The `x` values below are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit; a wall multiple is the stripe arm's `x` over the packed arm's `x` in the same session, so 1.019 means the stripe reads 1.9 percent slower.**

**The form.** `RowHandle` gains a third plane: one tag byte per entry, row-contiguous at 16 bytes per 16-slot row, so a row is the 64-byte packed-position line plus a 16-byte tag line inside a stripe of `1 << hash_log` bytes (the level-9 row twin is `row(21, 4)`: 8 MiB of entries, a 2 MiB stripe). `row_match_mask` becomes a `movdqu` + `_mm_set1_epi8` broadcast + `pcmpeqb` + `movemask_epi8` per 16 entries against the packed form's `movdqu` + `psrld` + `pcmpeqd` + `movmskps` + `shl`/`or` per four, so a 16-slot row's mask drops from four chunks to one. The packed entry keeps its 24-bit biased position and zero sentinel untouched, so the candidate set, the distance arithmetic and the sentinel gate are unchanged and the encoder's bytes cannot move; `row_insert` writes the stripe byte beside the entry, and the fill's and scan's prefetches gain the tag line. The cycling head byte stays in its own array (libzstd spends its tag-row byte 0 on the head; ours keeps all 16 slots). The stripe's bytes on a zeroed entry are dead — the phase-1 sentinel gate rejects the entry before the distance and spends no attempt — so no table clear touches it. This is the object R124 built and measured as instructions (`jsonreal.l9` +2.66 percent, `textreal.l9` +0.13, `dll100.l9` -1.07, `l5` json +3.94, `l7` json +1.58, `l11`/`l12` json -4.92); what this lane adds is the wall, the byte gate at cell scale and the ratio.

**Byte identity.** The all-levels gates that cover the row family are diff-empty against the base commit's binary (`dump --levels 9,6`, `dump --levels 9,6 --workers 4` and `dump --stream --levels 9,6`, 14 + 14 + 56 frames), and the full 120-cell `ratio` sweep returns identical frame bytes in every cell, with the same geo-mean and the same worst and best cells on both arms. So the layout carries **zero ratio cost**: the trade below is wall against wall, and the size column is 0 on every cell by construction. The row's insert count per search is what the second store rides: the covered fill inserts every position, so the stripe adds one byte store per insert and one line demand per search.

**Wall, position-alternating, three rounds a side (`matrix --mode enc-st --full-ladder --level 9,6`, `--parallel 1 --budget-ms 200`; `dll100` through `--file bench/big/dll100.raw`, its mt8 cell through `--mode enc-mt --mt-grid --full-ladder`; two rounds for mt8).** `x` is the median of the round medians, brackets the arm's full range:

<!-- prettier-ignore -->
| cell | packed `x` [range] | stripe `x` [range] | wall multiple | size delta (frame) |
|---|---:|---:|---:|---:|
| textreal.l9 bulk | 1.232 [1.225..1.244] | 1.256 [1.255..1.258] | 1.019 | 0 (10,388,175 B) |
| textreal.l9 stream | 1.080 [1.065..1.081] | 1.086 [1.079..1.090] | 1.006 | 0 (10,388,178 B) |
| text.l9 bulk | 0.884 [0.864..0.897] | 0.880 [0.868..0.903] | 0.995 | 0 (642,448 B) |
| text.l9 stream | 0.980 [0.948..1.075] | 0.989 [0.980..1.075] | 1.010 | 0 (642,451 B) |
| jsonreal.l9 bulk | 1.011 [1.008..1.014] | 1.077 [1.076..1.083] | 1.065 | 0 (2,829,985 B) |
| dll100.l9 bulk | 0.952 [0.949..0.956] | 0.983 [0.980..0.985] | 1.033 | 0 (19,570,844 B) |
| dll100.l9 bulk-mt8 | 1.750 [1.712..1.787] | 1.803 [1.799..1.806] | 1.030 | 0 (19,750,021 B) |
| textreal.l6 bulk | 1.224 [1.222..1.227] | 1.201 [1.198..1.206] | 0.981 | 0 (11,001,814 B) |
| textreal.l6 stream | 1.119 [1.118..1.121] | 1.109 [1.104..1.115] | 0.991 | 0 (11,001,817 B) |
| text.l6 bulk | 1.207 [1.205..1.213] | 1.205 [1.201..1.212] | 0.998 | 0 |
| text.l6 stream | 1.114 [1.108..1.119] | 1.111 [1.107..1.117] | 0.997 | 0 |
| json.l6 bulk | 1.077 [1.067..1.078] | 1.075 [1.069..1.079] | 0.998 | 0 (5,033,697 B) |
| json.l6 stream | 0.943 [0.927..0.952] | 0.940 [0.937..0.942] | 0.997 | 0 (5,033,697 B) |

**Reading.** The mask saving is real but sized: 23.4 Ir/search is 3.4 percent of the level-9 parse body, and the stripe moves one of that term's four chunks to one, so the ceiling on `textreal.l9` is under 3 percent of the encode even before the second line. The wall says the second line costs more than the mask: `jsonreal.l9` pays 6.5 percent, `dll100.l9` 3.3 percent bulk and 3.0 mt8, and the census's named `textreal.l9` 1.9 percent, in the same direction as R124's instruction ledger on the same cells. The one cell the stripe buys is `textreal.l6` (1.9 percent bulk, 0.9 stream), where the mask's four chunks meet a smaller table and the covered fill is shorter; the synthetic `text` cells are flat because they are dominated by a different term, and `json.l6` is flat inside the two arms' overlap. The level-9 cells the number was aimed at do not move, and only level 6's prose cell pays. **Verdict: refused on the wall, operator record.** The form is byte-identical by construction and the corpus-wide `ratio` geo-mean is unchanged at +4.04 percent on both arms, so there is no ratio decision here; the wall trade is available as a per-level form only if a future round wants `textreal.l6`'s 1.9 percent at the cost of the level-9 cells' 1.9 to 6.5, which no cell set in this lane asks for. The reopen condition the level-6 record set — a search that reads a second line more cheaply than the mask arithmetic it deletes — is what this arm measures against and loses.

The form is `r146-rowtagstripe.patch` in `zstdx-targets/r146-rl/` beside its measured binary `zstdx-bench-stripe` and the base binary `zstdx-bench-base`, with `ab.sh`, `ab2.sh`, `ab3-base.log`, `ab3-stripe.log`, `ab-base.log`, `ab-stripe.log`, `ab2-base.log`, `ab2-stripe.log`, `ratio-base.log` and `ratio-stripe.log`. Corpus fingerprints (FNV-1a over the stored bytes, printed as the harness header's own fold): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`; the `ratio` corpus folds to `5707501d12bb9ec7`.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-rl/build cargo build --release -j 3 -p zstdx-bench` on the patched tree and on the base tree; `matrix --mode enc-st --full-ladder --level 9,6 --shape textreal,text,jsonreal --parallel 1 --budget-ms 200`, `matrix --mode enc-st --full-ladder --level 9 --file bench/big/dll100.raw --parallel 1 --budget-ms 200`, `matrix --mode enc-mt --mt-grid --full-ladder --level 9 --file bench/big/dll100.raw --mt-workers 8 --parallel 1 --budget-ms 200`, `matrix --mode enc-stream --no-mt --full-ladder --level 9,6 --shape textreal,text --parallel 1 --budget-ms 200` and `ratio --parallel 6 --mt-workers 2` per arm, in position-alternating order inside one exclusive hold; the byte gate is `dump <dir> --levels 9,6`, `dump <dir> --levels 9,6 --workers 4` and `dump <dir> --stream --levels 9,6`.

### The level-9 row's reach is not its candidate volume, and the trade is dominated (R146, l6reach)

The [level-9 search attribution](#the-level-9-row-searchs-delta-is-candidate-volume-and-its-per-candidate-price-is-flat-r146-l9search) priced the 81-instruction level-6-to-level-9 step as collection *volume* at a level-invariant per-candidate price and named the level's reach as the volume's source: level 6 is `row(19, 4, W21, 8, 1)` at a 2 MiB window, level 9's row twin is `row(21, 4, W26, 16, 2)` under `with_chain_reach` at `BALANCED_ROW_REACH` (16 MiB), so the same 16-slot row admits the wider in-window share. Reach moves bytes, so this pass translated the level-9 row to 4 MiB (`1 << 22`) and 8 MiB (`1 << 23`) and priced the trade against the shipped ladder instead of building it. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** The trade is refused: no cell buys wall from a reach cut on either single-threaded form, and the reach is not what the volume step measures.

**Method.** Two release builds of base `dd7cdb53`, `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-lr/build`, each a one-line edit of `BALANCED_ROW_REACH`, with the shipped binary unpatched; the patches are `zstdx-targets/r146-lr/reach-4m.patch` and `reach-8m.patch` beside `zstdx-bench-shipped`, `-reach4`, `-reach8` and the batch logs. Six batches in position-alternating order `shipped, 4, 8, 8, 4, shipped`, each in one exclusive `flock -x` hold under `timeout` (`matrix --parallel 1`, `--budget-ms 300` bulk, 200 stream, 150 MT):

```
zstdx-bench-$ARM matrix --mode enc-st --full-ladder --level 1,3,6,9,13,17,19 \
  --shape textreal,text,jsonreal --file bench/big/dll100.raw --parallel 1 --budget-ms 300
zstdx-bench-$ARM matrix --mode enc-stream --no-mt --full-ladder --level 1,3,6,9,13,17,19 \
  --shape textreal --parallel 1 --budget-ms 200
zstdx-bench-$ARM matrix --mode enc-mt --mt-grid --level 9 \
  --shape textreal --file bench/big/dll100.raw --mt-workers 8 --parallel 1 --budget-ms 150
```

The MT dominance test used the shipped binary's `--mode enc-mt --mt-grid --full-ladder --level 6,13` over the same two payloads. Only level 9's frame-continuous row resolves the twin (the level 3 and 6 controls are byte-identical on every arm), so the arm's whole write side is the level-9 cells. Corpus fingerprints (FNV-1a over the stored bytes, the `ratio` header's own fold): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

**The named cells, both rounds per arm.** The `text.l9` row is the narrow-head chain store and the arm cannot touch it; its 860, 866, 869, 863, 862 and 860 MiB/s readings bound the session's spread at byte-identical code (±1.5 percent). `text.l3` (8,379,687 B) and `textreal.l6` (11,001,814 B) are byte-identical across every arm.

<!-- prettier-ignore -->
| cell | reach | frame B | ratio | MiB/s | x |
|---|---:|---:|---:|---:|---:|
| textreal.l9 | 16 MiB (shipped) | 10,388,175 | 3.23 | 59, 61 | 1.255, 1.230 |
| textreal.l9 | 8 MiB | 10,417,022 | 3.22 | 61, 61 | 1.237, 1.241 |
| textreal.l9 | 4 MiB | 10,478,090 | 3.20 | 61, 61 | 1.233, 1.234 |
| textreal.l9.stream | 16 MiB (shipped) | 10,388,178 | - | 60, 61 | 1.091, 1.072 |
| textreal.l9.stream | 8 MiB | 10,417,025 | - | 61, 61 | 1.072, 1.075 |
| textreal.l9.stream | 4 MiB | 10,478,093 | - | 61, 61 | 1.083, 1.071 |
| jsonreal.l9 | 16 MiB (shipped) | 2,829,985 | 11.86 | 217, 220 | 1.021, 1.009 |
| jsonreal.l9 | 8 MiB | 2,937,642 | 11.42 | 216, 214 | 1.026, 1.023 |
| jsonreal.l9 | 4 MiB | 3,078,889 | 10.90 | 208, 207 | 1.067, 1.073 |
| dll100.l9 | 16 MiB (shipped) | 19,570,844 | 5.36 | 154, 156 | 0.950, 0.942 |
| dll100.l9 | 8 MiB | 19,653,909 | 5.34 | 156, 154 | 0.953, 0.959 |
| dll100.l9 | 4 MiB | 19,652,472 | 5.34 | 156, 155 | 0.949, 0.946 |
| textreal.balanced.mt8 | 16 MiB (shipped) | 10,442,320 | 3.21 | 197, 198 | 0.675, 0.664 |
| textreal.balanced.mt8 | 8 MiB | 10,465,820 | 3.21 | 198, 196 | 0.661, 0.648 |
| textreal.balanced.mt8 | 4 MiB | 10,510,620 | 3.19 | 209, 208 | 0.624, 0.622 |
| dll100.balanced.mt8 | all | 19,750,021 | 5.31 | 195 to 200 | 1.7 to 1.8 |
| text.l9 (control) | all | 642,448 | 52.23 | 860 to 869 | 0.862 to 0.886 |

`dll100.balanced.mt8` is arm-inert inside that flat band: its frame is byte-identical on all three arms, so the MT grid does not exercise the level-9 row twin's far reach on that class. `textreal.balanced.mt8` gains only at the 16-to-4 arm, with the 8 MiB arm flat at 197 against the stock 197.5; the same volume change buys nothing one rung up and the shape's single-threaded cells are flat, so the cell's 5.5 percent is a job-grid effect rather than the row search's candidate volume.

**The exchange rate.** Percentages are of the shipped frame.

<!-- prettier-ignore -->
| step | textreal | dll100 | jsonreal | wall bought (bulk-st) |
|---|---:|---:|---:|---:|
| 16 to 8 MiB | +0.278% | +0.424% | +3.80% | 0 MiB/s |
| 8 to 4 MiB | +0.586% | -0.007% | +4.81% | 0 MiB/s |
| 16 to 4 MiB | +0.866% | +0.417% | +8.80% | 0 MiB/s (jsonreal -4.5%) |

A reach halving costs 0.28 points of frame on prose and 0.42 on dll, the second halving 0.59 on prose and nothing on dll, and neither buys a measurable MiB/s on the bulk or stream single-threaded cells: prose reads 59 to 61 on all six batches and dll 154 to 156. The shape dependence is in the density cost only (prose 0.87 points for a fourfold cut, dll 0.42, jsonreal 8.80), not in the wall: no shape wins the trade on the single-threaded forms.

**Dominated at the shipped ladder's own point.** The log-linear interpolation between the two neighbouring shipped rungs, the test the prose-`Dense`-21 arm was refused by, reads:

<!-- prettier-ignore -->
| arm | arm ratio / MiB/s | shipped ladder at that ratio | verdict |
|---|---|---|---|
| textreal.l9 8 MiB | 3.22 / 61 | 61.5 (l6 3.05:1 at 93, l9 3.23:1 at 60) | dead even: no trade |
| textreal.l9 4 MiB | 3.20 / 61 | 64.5 | 5.4 percent slower at 0.87 percent sparser: dominated |
| jsonreal.l9 8 MiB | 11.42 / 215 | 230.3 (l6 10.02:1 at 272.5, l9 11.86:1 at 218.5) | 6.6 percent slower: dominated |
| jsonreal.l9 4 MiB | 10.90 / 207.5 | 245.2 | 15 percent slower: dominated |
| dll100.l9 8 and 4 MiB | 5.34 / 155 | 155.0 (l6 3.70:1 at 157, l9 5.36:1 at 155) | parity speed at 0.42 percent sparser than shipped l9: dominated by l9 itself |
| textreal.l9.mt8 4 MiB | 3.19 / 208.5 | 221.7 (l6 3.03:1 at 559, l9 3.21:1 at 197.5, bulk-MT) | 6.0 percent slower: dominated |

The dll cell is the sharpest refusal: the shipped l9 at 5.36:1 and 155 MiB/s dominates the 5.34:1 arm at the same speed outright, and the rung below it, dll100.l6 at 3.70:1, reads 157 MiB/s bulk-st and 825 MiB/s at mt8, so the cell has nothing to sell above its own reach.

**The census says the reach is not what the volume step measures.** `prof enc 9 1` with `--features scan_census` on the full 32 MiB `textreal` and 100 MiB `dll100` payloads, shipped against the 4 MiB arm:

<!-- prettier-ignore -->
| cell | searches shipped / 4 MiB | cands/search shipped / 4 MiB | gates/search shipped / 4 MiB |
|---|---:|---:|---:|
| textreal.l9 | 11,009,095 / 11,151,020 | 10.05 / 9.84 | 1.367 / 1.342 |
| dll100.l9 | 17,867,456 / 17,908,107 | 3.68 / 3.59 | 0.778 / 0.765 |

A fourfold reach cut removes two percent of the collection, so the far domain is not where the candidates come from: a row slot holds its hash tag's newest position, and the stream rewrites every slot within a few hundred KiB, so the distance filter almost never fires. The 2.06x level-6-to-level-9 volume step is therefore not the 2 MiB against 16 MiB in-window share, which this arm would have had to move and does not; the two twins differ by their hash width (`hash_log` 19 against 21, the slot churn per row), their `search_depth` (8 against 16) and the row's LDM arming, and which of those carries the step is a row-layout question this pass does not settle. The reach is closed as a volume lever.

**Verdict.** Refused, in the prose key's terms: every named cell is either dead even (textreal at 8 MiB, whose 3.22:1 at 61 MiB/s the shipped ladder already reaches within its own spread) or dominated by the ladder's own cheaper point at the arm's ratio (textreal at 4 MiB, jsonreal at both, textreal's bulk-MT gain, and dll by its own l9 rung), so the arms move neither the curve's endpoint nor its knee. The reach was the wrong name for the volume step: the collection is reach-insensitive at the row's own slot staleness, which is why cutting it fourfold costs 0.87 points of prose frame and buys zero wall. The two named cells differ in their density cost, not in the direction of the trade, and the one wall gain on the table is the MT job grid's shared-strip overlap rather than the row search.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-lr/build cargo build --release -j 3 -p zstdx-bench` on the shipped tree, `zstdx-bench-shipped matrix --mode enc-st --full-ladder --level 1,3,6,9,13,17,19 --shape textreal,text,jsonreal --file bench/big/dll100.raw --parallel 1 --budget-ms 300` and the stream and MT commands above; the arms are the same build with `BALANCED_ROW_REACH` patched by `zstdx-targets/r146-lr/reach-{4,8}m.patch`, and the census is the same tree with `--features scan_census`, `zstdx-bench prof enc 9 1 bench/corpus/textreal.raw`.

### The far sort's candidate-age cap, swept (R146, sortwidth)

The [job tree's far compare bucket](#the-job-trees-far-compare-bucket-r146) priced the batch sort's candidate-age cap, and the operator accepted its 2 MiB point, the round's largest single win. That landing measured one value of a dial whose price had only been sampled at three points. This pass sweeps the cap at 4 KiB, 1, 2 (shipped), 4 and 8 MiB. The two lattice-adjacent points are the tree's own class reaches rather than arbitrary bytes: `BtDomain` sets `bt_log = log2(chain_reach)` at `Near` 12 (4 KiB), `Dense` 22 (4 MiB) and `Far` 23 (8 MiB), so 4 KiB is the Near class's own reach (no class can bind a lower cap), 4 MiB is the Dense ring's reach (the landed 2 MiB stops one ring doubling inside it), and 8 MiB is the Far reach, where the cap is a no-op on every class and the arm is the pre-cap control. Nothing lands; the shipped constant stays 2 MiB and the operator owns a different point. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** A wall multiple is the 8 MiB arm's `x` over the arm's `x` in the same session, so 1.48 means the 4 KiB cap reads 1.48x faster.

**Method.** One release build of the base tree with a throwaway `ZSTDX_BT_SORT_CAP` latch (read once into a `OnceLock`, defaulting to the shipped `SORT_AGE_CAP`), so all five arms are one binary with the variable set per process; the patch is `zstdx-targets/r146-sw/r146-sortwidth-latch.patch` beside the measured binary `zstdx-bench-latch`. Each arm ran its whole cell set in one process inside an exclusive `flock -x` hold, ascending cap order in session 1 and descending in session 2, `--parallel 1 --budget-ms 100`; the shipped ladder's reference is the same binary at 2 MiB, `--full-ladder --level 1,3,6,9,13,17,19 --budget-ms 200`. The cells are the ones the 2 MiB landing named plus the two it did not move: `dll100.best` bulk-st, bulk-mt8 and bulk-mt16, `dll100.l14` and `l15`, `textreal.best` bulk and stream plus `l14` and `l15`, `jsonreal.best`, `text.best` bulk and stream, `json.best` bulk, stream, mt8 and mt16. The latch build validates on the byte axis against the landed record: its 2 MiB arm reproduces the recorded frames exactly (19,577,206 `dll100.best`, 19,565,947 at mt8, 10,066,586 and 10,066,589 `textreal.best`, 2,876,056 `jsonreal.best`, 620,701 and 620,704 `text.best`, 4,635,395 `json.best`, 4,635,401 at mt) at the recorded +0.058, +0.348, +0.380 and +0.032 percent size costs, and its 4 and 8 MiB arms are byte-identical on every `Dense` and `Near` cell (19,565,854 / 10,031,681 / 10,031,684 / 620,501 / 620,504 / 4,635,395), so the latch's own cost is below the cells' spread and the arm axis is the cap alone. Corpus fingerprints (FNV-1a over the stored bytes): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

**The frontier: frame bytes / our ratio / MiB/s / `x`, one column per cap.**

<!-- prettier-ignore -->
| cell | 4 KiB | 1 MiB | 2 MiB (shipped) | 4 MiB | 8 MiB (pre-cap) |
|---|---:|---:|---:|---:|---:|
| dll100.best | 19,941,136 / 5.258 / 52 / x0.733 | 19,608,077 / 5.348 / 39 / x0.989 | 19,577,206 / 5.356 / 37 / x1.058 | 19,565,854 / 5.359 / 36 / x1.081 | 19,565,854 / 5.359 / 35 / x1.087 |
| dll100.l14 | 19,928,126 / 5.262 / 45 / x0.684 | 19,563,748 / 5.360 / 32 / x0.951 | 19,523,903 / 5.371 / 31 / x1.001 | 19,509,291 / 5.375 / 29 / x1.046 | 19,509,291 / 5.375 / 29 / x1.061 |
| dll100.l15 | 19,926,473 / 5.262 / 43 / x0.531 | 19,550,367 / 5.363 / 30 / x0.750 | 19,507,115 / 5.375 / 28 / x0.806 | 19,490,771 / 5.380 / 26 / x0.860 | 19,490,771 / 5.380 / 26 / x0.869 |
| textreal.best | 10,767,508 / 3.116 / 26 / x0.570 | 10,159,611 / 3.303 / 15 / x1.007 | 10,066,586 / 3.333 / 13 / x1.142 | 10,031,681 / 3.345 / 12 / x1.281 | 10,031,681 / 3.345 / 12 / x1.280 |
| textreal.best.stream | 10,767,511 / 3.116 / 26 / x0.554 | 10,159,614 / 3.303 / 15 / x0.942 | 10,066,589 / 3.333 / 14 / x1.045 | 10,031,684 / 3.345 / 11 / x1.238 | 10,031,684 / 3.345 / 12 / x1.183 |
| textreal.l14 | 10,760,455 / 3.118 / 23 / x0.541 | 10,122,817 / 3.315 / 13 / x0.926 | 10,009,280 / 3.352 / 11 / x1.115 | 9,962,693 / 3.368 / 9 / x1.317 | 9,962,693 / 3.368 / 9 / x1.316 |
| textreal.l15 | 10,760,332 / 3.118 / 23 / x0.353 | 10,117,406 / 3.317 / 13 / x0.629 | 9,999,699 / 3.356 / 11 / x0.765 | 9,950,553 / 3.372 / 9 / x0.911 | 9,950,553 / 3.372 / 9 / x0.909 |
| jsonreal.best | 3,058,208 / 10.972 / 75 / x0.605 | 2,885,602 / 11.628 / 49 / x0.921 | 2,876,056 / 11.667 / 48 / x0.928 | 2,868,245 / 11.699 / 47 / x0.958 | 2,865,174 / 11.711 / 46 / x1.009 |
| text.best | 662,598 / 50.641 / 258 / x0.818 | 621,982 / 53.948 / 183 / x1.147 | 620,701 / 54.059 / 186 / x1.119 | 620,501 / 54.076 / 184 / x1.177 | 620,501 / 54.076 / 181 / x1.171 |
| text.best.stream | 662,601 / 50.640 / 255 / x0.812 | 621,985 / 53.947 / 185 / x1.126 | 620,704 / 54.059 / 188 / x1.131 | 620,504 / 54.076 / 182 / x1.160 | 620,504 / 54.076 / 179 / x1.160 |
| json.best | 4,635,395 / 7.239 / 80 / x0.431 | 4,635,395 / 7.239 / 80 / x0.452 | 4,635,395 / 7.239 / 81 / x0.440 | 4,635,395 / 7.239 / 80 / x0.447 | 4,635,395 / 7.239 / 80 / x0.447 |
| json.best.stream | 4,635,395 / 7.239 / 77 / x0.450 | 4,635,395 / 7.239 / 79 / x0.416 | 4,635,395 / 7.239 / 80 / x0.434 | 4,635,395 / 7.239 / 80 / x0.432 | 4,635,395 / 7.239 / 80 / x0.435 |

The job grid, where the cap's tail is the largest:

<!-- prettier-ignore -->
| cell | 4 KiB | 1 MiB | 2 MiB (shipped) | 4 MiB | 8 MiB (pre-cap) |
|---|---:|---:|---:|---:|---:|
| dll100.best.mt8 | 19,935,106 / 5.260 / 97 / x0.847 | 19,599,904 / 5.350 / 75 / x1.097 | 19,565,947 / 5.359 / 71 / x1.187 | 19,554,295 / 5.362 / 53 / x1.574 | 19,554,295 / 5.362 / 53 / x1.567 |
| dll100.best.mt16 | 19,935,106 / 5.260 / 96 / x0.867 | 19,599,904 / 5.350 / 73 / x1.141 | 19,565,947 / 5.359 / 72 / x1.178 | 19,554,295 / 5.362 / 53 / x1.594 | 19,554,295 / 5.362 / 53 / x1.579 |
| json.best.mt8 | 4,635,401 / 7.239 / 79 / x0.664 | 4,635,401 / 7.239 / 78 / x0.642 | 4,635,401 / 7.239 / 80 / x0.652 | 4,635,401 / 7.239 / 78 / x0.649 | 4,635,401 / 7.239 / 79 / x0.638 |
| json.best.mt16 | 4,635,401 / 7.239 / 78 / x0.672 | 4,635,401 / 7.239 / 78 / x0.657 | 4,635,401 / 7.239 / 77 / x0.656 | 4,635,401 / 7.239 / 78 / x0.675 | 4,635,401 / 7.239 / 78 / x0.657 |

**The cap's own exchange rate, against the uncapped arm.** Frame cost / wall multiple:

<!-- prettier-ignore -->
| cell | 4 KiB | 1 MiB | 2 MiB |
|---|---:|---:|---:|
| dll100.best | +1.92% / 1.48x | +0.22% / 1.10x | +0.06% / 1.03x |
| dll100.best.mt8 | +1.95% / 1.85x | +0.23% / 1.43x | +0.06% / 1.32x |
| dll100.best.mt16 | +1.95% / 1.82x | +0.23% / 1.38x | +0.06% / 1.34x |
| dll100.l14 | +2.15% / 1.55x | +0.28% / 1.12x | +0.07% / 1.06x |
| dll100.l15 | +2.24% / 1.64x | +0.31% / 1.16x | +0.08% / 1.08x |
| textreal.best | +7.34% / 2.25x | +1.28% / 1.27x | +0.35% / 1.12x |
| textreal.best.stream | +7.34% / 2.14x | +1.28% / 1.26x | +0.35% / 1.13x |
| textreal.l14 | +8.01% / 2.43x | +1.61% / 1.42x | +0.47% / 1.18x |
| textreal.l15 | +8.14% / 2.58x | +1.68% / 1.45x | +0.49% / 1.19x |
| jsonreal.best | +6.74% / 1.67x | +0.71% / 1.10x | +0.38% / 1.09x |
| text.best | +6.78% / 1.43x | +0.24% / 1.02x | +0.03% / 1.05x |
| text.best.stream | +6.78% / 1.43x | +0.24% / 1.03x | +0.03% / 1.03x |
| json.best | +0.00% / 1.04x | +0.00% / 0.99x | +0.00% / 1.02x |

**The cap is a monotone frontier of its own, and it is convex.** Every step down is sparser and faster on every cell the cap binds, so no arm is dominated by another arm except `text.best`'s 1 MiB point, which reads 0.2 percent sparser and 1.6 percent slower than the shipped 2 MiB arm, inside that cell's spread. The rate is cheap to 1 MiB and steep at 4 KiB: on `dll100` the 1 MiB arm costs 0.22 to 0.31 points of frame for 1.10 to 1.16x and the 4 KiB arm 1.92 to 2.24 points for 1.48 to 1.85x; on `textreal` 1.28 to 1.68 points for 1.26 to 1.45x and 7.34 to 8.14 points for 2.14 to 2.58x; on `jsonreal` 0.71 points for 1.10x and 6.74 points for 1.67x; on `text` 0.24 points for 1.02x and 6.78 points for 1.43x. The shipped 2 MiB therefore sits mid-segment: its 1.09 to 1.34x of wall costs 0.06 to 0.49 points, and the next doubling down buys about twice the wall for about four times the frame. The per-point rate falls from 6.2x per point at 1 MiB to 0.95x at 4 KiB on `dll100`'s job grid, and from 0.21x to 0.31x on `textreal`, so the operator's dial is a frame budget: 1 MiB is the density-efficient point, 4 KiB the wall-max, and only the `dll100` job grid gives the 4 KiB arm more than 1.85x.

**Repeat, and the stream-side reference.** Session 2 re-ran the same five arms in the opposite order (8 MiB to 4 KiB), and every frame is byte-identical across the two sessions at every cap: zero size differences over the 16 named cells times five caps, so the byte axis is deterministic and the sessions differ in wall alone. The wall multiple against the uncapped arm in session 1 / session 2:

<!-- prettier-ignore -->
| cell | 4 KiB | 1 MiB | 2 MiB |
|---|---:|---:|---:|
| dll100.best | 1.48x / 1.53x | 1.10x / 1.12x | 1.03x / 1.08x |
| dll100.best.mt8 | 1.85x / 1.93x | 1.43x / 1.41x | 1.32x / 1.35x |
| dll100.best.mt16 | 1.82x / 1.83x | 1.38x / 1.40x | 1.34x / 1.33x |
| dll100.l14 | 1.55x / 1.52x | 1.12x / 1.11x | 1.06x / 1.05x |
| dll100.l15 | 1.64x / 1.64x | 1.16x / 1.14x | 1.08x / 1.07x |
| textreal.best | 2.25x / 2.27x | 1.27x / 1.26x | 1.12x / 1.10x |
| textreal.best.stream | 2.14x / 2.18x | 1.26x / 1.30x | 1.13x / 1.12x |
| textreal.l14 | 2.43x / 2.50x | 1.42x / 1.36x | 1.18x / 1.19x |
| textreal.l15 | 2.58x / 2.65x | 1.45x / 1.42x | 1.19x / 1.22x |
| jsonreal.best | 1.67x / 1.59x | 1.10x / 1.13x | 1.09x / 1.08x |
| text.best | 1.43x / 1.40x | 1.02x / 1.02x | 1.05x / 0.99x |
| text.best.stream | 1.43x / 1.22x | 1.03x / 1.06x | 1.03x / 1.06x |
| json.best | 1.04x / 1.00x | 0.99x / 0.99x | 1.02x / 0.97x |
| json.best.mt8 | 0.96x / 0.96x | 0.99x / 0.99x | 0.98x / 0.99x |
| json.best.mt16 | 0.98x / 1.02x | 1.00x / 1.03x | 1.00x / 1.01x |

The two sessions agree within 4 percent on every cell except `text.best.stream`'s 4 KiB arm (1.43x and 1.22x), whose `x` swing is the widest of the set. The stream-side ladder, measured in session 2 at levels 9, 13 and 17, reads the same rungs as the bulk ladder (textreal 3.23 / 61, 3.33 / 13, 3.57 / 6; text 52.23 / 735, 54.06 / 149, 58.28 / 116; json 7.20 / 159, 7.24 / 76, 7.48 / 8), so the stream cells' domination reads the same as their bulk twins'.

**Dominated-or-not.** The reference is the shipped ladder's own ratio-speed curve on the same payload (the 2 MiB arm, below), read at each arm's own ratio. A rung at or within 0.5 percent of the arm's density is the same point (the ladder's own l9 and l13 rungs are 0.03 percent apart on `dll100`); an entry marked `*` is a larger concession than that, i.e. the arm is a sparser point being beaten anyway. Entry = the rung's level, the rung's ratio over the arm's in percent, the rung's MiB/s, and the rung's speed over the arm's.

<!-- prettier-ignore -->
| payload | l1 | l3 | l6 | l9 | l13 | l17 | l19 |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal | 2.47 / 293 | 2.82 / 243 | 3.05 / 94 | 3.23 / 60 | 3.33 / 13 | 3.57 / 6 | 3.68 / 4 |
| text | 3.60 / 338 | 4.00 / 332 | 4.50 / 117 | 52.23 / 851 | 54.06 / 184 | 58.28 / 120 | 59.23 / 73 |
| jsonreal | 7.94 / 915 | 9.11 / 743 | 10.02 / 277 | 11.86 / 221 | 11.67 / 49 | 12.16 / 16 | 12.75 / 9 |
| json | 6.41 / 676 | 5.30 / 443 | 6.67 / 172 | 7.20 / 154 | 7.24 / 80 | 7.48 / 8 | 7.42 / 3 |
| dll100 | 4.36 / 574 | 4.98 / 439 | 3.70 / 161 | 5.36 / 156 | 5.36 / 38 | 6.03 / 16 | 6.32 / 9 |

<!-- prettier-ignore -->
| cell | 4 KiB | 1 MiB | 2 MiB | 4 MiB | 8 MiB |
|---|---:|---:|---:|---:|---:|
| dll100.best | l9 +1.89%* 156 3.00x | l9 +0.19% 156 4.00x | l9 +0.03% 156 4.22x | l9 -0.03% 156 4.33x | l9 -0.03% 156 4.46x |
| dll100.best.mt8 | l9 +1.86%* 156 1.61x | l9 +0.15% 156 2.08x | l9 -0.03% 156 2.20x | l9 -0.08% 156 2.94x | l9 -0.08% 156 2.94x |
| dll100.best.mt16 | l9 +1.86%* 156 1.62x | l9 +0.15% 156 2.14x | l9 -0.03% 156 2.17x | l9 -0.08% 156 2.94x | l9 -0.08% 156 2.94x |
| dll100.l14 | l9 +1.83%* 156 3.47x | l9 -0.04% 156 4.88x | l9 -0.24% 156 5.03x | l9 -0.31% 156 5.38x | l9 -0.31% 156 5.38x |
| dll100.l15 | l9 +1.82%* 156 3.63x | l9 -0.10% 156 5.20x | l9 -0.33% 156 5.57x | l9 -0.41% 156 6.00x | l9 -0.41% 156 6.00x |
| textreal.best | l9 +3.65%* 60 2.31x | l13 +0.92%* 13 0.87x | l13 +0.00% 13 1.00x | l13 -0.35% 13 1.08x | l13 -0.35% 13 1.08x |
| textreal.best.stream | l9 +3.65%* 60 2.31x | l13 +0.92%* 13 0.87x | l13 +0.00% 13 0.93x | l13 -0.35% 13 1.18x | l13 -0.35% 13 1.08x |
| textreal.l14 | l9 +3.58%* 60 2.61x | l13 +0.56%* 13 1.00x | l17 +6.36%* 6 0.55x | l17 +5.87%* 6 0.67x | l17 +5.87%* 6 0.67x |
| textreal.l15 | l9 +3.58%* 60 2.61x | l13 +0.50%* 13 1.00x | l17 +6.26%* 6 0.55x | l17 +5.74%* 6 0.67x | l17 +5.74%* 6 0.67x |
| jsonreal.best | l9 +8.06%* 221 2.95x | l9 +1.97%* 221 4.51x | l9 +1.63%* 221 4.60x | l9 +1.35%* 221 4.70x | l9 +1.24%* 221 4.80x |
| text.best | l9 +3.14%* 851 3.30x | l13 +0.21% 184 1.01x | l13 +0.00% 184 0.99x | l13 -0.03% 184 1.00x | l13 -0.03% 184 1.02x |
| text.best.stream | l9 +3.14%* 851 3.34x | l13 +0.21% 184 0.99x | l13 +0.00% 184 0.98x | l13 -0.03% 184 1.01x | l13 -0.03% 184 1.03x |
| json.best | l13 +0.00% 80 1.00x | l13 +0.00% 80 1.00x | l13 +0.00% 80 0.99x | l13 +0.00% 80 1.00x | l13 +0.00% 80 1.00x |
| json.best.mt8 | l13 +0.00% 80 1.01x | l13 +0.00% 80 1.03x | l13 +0.00% 80 1.00x | l13 +0.00% 80 1.03x | l13 +0.00% 80 1.01x |
| json.best.mt16 | l13 +0.00% 80 1.03x | l13 +0.00% 80 1.03x | l13 +0.00% 80 1.04x | l13 +0.00% 80 1.03x | l13 +0.00% 80 1.03x |

**No cap in the sweep reaches the ladder's frontier, and the shipped row is the one near it.** On `dll100` the ladder's own l9 rung sits at the same density (5.36, within 0.19 points of every arm from 1 MiB up) at 156 MiB/s, 4.2x the shipped Best cell and 2.2x its mt8 twin, so every cap value is dominated by a cheaper rung of its own payload's ladder at essentially zero density; the 4 KiB arm is the sparser point and still 3.0x and 1.6x behind. On `jsonreal` the l9 rung is 1.2 to 2.0 points denser at 221 MiB/s, 4.6 to 4.8x the armed cells, and the l13 rung is 0.3 to 0.4 points denser at 49; the cap moved the Best cell from 46 (8 MiB arm, 0.7x above the l13 rung's density) to 49 at the 1 MiB arm, i.e. the cap recovered the rung but never the ladder. On `textreal` the l13 rung is 13 MiB/s at 3.33: the 2 MiB arm ties it exactly, the 1 MiB arm reads 15 at a 0.9-point concession (the only arm that is sparser than a shipped rung and faster than it), the 4 KiB arm reads 26 at a 3.65-point concession to l9's 60, and the ladder's own interpolation between l9 (3.23 at 60) and l13 (3.33 at 13) already reaches 20 MiB/s at the 1 MiB arm's ratio, so even that point is inside the hull. On `text` the cap binds only below 4 MiB: the l13 rung is 184 at 53.9 to 54.1, the arms read 183 to 186 at 1 to 8 MiB and 258 at 50.64, and l9's 851 at 3.1 points denser dominates all five. On `json` the cap never binds: every arm is byte-identical at 4,635,395 (4,635,401 at mt) and reads x0.431 to 0.452 bulk, x0.416 to 0.450 stream and x0.638 to 0.675 in the job grid, a ±2.5 percent spread with no size signal, so the landed +2.3 percent reading at 2 MiB was the descent prologue's `min` plus noise and no cap value reaches the `Near` 4 KiB class. `text.best`'s landed +0.9 percent is the same story: 183, 186 and 184 MiB/s at 621,982, 620,701 and 620,501 B, inside the cell's spread, and only the 4 KiB arm moves it (662,598 B for 1.43x). Levels 14 and 15 mirror Best with a larger relative cut (textreal 1.68 points for 1.45x, `dll100.l15` 0.41 points for 1.13x) and the same domination: `dll100`'s l15 reads 6.0x the l9 rung, and `textreal`'s l14 sits between the l13 rung (1.0 percent denser at 13 MiB/s) and l17 (5.9 percent sparser at 6).

**Verdict: the cap is a within-row dial, not a ladder-frontier mover.** The sweep prices the whole axis on the cells that matter: 1 MiB is the density-efficient point (0.2 to 1.7 points of frame for 1.10 to 1.45x, and `dll100`'s job grid buys 1.43x for 0.23 points), 2 MiB is the shipped point and sits on the convex segment, 4 MiB and 8 MiB are the uncapped row (byte-identical on `Dense`, and the 4 MiB arm bites only `jsonreal`'s far class by 0.11 points), and 4 KiB is a wall-max that costs 1.9 to 8.1 points of frame for 1.43x to 2.58x. No arm becomes a frontier point: at every measured density the shipped ladder's l9, l13 and l17 rungs reach the same density faster, so the operator's decision is the frame budget the Best row may spend, and keeping 2 MiB is not a frontier loss. Reopen condition unchanged from the landing: a tree order that skips the far compares without a cap. The measurements that would sharpen this axis are the cap's interior between 1 MiB and 2 MiB (a 1.5 MiB point) and in the job grid at mt4, neither of which is measured here.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r146-sw/build cargo build --release -j 3 -p zstdx-bench` on the latched tree, then per arm `env ZSTDX_BT_SORT_CAP=<4096|1048576|2097152|4194304|8388608> zstdx-bench matrix --mode enc-st --level best --shape json,jsonreal,text,textreal --file bench/big/dll100.raw --parallel 1 --budget-ms 100`, `matrix --mode enc-st --full-ladder --level 14,15 --shape textreal --file bench/big/dll100.raw --parallel 1 --budget-ms 100`, `matrix --mode enc-stream --no-mt --level best --shape textreal,text,json --parallel 1 --budget-ms 100`, and `matrix --mode enc-mt --mt-grid --level best --shape json --file bench/big/dll100.raw --mt-workers <8|16> --parallel 1 --budget-ms 100`; the ladder reference is the same binary at 2 MiB with `matrix --mode enc-st --full-ladder --level 1,3,6,9,13,17,19 --shape textreal,text,jsonreal,json --file bench/big/dll100.raw --parallel 1 --budget-ms 200`, and session 2 adds `matrix --mode enc-stream --no-mt --full-ladder --level 9,13,17 --shape textreal,text,json --parallel 1 --budget-ms 100`. Drivers `zstdx-targets/r146-sw/run-sw.sh` and `run-sw2.sh`, logs `session-s1.log` and `session-s2.log`, frontier reduction `frontier.py`. The arms move frame bytes, so the sweep's gate is the matrix's per-cell roundtrip (both decoders re-produce the raw input before timing); landing any cap other than 2 MiB still owes the full-ladder `dump` decode proof the 2 MiB landing ran.

### The seam-parallel encode, priced (R147)

The [ladder census](#the-r146-encode-speed-census) leaves `textreal.l13`, `textreal.l9` and `dll100.l9` as the wall's worst cells, and the single-threaded encoder is strictly serial over the whole input like the reference's. This pass prices the structural alternative: cut the input into N equal segments, let N workers encode them concurrently in one process, and let each segment start with a copy of the preceding `W` bytes as a warm window so matches reach across the seam. The output stays one regular frame, so the size delta is the seams' own cost and the wall is the seams' own speed. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** Nothing lands: the record and the decision are the lane's output.

**Method.** A `seam` bench subcommand runs the serial arm (one frame, one thread) and the seam arm (equal segments through the shipped overlap-job machinery with a forced grid) interleaved round by round with the order alternating, and a hidden geometry override (`set_mt_seam_for_tests`, `0` = the shipped schedule) forces the job size and the warm window. Only `W` = 4 MiB and `N` = 2 and 8 were measured: the machine-level exclusive lock was held by three other lanes' timed batches back to back, so coverage was cut to the cells that decide the trade; the `W` sweep at 1, 16 and 64 MiB and `N` = 4 are unmeasured here. Size cells are one deterministic pass, wall cells are two to three rounds, so no cell carries a confidence interval and none is quoted. One `flock -x` hold: `zstdx-bench seam --file <payload> --level <L> --segments 1,2,8 --warm-mib 4 --shipped --rounds 2..3`, plus `seam --segments 1 --level 1,3,6` for the ladder points and `matrix --mode enc-st --level <L> --parallel 1 --budget-ms 100` for `x`. Corpus fingerprints (FNV-1a over the stored bytes, the harness header's own fold): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

**The seam's size cost is small on the text rows and large on the dll row.** Frame bytes, delta to the serial frame, and MiB/s for the arm (`seam`) against the shipped grid at the same worker count (`shipped`):

<!-- prettier-ignore -->
| cell | serial B | serial MiB/s | x | W MiB | N | seam Δ% | seam MiB/s | scale | shipped Δ% | shipped MiB/s | shipped scale |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal.l13 | 10,066,590 | 13.4 | 1.116 | 4 | 2 | +0.072 | 17.7 | 1.32 | +0.072 | 17.6 | 1.31 |
| textreal.l13 | 10,066,590 | 13.4 | 1.116 | 4 | 8 | +0.513 | 33.9 | 2.52 | +0.072 | 17.4 | 1.30 |
| textreal.l9 | 10,388,179 | 60.9 | 1.222 | 4 | 2 | +0.223 | 115.1 | 1.89 | +0.275 | 103.7 | 1.70 |
| textreal.l9 | 10,388,179 | 60.9 | 1.222 | 4 | 8 | +0.968 | 250.0 | 4.11 | +0.521 | 204.8 | 3.37 |
| text.l9 | 642,452 | 869.3 | 0.893 | 4 | 2 | +0.001 | 785.6 | 0.90 | +0.002 | 725.6 | 0.83 |
| text.l9 | 642,452 | 869.3 | 0.893 | 4 | 8 | +0.004 | 678.3 | 0.78 | +0.004 | 633.7 | 0.73 |
| jsonreal.l9 | 2,829,989 | 226.1 | 1.008 | 4 | 2 | +1.861 | 377.0 | 1.67 | +0.470 | 312.0 | 1.38 |
| jsonreal.l9 | 2,829,989 | 226.1 | 1.008 | 4 | 8 | +6.518 | 713.2 | 3.15 | +0.847 | 485.4 | 2.15 |
| json.fastest | 5,232,225 | 688.1 | 1.229 | 4 | 2 | +0.032 | 1249.1 | 1.82 | +0.093 | 1282.7 | 1.86 |
| json.fastest | 5,232,225 | 688.1 | 1.229 | 4 | 8 | +0.211 | 2995.4 | 4.35 | +0.461 | 4074.4 | 5.92 |
| dll100.l9 | 19,570,848 | 152.5 | 0.949 | 4 | 2 | +7.731 | 130.0 | 0.85 | +0.916 | 137.7 | 0.90 |
| dll100.l9 | 19,570,848 | 152.5 | 0.949 | 4 | 8 | +13.079 | 196.5 | 1.29 | +0.916 | 193.9 | 1.27 |
| dll100.l6 | 28,324,154 | 158.2 | 1.119 | 4 | 2 | +0.004 | 239.6 | 1.52 | +0.024 | 281.4 | 1.78 |
| dll100.l6 | 28,324,154 | 158.2 | 1.119 | 4 | 8 | -0.006 | 791.3 | 5.00 | +0.018 | 824.7 | 5.21 |

**1. The seam cost splits by row, and the split is the row's history domain.** The chain and row rows lose only the two block-boundary rules (below), 0.001 to 0.97 percent, and keep 0.78 to 5.0x on 8 segments. `jsonreal.l9` pays 1.86 to 6.52 percent because its `[4, 16)` MiB reach band sits outside a 4 MiB warm window. `dll100.l9` pays 7.73 to 13.08 percent *and is slower than serial* (0.85 to 1.29x), because the 4 MiB window stands the deep-LDM job class down: that class is what makes the dll row both dense and fast (the shipped grid keeps it and reads +0.92 percent at 1.27x), so the dll row's seam must be the row window, not a 4 MiB copy. `dll100.l6` and `text.l9` are flat or negative, and `text.l9` is flat only because its frame is 642 KB and the seam's per-job cost is a third of the encode.

**2. Effective scaling is 0.8 to 5.0x on 8 segments, and the seg count is what moves it.** `textreal.l13` reads 2.52x and `textreal.l9` 4.11x, not 8x: the 32 MiB prose payload is 8 segments of 4 MiB and the deep rows' compare volume saturates the memory side before the cores do, while `dll100.l6` reaches 5.00x on 100 MB. The Best row's *shipped* grid is the one that cannot scale: `btlazy_job_size` pins 16 MiB jobs, so a 32 MiB prose frame is two jobs whatever the worker count and the shipped arm reads the identical frame (10,073,852 B) at 17.4 to 17.6 MiB/s for `N` = 2 and 8. The equal grid buys that cell 33.9 MiB/s for +0.44 points of size, which is 1.95x the shipped arm's wall.

**3. The block-boundary rules are cheap and the one-frame form is legal.** Concatenating independently encoded block streams into one frame is legal in our format only under the two zstdmt rules, both of which cost: every segment starts from reset entropy tables so its first block is fully self-describing (no Repeat or Treeless across a seam), and every segment but the first gates repcode references until three literal-offset sequences have rewritten the history, because the decoder's repeat offsets at the seam are not the segment's. The shipped-grid column is that cost with the level's classes intact: 0.002 to 0.92 percent, worst at `dll100.l9`, and the sibling-frame form is not needed. Were the segments emitted as N sibling frames in one stream (legal, our decoders take multi-frame input), each would add a 10-byte header plus a 4-byte checksum trailer, i.e. 14 B per seam, and a warm copy would have to travel beside the frame as raw-content dictionary history, so the decoder would need the source windows; the one-frame form pays 0.002 to 0.92 percent instead and is self-contained.

**4. The ladder-wide test.** Serial points on the same payloads and session, ratio = raw bytes over frame bytes:

<!-- prettier-ignore -->
| payload | l1 | l3 | l6 | l9 | l13 |
|---|---|---|---|---|---|
| textreal MiB/s / ratio | 298.8 / 2.474 | 247.2 / 2.821 | 93.0 / 3.050 | 60.9 / 3.230 | 13.4 / 3.333 |
| dll100 MiB/s / ratio | 577.4 / 4.357 | 440.8 / 4.982 | 158.2 / 3.702 | 152.5 / 5.358 | 35 / 5.36 |
| json MiB/s / ratio | 688.1 / 6.413 | 464.2 / 5.296 | 172.9 / 6.666 | 148 / 7.20 | 78 / 7.24 |

`dll100.l13` and `json.l9/l13` are the [census's](#the-r146-encode-speed-census) recorded points (those levels were not re-run here), and both ladders invert: `dll100` l3 is denser than l6, `json` l1 denser than l3.

At its own wall the seam arm is ahead of the ladder on both prose cells. `textreal.l13` at 33.9 MiB/s carries 3.316 against the ladder's log-linear 3.270 between l9 and l13, **+1.4 percent denser at equal wall**. `textreal.l9` at 250.0 MiB/s carries 3.199 against 2.801 between l3 and l1, **+14.2 percent denser at equal wall**: the arm has moved past the wall where the ladder is still paying 2.6x for the l3 to l6 step. `json.fastest` at 2995.4 MiB/s carries 6.398 with no ladder point at that wall at all (the serial ladder tops out at 688.1), so it extends the frontier at 0.23 points of size. `dll100.l9` is **dominated**: at the arm's 196.5 MiB/s the serial l3 point carries 4.982 at 440.8 MiB/s and the serial l9 point 5.358 at 152.5 MiB/s, both denser, one also faster.

**Verdict.** The seam-parallel arm is dominated-free on the two prose cells that own the census's deficit and on the `json.fastest` control, and dominated on `dll100.l9` at a 4 MiB seam. It is not a new codec: the equal-segment grid is the shipped overlap-job machinery with `btlazy_job_size`'s 16 MiB pin removed, so the landing this record points to is a *grid* change (worker-derived equal Best jobs, 1.95x wall for +0.44 points on a 32 MiB prose frame), not a seam encoder. The operator owns that decision: `dll100.l9`'s dominated reading says the grid change must keep the row's deep-LDM window on the dll row, where the shipped grid's 1.27x and +0.92 percent stand. The `W` axis at 1, 16 and 64 MiB is the unmeasured half: at `W` >= the row window the seam's match-reach term vanishes and only the 0.002 to 0.92 percent rule cost is left, but that is derived here, not measured.

The arm is `r147-seam-arm.patch` in `zstdx-targets/r147-sm/` beside its measured binary `zstdx-bench-seam`; the seven `size-*.log` and seven `wall-*.log` records, the `ladder-*.log` points, the four `matrix-*.log` and the `run/all.log` timestamps sit in `zstdx-targets/r147-sm/run/`.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-sm/build cargo build --release -j 4 -p zstdx-bench` with `r147-seam-arm.patch` applied; `zstdx-bench seam --file bench/corpus/textreal.raw --level 13 --segments 1,2,8 --warm-mib 4 --shipped --rounds 3` and the same at level 9, `--file bench/corpus/json.raw --level 1`, `--file bench/corpus/jsonreal.raw --level 9`, `--file bench/big/dll100.raw --level 9` and `--level 6`; the ladder points are `seam --segments 1 --level 1,3,6`, and `x` is `matrix --mode enc-st --level <L> --parallel 1 --budget-ms 100`. The patch carries the hidden `set_mt_seam_for_tests(job_size, overlap)` geometry override and the `seam` subcommand; both are reverted from the tree.

### The cross-boundary row fault is worth 2.2 to 6.2 percent and already ships (R147, spec)

The row scan is strictly serial: the store gate decides the next position and the row probe's line is a random fault in the multi-MiB entry table, so a lane that hides that latency is the only way to cut the per-step wall without moving bytes. This lane asked what the loop already speculates, what that speculation is worth, and whether the class it misses is worth covering. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit; a wall delta is the ablation arm's `x` over the shipped arm's `x` in the same session.**

**The shipped form.** `start_matching_row`'s scan body computes the hash of `pos + 1` and hints that row line at the loop top, under the current search's shadow, and every consumer of the position is reachable from there: a store-gate pass sends the lazy walk to `pos + 1` (its first attempt, before which the walk hints its own `pos + 2`), and a store-gate miss whose ramp step is one makes `pos + 1` the next scan position. The post-emit position is hinted before the emit for the same reason. The speculation is a hash and a fault only: `row_insert` keeps its place in the sequence, because a store reorders the row's cycling head and moves bytes.

**The correctness census.** The new `census spec:` line counts the scan body's iterations and splits them by which consumer takes the `pos + 1` fault (one `prof enc <level> 1` pass per 32 MiB payload, bulk single-thread; `census spec: steps=… used=… lazy=… step1=… gone=…`):

<!-- prettier-ignore -->
| cell | steps | used | lazy walk | miss, step 1 | miss, step > 1 |
|---|---:|---:|---:|---:|---:|
| textreal.l9 | 3,930,753 | 95.1% | 75.9% | 19.2% | 4.8% |
| text.l9 | 255,315 | 94.0% | 75.1% | 19.0% | 5.0% |
| jsonreal.l9 | 1,236,529 | 69.6% | 46.1% | 23.5% | 26.7% |

`json.l9` runs no row scan (its head resolves `BalancedStore::Chain`) and reports zero steps. The only uncovered class is a store-gate miss whose ramp step has grown past one, i.e. mid-literal-run positions, and it is 4.8 to 5.0 percent on the prose cells.

**What the fault buys.** The ablation removes the loop-top hash and hint pair and nothing else, so both arms differ in the speculation alone and the frames are byte-identical by construction. Position-balanced interleaved rounds, six per arm, `--parallel 1`, `--budget-ms 200`, one hold, medians:

<!-- prettier-ignore -->
| cell | shipped `x` | ablation `x` | shipped wall |
|---|---:|---:|---:|
| textreal.l6 bulk | 1.222 | 1.294 | +5.9% |
| textreal.l6 stream | 1.119 | 1.188 | +6.2% |
| text.l6 bulk | 1.204 | 1.272 | +5.6% |
| text.l6 stream | 1.113 | 1.172 | +5.3% |
| textreal.l9 bulk | 1.241 | 1.268 | +2.2% |
| textreal.l9 stream | 1.073 | 1.103 | +2.8% |
| dll100.l9 bulk | 0.951 | 0.958 | inside the spread |
| dll100.l9 mt8 | 1.833 | 1.780 | inside the spread |
| jsonreal.l9 bulk | 1.012 | 1.008 | inside the spread |
| json.l6 bulk | 1.070 | 1.070 | flat |

The one-step-early fault is therefore 5.3 to 6.2 percent of the two prose level-6 cells and 2.2 to 2.8 percent of the level-9 ones, and the two cells it does not move are the ones whose row table is small (`jsonreal.l9`'s 8.30 candidates per search over a shorter reach) or whose candidates dominate (`dll100`). The mechanism is the issue point, not the hint: the same hint issued next to its consumer has no shadow left, and the `dll100.l9` mt8 arm's 2.9 percent the other way is that cell's makespan placement band, whose ranges overlap.

**Refused: covering the post-ramp successor.** Redirecting the loop-top target to `pos + 1 + ramp(miss_count)` once the ramp has grown would cover the 4.8 to 26.7 percent class, at the cost of the lazy walk's fault on the same iteration. Both consumers are reachable only after the store gate, which is exactly the dependence that makes the loop serial, so the redirect's ceiling is the uncovered share times the ablation's own effect: under 0.3 percent on the prose cells and under 0.8 on `jsonreal.l9`, inside every cell's spread. No patch is built; the reopening condition is a store-gate outcome the loop can read before its search issues.

Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-sp/build cargo build --release -j 4 -p zstdx-bench` for the shipped binary and `.../build-census` with `--features scan_census` for the counters, then `zstdx-bench prof enc 9 1 bench/corpus/<shape>.raw`. The ablation is the same tree with the loop-top `if end - pos > hash_read` block removed, built into `.../build-nospec`; the A/B is `.../r147-sp/ab.sh <tag> <shipped> <ablation> 6` inside one exclusive hold, and its per-round logs are `.../r147-sp/ab-nospec/`. Byte gate: `dump <dir> --all-levels --parallel 2` (98 frames) and `dump <dir> --stream --all-levels --parallel 2` (392 frames) `diff -r` empty against the base binary at `08cf3fe2`.

### The equal-grid landing sweep on the Best tier (R147)

The [seam pricing](#the-seam-parallel-encode-priced-r147) named a grid change as its landing. This pass built that change and swept it: the btlazy rows (levels 13-15) take the 4-strip pin or one equal segment per worker, whichever is finer, with the pin kept where the frame's deep-LDM class arms (its jobs cold-fill the row's 64 MiB window) and where the payload is shorter than one pin per worker. The pledged stream re-cut the same grid at its domain resolve, before any post, so bulk and pledged frames stayed byte-identical. **The sweep contradicts the landing on `text.l13`, so the tree is reverted and nothing lands.** **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**Method.** Sizes are one deterministic pass per cell. Wall is three position-alternating rounds a side of `matrix --mode enc-mt --mt-grid --full-ladder --level <L> --shape <shape> --mt-workers 8 --parallel 1 --budget-ms 100` on the two binaries (the rounds' own cells are two- to three-round medians), medians quoted; the machine lock was shared with four other lanes, so the rounds are fewer than the seam pass's six. The classes are the same probes the encoder runs: `btlazy_job_size` (4 strips), the deep-LDM band over the 128 KiB head, and `len / workers`.

**Sizes are inside the bound everywhere the grid moved.** Frame bytes at mt8 and the delta from the shipped pin:

<!-- prettier-ignore -->
| cell | shipped B | equal B | Δ% |
|---|---:|---:|---:|
| textreal.best | 10,073,848 | 10,118,276 | +0.441 |
| textreal.l14 | 10,016,307 | 10,057,433 | +0.411 |
| textreal.l15 | 10,004,519 | 10,033,637 | +0.291 |
| jsonreal.best | 2,876,060 | 2,882,479 | +0.223 |
| json.best | 4,635,401 | 4,636,020 | +0.013 |
| text.best | 620,813 | 620,929 | +0.019 |
| dll100.best (mt8, mt16) | 19,565,947 | 19,565,947 | 0.000 |
| textreal.best.stream-mt8 | 10,118,275 | 10,118,275 | 0.000 |

The 120-cell `ratio` reads the shipped arm +4.03% and the equal arm +4.03%; three of the 120 cells moved, all in bulk-mt at mt4: `json.best.bulk-mt` +0.0064%, `text.best.bulk-mt` +0.0085% and `skewed.best.bulk-mt` +0.0003%, with the other 117 byte-identical.

**The wall splits by the row's twin density at the job scale, not by its domain class.** Medians of the three rounds, mt8, MiB/s of raw and the `x`:

<!-- prettier-ignore -->
| cell | shipped MiB/s | shipped x | equal MiB/s | equal x |
|---|---:|---:|---:|---:|
| textreal.best | 19 | 1.106 | 34 | 0.634 |
| textreal.l14 | 15 | 1.133 | 27 | 0.667 |
| textreal.l15 | 14 | 0.789 | 24 | 0.467 |
| jsonreal.best | 48 | 1.535 | 132 | 0.554 |
| json.best | 78 | 0.669 | 373 | 0.136 |
| text.l13 | 196 | 0.867 | 127 | 1.353 |

The prose and real-JSON rows win 1.7x to 4.8x because their matches are sparse and near: an 8 MiB or 4 MiB job carries its own strip and the pool finally fills. `text.l13` is the counterexample the plan did not price: its 441 KB tile period sits inside every 4 MiB strip, so each job pays the DUBT tree's cold sort over a twin-dense strip, and the eight-job grid reads 35 percent slower than the pin's two 16 MiB jobs. `dll100.best` is the same mechanism at the binary head's density, which is why the deep-LDM guard kept its pin: the equal grid read 31 to 32 MiB/s against the pin's 38 to 50 at mt8 (x 1.85 to 2.10 against 1.16 to 1.26, the rates noisy under the shared lock) and 35 against 46 at mt16 (x 1.33 against 1.19 to 1.26) in the one-round sweep that motivated the guard, so that cell stays on the pin and does not win either. Level 9 is untouched and byte-identical (`text.l9` 642,473 B, `textreal.balanced.mt8` 10,442,320 B, `dll100.balanced.mt8` 19,750,021 B on both arms); the seam pass's l9 readings came from its forced 4 MiB overlap standing the row's reach band down, not from the grid, so the plan's dll100.l9 objection is answered by leaving the level-9 schedule alone.

**Verdict.** The payload-size and deep-LDM guards are necessary and measured, but the sweep names a third key the tree does not carry: the row's twin density at the job scale. `text.l13` and `textreal.best` are the same shape, level and domain class (`Dense`), so no existing verdict separates them, and the mid-twin share (text 0.83 to 0.88 percent against textreal's 0.34 to 0.54) is a new content bar rather than a fix to this grid. The change is reverted and the shipped pin stands; the reopen condition it names is met by the job-scale twin guard in [the landing below](#the-equal-grid-landing-with-the-job-scale-twin-guard-r147).

Reproduction. `zstdx-targets/r147-gr/zstdx-bench-base` and `zstdx-bench-land` are the two arms (source diff: `btlazy_job_size_for` in `crates/zstdx/src/encoding/mt.rs` plus the pledged re-cut in `resolve_bt_domain`); sizes and wall cells as in the tables; the 120-cell `ratio` per arm; `zstdx-targets/r147-gr/run/wall-final.log` holds the three rounds, `ratio-120-{base,land}.log` the sweeps and `gates.log` the decode gates (98 bulk and 392 stream frames re-decoded by both decoders and the libzstd CLI, `parity --cases 1000 --mt 2,4`, `mtcheck` on both corpora, `cargo test -p zstdx --lib encoding::`).

### The equal-grid landing with the job-scale twin guard (R147)

The [equal-grid sweep](#the-equal-grid-landing-sweep-on-the-best-tier-r147) named the missing key: a job-scale twin-density verdict that separates the tiled `text` row from `textreal` without moving the ladder's bytes. This pass lands the grid change behind that verdict. `btlazy_job_size_for` (`crates/zstdx/src/encoding/mt.rs`) resolves the btlazy rows' (levels 13-15) job size once the frame head is staged: one equal segment per worker (`len.div_ceil(workers)`, floored at `MIN_JOB_SIZE`, capped at the pin) unless the pin stands. The pin (`btlazy_job_size`, four search domains) stands on three classes: the deep-LDM rows whose jobs cold-fill the 64 MiB row window, frames shorter than the far screen's 4 MiB sample, and a `Dense`-class head whose 4 MiB sample fills the far screen's twin bar. The pledged stream re-cuts the same grid at its domain resolve, now waiting for that 4 MiB sample (the btlazy rows' first posting gate is a whole far-overlap job, twice the sample), so bulk and pledged frames stay byte-identical at the same worker count. The open growing grid and every row outside 13-15 are untouched.

**The guard's signal and threshold.** Both prose rows resolve `BtDomain::Dense`, so the domain class cannot separate them; the far screen over the frame's first 4 MiB reads `text` **6,107** content-aligned 64-byte twins against `textreal`'s **277**, with `TWIN_ACCEPT` = 512 (1.85x over the widest measured prose head, per the screen's own calibration). The tiled head fills the bar past `REJECT_SPAN` (its 441 KB tile period does not fit the 1 MiB opening), textreal rejects at the sample's end. The other classes the screen accepts are kept off the density test by the tree's own verdicts: `json` reads 0 twins and resolves `Near`, `jsonreal` fills bar at 0.52 MiB and resolves `Far`, and the binary class resolves `Dense` but takes the pin through the deep-LDM leg (and through the bar: `dll100` 3,627 twins). The resolved grids, read off `twinspect --level 13`: `text` 16 MiB x 2 at both mt8 and mt16 (pinned), `textreal` 4 MiB x 8 / 2 MiB x 16, `json` 4.19 MiB x 8, `jsonreal` 4 MiB x 8, `dll100` 16 MiB x 7.

**Sizes are inside the bound everywhere the grid moved.** Frame bytes, the shipped pin against the landed grid, at mt8 and mt16:

<!-- prettier-ignore -->
| cell | pin mt8 B | landed mt8 B | Δ% | pin mt16 B | landed mt16 B | Δ% |
|---|---:|---:|---:|---:|---:|---:|
| textreal.best | 10,073,848 | 10,118,276 | +0.441 | 10,073,848 | 10,167,451 | +0.930 |
| jsonreal.best | 2,876,060 | 2,882,479 | +0.223 | 2,876,060 | 2,887,182 | +0.386 |
| json.best | 4,635,401 | 4,636,020 | +0.013 | 4,635,401 | 4,636,347 | +0.020 |
| text.best | 620,813 | 620,813 | 0.000 | 620,813 | 620,813 | 0.000 |
| dll100.best | 19,565,947 | 19,565,947 | 0.000 | 19,565,947 | 19,565,947 | 0.000 |

The prose row spends 0.93 points at mt16, where the pinned grid is two jobs and the equal grid sixteen: each seam is one segment boundary with its reset entropy tables and gated repcodes. Levels 9 and 12 are not btlazy rows and stay byte-identical (text.balanced 642,473 B, text.l12 = its ladder rung on both arms), as do `text.l14`/`text.l15` through the twin bar.

**The 120-cell `ratio` reads +4.03% on both arms and moves two cells.** The sweep (corpus fingerprint `5707501d12bb9ec7`, mt-workers 4) differs from the base in `json.best.bulk-mt` (4,635,401 to 4,635,697, +0.0064%) and `skewed.best.bulk-mt` (16,786,739 to 16,786,784, +0.0003%); the other 118 cells are byte-identical, including `text.best.bulk-mt` (620,813) and every `stream-mt` cell (the open streams keep the growing grid). The rejected sweep moved `text.best.bulk-mt` as well (+0.0085%); the guard is what returns it.

**Wall.** Medians of position-alternating interleaved rounds, `matrix --mode enc-mt --mt-grid --level best --shape ... --file bench/big/dll100.raw --mt-workers <8|16> --parallel 1`, `x` is zstdx time over libzstd time:

| cell | width | base MiB/s | base x | landed MiB/s | landed x | scale |
|---|---|---:|---:|---:|---:|---:|
| textreal.best | mt8 | 16 | 1.138 | 34.5 | 0.590 | 2.16x |
| textreal.best | mt16 | 18 | 1.124 | 42.5 | 0.484 | 2.36x |
| jsonreal.best | mt8 | 43 | 1.619 | 139 | 0.517 | 3.23x |
| jsonreal.best | mt16 | 45 | 1.582 | 125 | 0.580 | 2.78x |
| json.best | mt8 | 71 | 0.657 | 377 | 0.129 | 5.30x |
| json.best | mt16 | 73 | 0.673 | 474 | 0.103 | 6.49x |
| text.best | mt8 | 125 | 1.309 | 148 | 1.116 | inside the spread (pinned) |
| text.best | mt16 | 157 | 1.053 | 147 | 1.126 | inside the spread (pinned) |
| dll100.best | mt8 | 67 | 1.227 | 70 | 1.209 | inside the spread (pinned) |
| dll100.best | mt16 | 68.5 | 1.186 | 68.5 | 1.230 | inside the spread (pinned) |

Both widths carry the gain: the equal grid fills the pool per width (textreal 4 MiB x 8 at mt8 and 2 MiB x 16 at mt16), so json's 5.3x at mt8 is 6.5x at mt16 and textreal's 2.2x is 2.4x; the pinned cells read their base wall at both widths. The pinned controls move with the box: `text.balanced.mt8` (level 9) reads 633 against 631 MiB/s (x1.019 against 1.040), and the open stream cells are byte-identical at both arms (`text.best.stream-mt8` 620,928 B, 111 against 110 MiB/s; `textreal.best.stream-mt8` 10,118,275 B, 33 against 33), because the open growing grid is not re-cut. Levels 12, 14 and 15 are gated by the same byte-identity: 12 is not a btlazy row and 14/15 take the pin through the same twin bar as `text.best`, so their frames are the base frames (a `dump --levels 12,14,15` diff over all seven shapes is empty, 21 frames) and the guard adds one head scan per frame.

**Verdict.** The guard recovers the whole equal-grid win and keeps the one cell that contradicted it. The pin now stands on a measured content class instead of the level alone: `text`'s tile-dense `Dense` head keeps the two 16 MiB jobs, `textreal`'s sparse `Dense` head, the `Near` json row and the `Far` jsonreal row take one segment per worker, and the deep-LDM dll rows keep the pin. The growth is carried by the rows whose frame is large enough that a segment is more than the per-job cold sort.

**Gates.** `dump --all-levels` (98 frames) and `dump --stream --all-levels` (392 frames), every frame re-decoded by both in-process decoders and the libzstd CLI (`assert_roundtrip`); `parity --cases 1000 --mt 2,4`; `mtcheck bench/corpus` and `mtcheck bench/big` (ALL OK); `cargo test -p zstdx --lib` (642 passed) and its `encoding::` subset (190), including `btlazy_resolved_grid_reads_the_head_density` (the pin and equal legs on synthetic tiled and LCG heads) and `pledged_best_grid_matches_bulk_at_the_head_density` (bulk equals the pledged stream on both classes, and the pinned class stays worker-independent).

Corpus fingerprints (FNV-1a over the stored bytes): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-g2/build cargo build --release -j 4 -p zstdx-bench`; sizes `matrix --mode enc-mt --mt-grid --level best --shape textreal,text,json,jsonreal --file bench/big/dll100.raw --mt-workers <8|16> --parallel 1 --budget-ms 70`; wall the `run/round.sh` driver in `zstdx-targets/r147-g2` (both arms, position-alternating `flock -x` holds); the 120-cell `ratio --parallel 2`; gates `dump <dir> --all-levels`, `dump <dir> --stream --all-levels`, `parity --cases 1000 --mt 2,4`, `mtcheck`, and the encoding suite. `/root/programs/fork/zstdx-targets/r147-g2/run/` holds `sizes-guard.log`, `ratio-120.log`, `wall-final.log`, `gate-*.log` and the driver scripts; the base arm is the same tree at `0d775a2c` built into `build-base`.

### The literal section's pass count and byte traffic (R147, litpass)

R146 read the literal staging's instruction share (23.4M on textreal, 1.5 percent) beside the block encoder's post-pass (199.6M, 12.4) and the [two-pass refusal](../negative/matchers.md#the-level-1-emits-two-pass-fusion-r146) settled the sequence side: that post-pass is `encode_sequences`, 82 instructions per sequence of tANS arithmetic, and it cannot move before the block's histogram. This pass closes the literal side with a counter instead of an argument: how many bytes the staging, the literal histogram and the Huffman writer each touch per literal section, and whether a section's destination bytes are literal bytes at all. **`x` is `AbReport::print`'s zstdx-over-libzstd time ratio, so x > 1 is our deficit.** No encoder branch moved, so this section carries no wall ratio.

**Reading the record's 12.4 percent.** It is `encode_sequences`, the sequence entropy pass, not a literal re-read. The literal re-read is 29.09M of `histogram_literals` plus 80.18M of the four-stream Huffman writer on textreal, 109.3M or 6.8 percent of the cell, and the staging beside it is 23.4M or 1.45 percent. The census table above pairs the two symbols because both sit in the block encoder; they read different buffers.

**The counter.** The `scan_census` feature gains `census lit:`, which prints per literal section: `stage` (`push_seq_packed`'s literal store plus the block-closing tail copy), `hist` (`histogram_literals`' read), `enc` (the Huffman writer's read), `bytes` (the section on the wire, type and size headers, table description and body) and the section's outcome class. One `prof enc <level> 1` pass per cell, 32 MiB bulk single-thread, 256 sections per payload:

<!-- prettier-ignore -->
| cell | stage B/section | hist | enc | section B | mean run B | raw/huff/treeless/rle |
|---|---:|---:|---:|---:|---:|---|
| textreal l1 | 40,093 | 40,093 | 40,093 | 27,314 | 4.22 | 0/256/0/0 |
| text l1 | 18,002 | 18,002 | 18,002 | 12,094 | 1.91 | 0/228/28/0 |
| json l1 | 19,456 | 19,456 | 19,456 | 8,452 | 3.03 | 1/166/90/0 |
| jsonreal l1 | 10,488 | 10,488 | 10,488 | 7,315 | 2.98 | 0/256/0/0 |
| textreal l6 | 9,011 | 9,011 | 9,011 | 6,896 | - | 0/256/0/0 |
| textreal l9 | 7,800 | 7,800 | 7,800 | 5,862 | - | 0/256/0/0 |

**Reading.** The three byte counts are equal on every cell by construction: the staging copy is exactly one of the section's three full passes, and each consumer re-reads exactly the staged bytes once. Per literal byte the copy costs 2.28 Ir, the histogram 2.83 and the writer 7.80, so the staging is the cheapest of the three passes and the two it feeds are the entropy code itself. The section owns 68 percent of the staged bytes at level 1 on textreal (27,314 of 40,093) and 75 percent at level 9.

**The outcome column is what closes the form.** 1,024 of the 1,025 literal sections on the four level-1 cells are Huffman-coded, fresh or treeless, and the single raw section is on json. On every measured cell but one the destination bytes are codes, not literal bytes, and each code is a function of the whole section's histogram, so "writing each literal run to its final position as its sequence is decided" has no verbatim body to write. Four grounds forbid the form:

- **The body.** A raw section is the only one whose body is the literal bytes. Measured: 1 of 1,025 sections at level 1, 0 of 512 at levels 6 and 9.
- **The range.** A section's body offset depends on its header: the raw size ladder spends 1, 2 or 3 bytes by total literal count, and the compressed ladder puts a 10-, 14- or 18-bit count and a 10-, 14- or 18-bit encoded length in front. The total count is only known at the block-closing tail, after the last sequence, so the offset of the first literal byte is unknown while the first run is decided. A reservation can only keep a maximum-width header, which changes the bytes.
- **The type.** `compress_literals` chooses raw, fresh-table or treeless after the exact histogram and its entropy bound, and `rle_literals` after `is_uniform`. All four decisions read the whole literal set.
- **The splitter and the runs.** `encode_staged_block` re-slices the staging buffer into several blocks, so a window-resident form would need an `ll` prefix sum to find each sub-block's literal span, and its boundaries are defined on staged literal indices. And the modal run is 4.22 bytes at level 1 on textreal (1.91 on text), so a span-directed histogram and writer would pay a bounds and length step per run in both consumers against a copy that already amortizes the u64 store path.

**The floor.** Deleting the staging copy outright is the whole reachable saving: 23.4M Ir, 1.45 percent of textreal's 1,609.2M cell, 0.6 percent of wall at the recorded 0.4 exchange rate, and the 109.3M of rereads cannot be deleted because the Huffman table is a function of the whole literal set. The 12.4 percent the record named is not part of it.

**The one form the counter leaves, priced not built.** The two consumers each re-read the staged bytes; the histogram's pass is the only one that could be fused into the staging copy, which turns three touches into two. It moves 29.1M out of the post-pass into the spine as one increment per literal byte, 4.22 per emitted sequence, on an emit path that pays 50.4 Ir per sequence: +10.1M Ir back and a wider live set in the loop whose allocation is the recorded saturated one, so the swap is a wash before the placement risk that the R146 fold hoist read as 3.2 percent on json. Refused.

Reproduction. `CARGO_TARGET_DIR=zstdx-targets/r147-lp/census cargo build --release -j 4 -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc <1|6|9> 1 bench/corpus/<shape>.raw` from the main checkout (the manifest-relative corpus path), which prints the `census lit:` line beside the existing block. The activation build is `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-lp/build cargo build --release -j 4 -p zstdx-bench`; its frames are diff-empty against the base binary on the 98-frame bulk ladder and the 392-frame stream grid. The named cells were read on the base binary in the same session, one invocation each (`--budget-ms 200`, the harness's own per-cell interleaving): textreal.fastest x1.530, text.fastest x1.454, json.fastest x1.207, jsonreal.fastest x1.225, textreal.l6 x1.221, dll100.l6 x1.128 and textreal.l9 x1.218, the record's own band. The position-balanced A/B of the two timing arms did not complete against the machine lock's queue, so this section claims no wall delta; the arms are feature-off builds of the same encoder path, and the byte gates above are the activation's gate. Corpus fingerprints (FNV-1a over the stored bytes, the harness header's own fold): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

### The post-ramp row fault: two forms, priced and one lands (R147, ramp)

The [cross-boundary record](#the-cross-boundary-row-fault-is-worth-22-to-62-percent-and-already-ships-r147-spec) refused the ramp-target redirect on its arithmetic, at a ceiling under 0.3 percent of the prose cells and under 0.8 of `jsonreal.l9`, and named the reopening: a store-gate outcome the loop can read before its search issues. It cannot be read, but it does not have to be. The ramp step is `1 + (miss_count >> 2)` and `miss_count` is loop state, so the loop top already knows where a store-gate miss would land before the gate decides, and a hint costs no correctness. This pass extends the loop-top fault to that class, prices the two forms against the shipped one, and lands the one the numbers support. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit; a wall delta is an arm's `x` over the base arm's `x` in the same round set.**

**The class, re-censused.** The spec pass's `census spec:` line already split the steps whose store gate missed by step (`step1`, `gone`); the ramp class is the `gone` term, and what it needed was the waste side: the iterations that carry a grown ramp into the loop top and then pass the gate, where a ramp-target fault is thrown away. `RowSpecRampEmit` counts exactly those (`miss_count >= 3` at the loop top, so a miss would step two or more positions), and the report gains `ramp` (the class share of all steps), `ramp_emit` (its wasted share) and the covered total `used + gone`:

<!-- prettier-ignore -->
| cell | steps | used | ramp | ramp_emit | covered |
|---|---:|---:|---:|---:|---:|
| textreal.l6 | 4,930,488 | 92.6% | 12.2% | 40.1% | 99.9% |
| text.l6 | 3,067,770 | 96.1% | 5.7% | 45.8% | 99.2% |
| jsonreal.l6 | 1,599,335 | 69.4% | 34.7% | 19.8% | 97.2% |
| json.l6 | 3,466,464 | 63.7% | 44.0% | 17.4% | 100.0% |
| textreal.l9 | 3,930,753 | 95.1% | 8.3% | 42.5% | 99.9% |
| text.l9 | 255,315 | 94.0% | 8.6% | 41.3% | 99.0% |
| jsonreal.l9 | 1,236,529 | 69.6% | 32.7% | 18.4% | 96.3% |

`json.l9` resolves `BalancedStore::Chain` and `textreal.l3` is a chain row, so both run zero row steps and fall outside the class. The uncovered class is therefore 3.5 to 7.7 percent of steps on the level-9 cells and 2.6 to 7.7 on the level-6 ones, and a ramp-target fault would name the next scan position on every one of those steps: coverage goes to 96.3 to 99.9 percent, the level-6 cells to 97.2 and above. The waste rate is the other half of the price: 17.4 to 45.8 percent of the class passes the gate, which is 2.6 to 7.7 percent of all steps.

**The two forms.** Both add one `row_hash_at` and one `row_prefetch` pair to the loop top when the ramp has grown, and neither moves bytes: a hint is not a store, and the insert order is untouched.
- `A` (ramp target *in place of* the walk's): the loop top's single target becomes `pos + step`, so the class gets its fault and the walk's own `pos + 1` is no longer faulted on the ramp-grown emissions. Its waste is coverage: the 2.6 to 4.9 percent of steps that pass the gate with a grown ramp each lose the one-step-early fault the shipped form gives them.
- `B` (both): the walk's `pos + 1` fault stays and the ramp target is added when `step > 1`. Its waste is one hint on the same steps, with no coverage removed anywhere.

`A` is the cleaner-looking form and the one the refused arithmetic pointed at; the census says it trades 4.9 percent of `textreal.l6`'s steps for its 7.3, i.e. a 1.5:1 coverage edge that shrinks to 1.2:1 on `jsonreal.l9`. `B` is a strict superset of the shipped coverage and pays only instruction slots.

**What each buys.** Three arms interleaved in one round set, three arms rotated through all three positions twice over six rounds, `--parallel 1`, `--budget-ms 120`, medians of six. No two arms ran in the same position more than twice, so the 4 to 5 percent position bias cancels:

<!-- prettier-ignore -->
| cell | base `x` | `A` `x` | `A` wall | `B` `x` | `B` wall |
|---|---:|---:|---:|---:|---:|
| textreal.l6 bulk | 1.218 | 1.224 | -0.5% | 1.212 | +0.5% |
| textreal.l6 stream | 1.115 | 1.119 | -0.4% | 1.113 | +0.2% |
| textreal.l9 bulk | 1.238 | 1.237 | +0.1% | 1.238 | flat |
| textreal.l9 stream | 1.081 | 1.081 | flat | 1.077 | +0.4% |
| text.l6 bulk | 1.208 | 1.208 | flat | 1.203 | +0.4% |
| text.l9 bulk | 0.889 | 0.881 | +0.9% | 0.889 | flat |
| jsonreal.l9 bulk | 1.007 | 0.998 | +0.9% | 1.015 | -0.8% |
| json.l6 bulk | 1.070 | 1.053 | +1.6% | 1.052 | +1.7% |
| dll100.l9 bulk | 0.954 | 0.950 | +0.4% | 0.938 | +1.7% |
| dll100.l9 mt8 | 1.793 | 1.809 | -0.9% | 1.812 | -1.1% |
| textreal.l3 bulk (control) | 1.089 | 1.085 | +0.4% | 1.095 | -0.6% |

Round ranges (min..max over the six, base / `A` / `B`): `textreal.l6` bulk 1.202..1.222 / 1.218..1.225 / 1.209..1.218, `json.l6` 1.063..1.076 / 1.051..1.069 / 1.049..1.056, `jsonreal.l9` 0.996..1.022 / 0.985..1.014 / 1.003..1.021, `dll100.l9` bulk 0.947..0.995 / 0.939..0.962 / 0.936..0.950, `dll100.l9` mt8 1.752..1.961 / 1.742..1.878 / 1.744..1.865, control `textreal.l3` 1.082..1.096 / 1.072..1.111 / 1.092..1.097. The reading: `textreal.l3` runs no row scan, so its `-0.6` to `+0.4` percent is the round set's own band on an untouched cell, and no single cell's delta is worth more than that band except `json.l6`'s 1.6 and 1.7. The two movers are the two cells with the largest class: `json.l6` gains 1.7 percent under either form and `dll100.l9` bulk 1.7 under `B`, while `jsonreal.l9` and `dll100.l9` mt8 read inside their recorded spreads, `jsonreal.l9`'s 32.7 percent class included, which matches the ablation's finding that the fault buys nothing measurable on that cell's 8.3-candidate searches. `A`'s only large loss is `textreal.l6` bulk's 0.5 percent, exactly the form's own coverage trade, and `B` is non-negative on that cell. Both forms are inside the band on the two cells where the class is small.

**Verdict: `B` lands.** It is ahead on six named cells and behind on two inside their spreads, sums to `+3.0` percent of the eleven cells' wall against `A`'s `+2.1`, and its worst reading (`dll100.l9` mt8, -1.1 percent) is that cell's makespan placement band, not the hint. `A` is refused on the measurement as well as its arithmetic: it drops the walk's fault on the ramp-grown emissions to buy the ramp fault, which reads out as the only form that loses the level-6 prose cell that owns the deficit. The landed form is one `if step > 1 && pos + step + hash_read <= end` around the added pair, so a disarmed or un-grown ramp pays nothing, and the frames are byte-identical by construction.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-rp/build cargo build --release -j 4 -p zstdx-bench` for the landed tree, `.../build-base`, `.../build-a` and `.../build-b` for the base commit and the two forms (the arms' patches are `state-a.patch` and the landed diff), `.../build-census` with `--features scan_census` for the counters, then `zstdx-bench prof enc 6 1` and `prof enc 9 1` on `bench/corpus/<shape>.raw`. Wall: `.../r147-rp/rot.sh` rotates `base`, `a` and `b` through the three positions over six rounds with one `flock -x` hold per round (`run3.sh`: `matrix --mode enc-st --full-ladder --level 3,6,9 --shape json,text,textreal,jsonreal --file bench/big/dll100.raw --parallel 1 --budget-ms 120`, `matrix --mode enc-stream --no-mt --full-ladder --level 6,9 --shape text,textreal --parallel 1 --budget-ms 120` and `matrix --mode enc-mt --mt-grid --full-ladder --level 9 --file bench/big/dll100.raw --mt-workers 8 --parallel 1 --budget-ms 120`), aggregating with `agg.py base,a,b 6`. Byte gate: `dump <dir> --all-levels --parallel 2` (98 frames) and `dump <dir> --stream --all-levels --parallel 2` (392 frames) `diff -r` empty against the base binary at `c0328c74`.

Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

### The post-ramp waste and the block tail: both follow-ups refused (R147, ramp2)

The [post-ramp landing](#the-post-ramp-row-fault-two-forms-priced-and-one-lands-r147-ramp) left 2.6 to 7.7 percent of steps with a faulted ramp target that is never visited: the store-gate pass on a grown ramp (`ramp_emit`). This pass asked whether either structural follow-up recovers it. Neither does: the emit form is inside the round set's control band with no dose-response against the class it adds, and the tail form is refuted by the census alone. **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit; a wall delta is the arm's `x` over the base arm's `x` in the same round set.**

**The emit case is already covered where it matters.** The emit path faults the position it selects itself: the pre-emit `start + ml` pair (`row_hash_at` + `row_prefetch`, issued before the literal copy and covered fill, whose shadow is the emission) covers every store-gate pass whose `rep1_row` continuation stops at the match end, and the next loop top's `h` covers the rest just-in-time. The new `emit_ext` counter measures the residual: the share of emissions whose continuation returns past `start + ml`.

**The tail is not concentrated.** `census tail:` splits the loop tops by distance to the segment end (`SPEC_TAIL_BYTES` = 256 B, a few grown-ramp steps). One `prof enc <level> 1` pass per 32 MiB payload, bulk single-thread:

<!-- prettier-ignore -->
| cell | steps | coverage | ramp | ramp_emit | waste |
|---|---:|---:|---:|---:|---:|
| textreal.l6 | 4,930,488 | 99.9% | 12.2% | 40.1% | 4.9% |
| text.l6 | 3,067,770 | 99.2% | 5.7% | 45.8% | 2.6% |
| jsonreal.l6 | 1,599,335 | 97.2% | 34.7% | 19.8% | 6.9% |
| json.l6 | 3,466,464 | 100.0% | 44.0% | 17.4% | 7.7% |
| textreal.l9 | 3,930,753 | 99.9% | 8.3% | 42.5% | 3.5% |
| text.l9 | 255,315 | 99.0% | 8.6% | 41.3% | 3.6% |
| jsonreal.l9 | 1,236,529 | 96.3% | 32.7% | 18.4% | 6.0% |

<!-- prettier-ignore -->
| cell | emits | `emit_ext` | tail share | tail `ramp_emit` | body `ramp_emit` |
|---|---:|---:|---:|---:|---:|
| textreal.l6 | 3,333,019 | 0.4% | 0.2% | 42.3% | 40.1% |
| text.l6 | 2,471,087 | 1.3% | 0.2% | 43.7% | 45.8% |
| jsonreal.l6 | 738,720 | 7.1% | 0.2% | 23.7% | 19.8% |
| json.l6 | 1,319,621 | 3.3% | 0.2% | 17.1% | 17.4% |
| textreal.l9 | 2,990,213 | 0.3% | 0.2% | 44.8% | 42.4% |
| text.l9 | 194,035 | 1.1% | 0.1% | 41.2% | 41.3% |
| jsonreal.l9 | 615,901 | 7.7% | 0.2% | 22.1% | 18.3% |

- **Emit form (a third fault at the emit-selected position).** It adds one pair on the `emit_ext` share of emissions, which is 0.3 to 1.3 percent on the prose cells and 3.3 to 3.8 percent of their steps on the two jsonreal cells, and it removes nothing: the loop-top ramp pair is still issued, because the store-gate outcome is unknown there. The pair is issued after the continuation, so its shadow is a loop condition and one hash, which cannot hide the row-line fetch it names. Two-arm position-balanced rotation, eleven rounds a side, `--parallel 1`, medians; the form reads faster on eight of the nine row cells by 0.3 to 1.6 percent and slower on `dll100.l9` by 1.3, but the unaffected level-3 and chain cells move -1.2 to +0.4 percent in the same round set, so every delta sits inside the control band, and there is no dose-response: `jsonreal.l6`'s 7.1 percent class reads flat while `text.l9`'s 1.1 percent reads -1.6. Refused; the form is `arm-e.patch` in the target dir.

<!-- prettier-ignore -->
| cell | base `x` | `E` `x` | `E` wall |
|---|---:|---:|---:|
| textreal.l6 bulk | 1.209 | 1.205 | -0.3% |
| textreal.l6 stream | 1.103 | 1.098 | -0.5% |
| textreal.l9 bulk | 1.238 | 1.229 | -0.7% |
| textreal.l9 stream | 1.079 | 1.071 | -0.7% |
| text.l6 bulk | 1.199 | 1.194 | -0.4% |
| text.l6 stream | 1.115 | 1.102 | -1.2% |
| text.l9 bulk | 0.888 | 0.874 | -1.6% |
| json.l6 bulk | 1.052 | 1.045 | -0.7% |
| json.l6 stream | 0.942 | 0.931 | -1.2% |
| jsonreal.l6 bulk | 1.077 | 1.077 | flat |
| jsonreal.l9 bulk | 1.005 | 0.993 | -1.2% |
| dll100.l9 bulk | 0.940 | 0.952 | +1.3% |
| dll100.l9 mt8 | 1.782 | 1.827 | +2.5% |
| textreal.l3 bulk (control) | 1.084 | 1.082 | -0.2% |
| text.l3 bulk (control) | 1.046 | 1.047 | +0.1% |
| jsonreal.l3 bulk (control) | 1.183 | 1.180 | -0.3% |
| json.l3 bulk (control) | 1.068 | 1.055 | -1.2% |
| json.l9 bulk (chain row) | 0.768 | 0.771 | +0.4% |
- **Tail form (suppress the fault near the segment end).** The tail is 0.1 to 0.2 percent of steps at 256 B from the end and its waste rate equals the body's within -0.1 to 3.9 points, so the suppression removes pairs that the miss path consumes (the class is 55 to 83 percent misses) on a population too small to measure. The boundary itself cannot be covered from the previous block's tail at all: the next block's first bytes are not in the window while the tail is scanned, so no `row_hash_at` exists for its first scan position until `adopt_window` hands the next block over. Refused on the census; no patch was built.

**What lands.** The two census lines stay (`census tail:`, and the `emits`/`emit_ext` fields), because they close the two questions with the harness instead of a throwaway patch: the emit path's residual is measured at 0.3 to 7.7 percent of emissions and the tail at 0.1 to 0.2 percent of steps with no waste concentration. No encoder branch moves, so the feature-off binary is byte-identical to the base commit `70112afc`.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-r2/census cargo build --release -j 4 -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc <6|9> 1 bench/corpus/<shape>.raw` from the main checkout, which prints `census spec:` and `census tail:` beside the row block. The timing binary is the same manifest without the feature; its full-ladder bulk (98 frames) and streaming (392 frames) dumps `diff -r` empty against the base binary at `70112afc`. Wall: `.../r147-r2/abf.sh` rotates the two arms through both positions over six rounds of the named-cell grid (`runf.sh`, `--budget-ms 60`) and `.../abf2.sh` adds six cheap-grid rounds (`runf2.sh`, `--full-ladder --level 3,6,9 --shape json,text,textreal,jsonreal --budget-ms 60`); round 12 was cut by its 60 s timeout at 9 of 14 cells and `aggf.py` drops it. The arm's source is `zstdx-targets/r147-r2/arm-e.patch` beside `zstdx-bench-e`.

Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

### The DUBT compares from byte zero (R151 lane J)

The Best tier's DUBT walks carry the compare volume R146 measured in `insert_dubt1` and the sorted descent. Both walks entered `count` at the carried common prefix `min(common_smaller, common_larger)`, so every compare re-read the shared prefix and paid the count primitive's entry path. This round removes the prefix carries and starts every compare at byte 0.

At each node the walk reads the node's own first window word once, plus its second word when 16 bytes remain. A candidate's first word is XORed with the node's word. A nonzero difference gives the match length through `first_diff_byte` and the tree order through `ord_word`; an equal first word probes the second word the same way. Only an equal 16-byte prefix calls `count`, from offset 16. `ord_word` compares the first differing byte inside a native-endian word: `swap_bytes` before the unsigned compare on little-endian, and the direct compare on big-endian. Window reads are unaligned `u64` loads under the block-end guards, and every candidate index sits below the node by tree order. The result is exact because every byte below the first difference is equal.

**Event counts.** `scan_census` over `prof enc 13 1` keeps every count at the base value. On `textreal`, searches 10,217,089, sort/search 1.640, desc/search 5.174, rep/search 0.015, and sort/desc `lt4` 530,847 and 525,787. On `dll100`, searches 17,615,317, sort/search 1.022, desc/search 3.000, rep/search 0.228, and `lt4` 911,866 and 2,693,518. The resolved-length statistics are unchanged. Only the census's starting-offset statistic reads zero, because every compare now starts at byte 0.

**Instructions.** Callgrind on one `prof enc 13 1 bench/corpus/textreal.raw` pass, inclusive cost off:

<!-- prettier-ignore -->
| site | base Ir | landed Ir | delta |
|---|---:|---:|---:|
| whole encode | 14,449.55M | 11,827.28M | -18.15% |
| `DubtFinder<5,true>::find_best_inner` | 8,747.23M | 6,863.85M | -21.53% |
| `DubtFinder<5,true,false>::find_best_inner` | 3,318.79M | 2,585.49M | -22.10% |
| `DubtFinder<5>::find_best_inner` | 27.912M | 25.709M | -7.89% |
| `btlazy::run_block_lazy` | 1,904.996M | 1,904.996M | 0 |
| `encode_sequences` | 268.734M | 268.734M | 0 |
| `btlazy::rep_probe::<true>` | 81.637M | 81.637M | 0 |

The tree instantiations carry 99.8 percent of the saving. `perf stat` over `prof enc 13 1` reads the two target cells:

<!-- prettier-ignore -->
| cell | base Ir | landed Ir | delta | base cycles | landed cycles | delta |
|---|---:|---:|---:|---:|---:|---:|
| `textreal.l13` | 14,545.4M | 11,924.9M | -18.01% | 14,080.3M | 13,635.2M | -3.16% |
| `dll100.l13` | 19,842.7M | 17,560.4M | -11.50% | 16,143.9M | 15,644.6M | -3.09% |

**Wall.** Position-balanced interleaved `prof enc` sessions on one pinned core under the machine lock, with the two binaries alternating first position. The table reports the median time per arm and the ratio of those medians:

<!-- prettier-ignore -->
| cell | iterations | pairs | base s | landed s | landed/base |
|---|---:|---:|---:|---:|---:|
| `textreal.l13` (`textreal.best`) | 1 | 8 | 2.671 | 2.548 | 0.954 |
| `dll100.l13` (`dll100.best`) | 1 | 8 | 2.974 | 2.787 | 0.937 |
| `jsonreal.l13` | 1 | 8 | 0.684 | 0.667 | 0.975 |
| `text.l13` | 1 | 8 | 0.179 | 0.175 | 0.978 |
| `skewed.l13` | 10 | 8 | 0.559 | 0.559 | 1.000 |
| `json.l13` | 1 | 8 | 0.401 | 0.390 | 0.971 |
| `random.l13` | 20 | 8 | 0.273 | 0.272 | 0.996 |
| `textreal.l19` (ultra) | 1 | 16 | 10.030 | 10.044 | 1.001 |

The ten-iteration `skewed` and twenty-iteration `random` rows replace the single-iteration timings, which quantize at 0.057 s and 0.015 s. The `textreal.ultra` row pools two eight-pair sessions. On that cell a `perf stat` pass reads instructions 66.480G to 66.474G and cycles 55.224G to 52.905G, so the landed binary adds no work to the optimal parser's path.

A first form probed only the first word and left later comparisons to `count`. It cut `textreal` whole-encode callgrind to 13,004.84M (-10.0%) while cycles stayed at 14.53 to 14.60G against the base 14.08 to 14.57G and wall stayed flat. The second own word is what turns the instruction cut into cycles, so that form was dropped.

**Gates.** `dump --all-levels` (98 bulk frames) and `dump --all-levels --stream --workers 4` (392 stream frames) diff empty against `/root/programs/fork/zstdx-targets/r151-base/{bulk,stream}`. `cargo test -p zstdx` and `cargo test --profile paranoid -p zstdx` pass with 643 tests each. `cargo clippy --workspace --all-targets`, `cargo clippy -p zstdx --no-default-features --all-targets`, and `cargo fmt --all -- --check` exit 0.

Reproduction. The two A/B binaries are `zstdx-targets/r151-j/out/bench-base` and `bench-final2`, driven by `out/final-ab.sh` and `out/final-extra.sh` with `taskset -c 16 <binary> prof enc <level> <iterations> <payload>`. The callgrind run is `valgrind --tool=callgrind --callgrind-out-file=<out> <binary> prof enc 13 1 bench/corpus/textreal.raw` and the counter run is `perf stat -e instructions,cycles <binary> prof enc 13 1 <payload>`. Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

## The opt and ultra descents prefix-compare both words (R151 lane X)

The Best tier's first-word compare introduced in `b653ca12` primes a candidate's own window words but lives in `DubtFinder`, so the opt and ultra rows keep the separate `opt::Finder` descent unchanged. Those descents compare at the carried common prefix `min(common_smaller, common_larger)`, and every step entered `count_from` or its inlined long twin, paying the register save, the phase-proof alignment stub and a separate ordering byte pair after the count returned. On `textreal.l19` the row still retired 66.48G instructions, so this is a second finder with the same compare work rather than a path the Best tier change already covered.

`compare_from<LONG>` primes the read position's word at the carried prefix and the candidate's word at the same offset. A nonzero xor resolves the length as `start + first_diff_byte` and the child order as the first differing byte of that word pair (`ord_word`) without entering the primitive. An equal first word primes the second word at `start + 8` the same way. Only a full 16-byte match past the prefix calls `count_from` or `count_from_long` at `start + 16`; blocks whose tail leaves fewer than 16 bytes keep the stock call at `start` or `start + 8` through the same room test. Candidate words at `start` and `start + 8` are read before the primitive's reads at `start + 16`, so the load order matches the base. `insert_bt1` uses the same helper with `count_limit = min(block_end, idx + OPT_NUM)` and the same `LONG` monomorphization. Length and order are exact because every byte below `start` is equal by the descent invariant, so the candidate sequence, the `job_trace` compare census and every frame byte are unchanged.

One `perf stat` pass per cell on the base and candidate binaries, back to back:

| cell | instructions | cycles | branch misses | branches |
|---|---|---|---|---|
| `textreal.l19` | 66.475G to 60.082G (-9.6%) | 51.043G to 48.831G (-4.3%) | 466.18M to 464.48M (-0.4%) | 10.502G to 9.748G (-7.2%) |
| `textreal.l17` | 40.776G to 38.392G (-5.9%) | 28.992G to 27.838G (-4.0%) | 284.41M to 282.91M (-0.5%) | 6.234G to 5.834G (-6.4%) |
| `dll100.l19` | 106.065G to 96.964G (-8.6%) | 59.132G to 56.345G (-4.7%) | 615.30M to 610.00M (-0.9%) | 16.795G to 15.674G (-6.7%) |

The instruction and branch cuts are the removed call, prologue, alignment stub and ordering pair on every compare that resolves in the first two words. Branch misses stay nearly flat and cycles fall less than instructions, because each resolved candidate still pays its own first-word load and the compare chain remains the critical path.

Interleaved wall samples on one pinned core, one `prof enc` iteration per sample, positions alternating between the two binaries. The base and candidate medians are in seconds, with the last column the mean of per-pair candidate over base ratios:

| cell | pairs | base | candidate | median ratio | pair mean |
|---|---|---|---|---|---|
| `textreal.l19` | 8 | 9.394 | 9.152 | 0.974 | 0.970 |
| `textreal.l17` | 8 | 5.391 | 5.274 | 0.978 | 0.985 |
| `dll100.l19` | 4 | 11.291 | 10.791 | 0.956 | 0.961 |
| `dll100.l17` | 4 | 6.717 | 6.530 | 0.972 | 0.966 |
| `jsonreal.l19` | 6 | 3.975 | 3.848 | 0.968 | 0.974 |
| `text.l19` | 6 | 0.453 | 0.427 | 0.942 | 0.963 |
| `textreal.l13` | 8 | 2.449 | 2.426 | 0.991 | 0.985 |
| `jsonreal.l9` | 8 | 0.147 | 0.147 | 1.000 | 0.995 |
| `textreal.l6` | 8 | 0.338 | 0.338 | 1.000 | 1.000 |

All eight `textreal.l19` pairs sit between 0.949 and 0.994. Its `textreal.l17` counterpart is noisier across pairs (0.907 to 1.038) and is supported by the cycle cut above. `skewed.l19` belongs to the deep narrow chain row and encodes in 16 ms, so it is not an opt cell and stays flat. The libzstd side of the ladder matrix is untouched, so each x scales by the ratio above: `textreal.l19` 1.062 to 1.035 and `textreal.l17` 0.828 to 0.810.

**Gates.** `compare_from_matches_count_and_order` checks length and child order against `count_from` over the first two words and the room fallbacks. `dump --all-levels` and `dump --all-levels --stream --workers 4` diff empty against `/root/programs/fork/zstdx-targets/r151-base/{bulk,stream}` (98 and 392 frames). `cargo test -p zstdx` and `cargo test --profile paranoid -p zstdx` pass 687 tests each (646 library, 16 integration, 25 doc, one ignored). `cargo clippy --workspace --all-targets`, `cargo clippy -p zstdx --no-default-features --all-targets` and `cargo fmt --all -- --check` exit 0.

Reproduction. Binaries are `zstdx-targets/r151-x/base/release/zstdx-bench` and `zstdx-targets/r151-x/cand/release/zstdx-bench`. Wall cells use `taskset -c 16 <binary> prof enc <level> 1 <payload>`; counters use `perf stat -e cycles,instructions,branch-misses,branches` around the same command. Corpus fingerprints match the J2 section: `textreal.raw` `7b761c83755b8efb`, `jsonreal.raw` `bd4618ad550291b3`, `text.raw` `f6d7f4f79cb4c8ac`, `dll100.raw` `5ef484e5138aa800`.

## Content-adaptive block boundaries (R147)

The frame's blocks sit on the fixed 128 KiB cap grid, and the R140 census already priced the cap itself: 128 KiB is the densest grid on 27 of 28 cells and the whole sub-cap direction is a loss. This round prices the other direction on the same axis: two content-adaptive boundary rules that keep the cap, but cut full blocks at a content boundary. The rules are cheap encode-path candidates, not ports: the first cuts at the strongest adjacent-8 KiB-chunk change in matched-byte density (the permitted stationarity form over the parse's own candidate density), the second cuts where the block's literal and packed-code histograms stop matching its prefix (normalized L1 per stream, summed). Both replace the stock post-parse splitter when armed and both are oracle-gated: the caller runs the real table-build estimator over the proposed cut and commits only when the two halves estimate smaller than the whole range, so the measured bytes are the best case for each rule's cut choice, not a heuristic's guess. The arm is a throwaway build; nothing in the tree changed.

**Method.** `crates/zstdx/src/encoding/census_env.rs` exposes `ZSTDX_BLOCK_CAP` and `ZSTDX_SPLIT_RULE` (`locality` or `hist`), and the bench `blocksplit` subcommand interleaves the three arms inside one process through the same atomics, so a cell's arm/stock ratio is drift-immune. Sizes are one deterministic encode per arm; the wall is the median of per-round arm/stock time ratios, three rounds at the 32 KiB cap and up to twelve focused rounds at 128 KiB; instruction counts are `perf stat -e instructions` over one process per arm (load and decode gate included, so they understate the encode share). The box was shared with three other lanes' dumps for the wall runs, so treat the wall medians as a sign and a band, with the instruction counts as the load-immune check. Cells: `textreal.l6/l9/l13`, `dll100.l9/best` (`bench/big/dll100.raw`), `jsonreal.l9`, `json.best/fastest`, bulk-ST and stream-mt8. Corpus fingerprints: textreal `7b761c83755b8efb`, dll100 `5ef484e5138aa800`, jsonreal `bd4618ad550291b3`, json `7630a167b1692a09`. The fixed-cut bytes at 128 KiB reproduce the R140 census line: json.best 4,635,395 (census 4,635,399), json.fastest 5,232,221 (5,232,225), jsonreal.l9 2,829,985 (2,829,989), textreal.l9 10,388,175 (10,388,179).

**Frame bytes against the fixed cut.** The two adaptive columns are percent against the fixed cut at the same cap, negative = smaller; every cell is one deterministic encode. `x` in the wall table is our time over the fixed-cut arm's time in the same round, so `x > 1` is the arm's deficit.

| cell | 32 KiB fixed B | loc % | hist % | 128 KiB fixed B | loc % | hist % | 256 KiB fixed B | loc % | hist % |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| textreal.l6 | 11,050,597 | -0.000 | -0.003 | 11,001,814 | -0.006 | -0.006 | 10,994,016 | -0.001 | -0.004 |
| textreal.l9 | 10,438,319 | -0.004 | -0.004 | 10,388,175 | -0.006 | -0.007 | 10,382,747 | -0.005 | -0.010 |
| textreal.l13 | 10,120,610 | -0.002 | -0.001 | 10,066,586 | -0.002 | -0.004 | 10,060,115 | -0.005 | -0.005 |
| dll100.l9 | 19,721,178 | -0.215 | -0.261 | 19,570,844 | -0.188 | -0.214 | unframeable | - | - |
| dll100.best | 19,613,382 | -0.242 | -0.291 | 19,577,206 | -0.542 | -0.550 | unframeable | - | - |
| jsonreal.l9 | 2,880,381 | +0.001 | +0.008 | 2,829,985 | +0.022 | +0.037 | 2,824,174 | -0.061 | -0.022 |
| json.best | 4,685,426 | +0.000 | +0.000 | 4,635,395 | +0.000 | +0.001 | 4,630,076 | +0.003 | +0.002 |
| json.fastest | 5,266,253 | +0.021 | +0.015 | 5,232,221 | -0.001 | -0.012 | 5,227,640 | +0.004 | +0.003 |

Stream-mt8 tracks bulk within 0.01 points on every cell: dll100.l9 and best read -0.210/-0.256 and -0.252/-0.298 at 32 KiB, -0.209/-0.210 and -0.538/-0.540 at 128 KiB, and json.fastest -0.009/-0.010 at 32 and -0.001/+0.002 at 128.

**Wall.** Interleaved same-process medians, arm over fixed cut in the same round. `json.fastest` is the wall-sensitive control; the instruction column is the whole-process `perf stat` delta at the 128 KiB cap, which is the load-immune form of the same price.

| cell | 32 KiB loc x | 32 KiB hist x | 128 KiB loc x | 128 KiB hist x | instructions loc | instructions hist |
|---|---:|---:|---:|---:|---:|---:|
| textreal.l6 | - | - | 1.05 | 1.07 | +4.1% | +4.0% |
| textreal.l9 | - | - | 1.09 | 0.97 | +3.4% | +4.7% |
| textreal.l13 | - | - | 0.97 | 1.02 | +4.1% | +4.2% |
| dll100.l9 | 1.12 | 1.26 | 0.99 | 0.99 | +5.6% | +6.0% |
| dll100.best | 0.97 | 1.00 | 1.09 | 1.00 | +4.2% | +5.6% |
| jsonreal.l9 | - | - | 1.12 | 1.10 | +11.5% | +7.5% |
| json.best | 1.03 | 1.06 | 1.06 | 0.98 | +4.9% | +7.4% |
| json.fastest | 1.34 | 1.43 | 1.24 | 1.36 | +4.7% | +7.2% |

**Verdict: the fixed cut stays, and the one surviving gain is not dominated-free.** Prose and json are flat: textreal moves 0.00% to 0.01% and json 0.00% to 0.01% at 128 KiB, jsonreal loses 0.02% to 0.04%, so those rules are refused at any wall. Dll100 is the only shape that moves, -0.19% at L9 and -0.54% at best at 128 KiB, and the gain survives the ladder test: no level reaches those sizes, because dll100's L10 through L12 are 23.07, 23.01 and 22.97 MB against L9's 19.57 MB and L13 (best) is 19,577,206 B, 0.03% larger at about 2x the wall, so the ladder is non-monotone there and the arm is the only measured way to that size. What it costs is the verdict: 4% to 6% of encode instructions on every shape, 12% to 26% of wall at the 32 KiB cap on dll100.l9, and 24% to 36% on json.fastest; in throughput the dll100.l9 bulk cell reads about 4 MiB/s slower (103 to 99 against 114 MiB/s) and json.fastest 665 to 503-539 MiB/s. That is 0.2% to 0.54% of density for a 4% to 36% wall tax, 10 to 100 times below an adjacent ladder step's size delta, and it is not dominated-free. The 32 KiB grid is dominated outright: the rules recover at most 0.29% of the 0.7% to 1.7% that grid already loses to the 128 KiB cut. The 256 KiB cap is not a legal control at all: dll100 hits the ML ladder's 131,074-byte unreachable match and every surviving frame fails the decoder's block cap, so the above-cap density readings (+0.05% to +0.12% on json) price a frame that cannot exist. The recorded recommendation is the fixed 128 KiB cut; the operator decision is filed as todograph `r147-block-boundary-decision`.

Reproduction. The unlanded measurement diff is `zstdx-targets/r147-bs/r147-blocksplit.patch`, measured binary `zstdx-targets/r147-bs/build/release/zstdx-bench` on base `ec9bdfa2`. Build with `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-bs/build cargo build --release -j 4 -p zstdx-bench`; sizes `env ZSTDX_BLOCK_CAP=<32768|131072|262144> ZSTDX_SPLIT_RULE=<unset|locality|hist> zstdx-bench blocksplit --mode <bulk-st|stream-mt8> --cap <cap> --rounds 0`; wall `blocksplit --mode <mode> --cap <cap> --rounds 3 --only <payload>`; instruction pricing `perf stat -e instructions -x, -- env ZSTDX_BLOCK_CAP=131072 zstdx-bench blocksplit --one --mode bulk-st --only <payload> --tag <tag>`. Logs `r147-bs/size-grid.txt`, `size-256-small.txt`, `ab-32.txt`, `ab-bulk-128.txt`, `instr-cell-128.txt`, `dll100-ladder-size.txt`. Every frame here decodes only where the table says `ok`; the landing gate (`dump --all-levels`, `dump --stream --all-levels`, `parity --cases 1000 --mt 2,4`) is not owed because nothing is proposed for landing.

## The ladder's rung-by-rung table against libzstd, and the domination verdict (R147, domination)

The ladder spans levels 1 to 22 and every rung was hand-tuned at some point, so a rung that another rung reaches at least as densely and at least as fast is dead weight in the product: a caller who picks it gets a strictly worse deal and the curve's shape misleads every downstream reading. This pass measures every rung against libzstd at the same numeric level on the five payloads and answers the domination question on that grid. **The `x` column is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.** `ratio` is raw bytes over frame bytes, and `d%` is our ratio's sign at the paired libzstd rung, positive = denser than libzstd.

**Method.** One `matrix --mode enc-st --full-ladder` pass per payload on base `20d0ee9d`, interleaved A/B medians (2 samples per side), `--parallel 4 --budget-ms 20`, corpora in `bench/corpus` plus `bench/big/dll100.raw`; both arms at the same numeric level with checksums off. The `--parallel 4` pool inflates the absolute MiB/s on deep cells about twofold against a serial reading (an isolated `textreal.l13` control at `--parallel 1` reads 13 MiB/s and x1.185 against the 7 MiB/s and x1.126 below), so the MiB/s columns order rungs within this pass and are not serial throughput. Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`. The five named cells ran first; `dll100` levels 17-22 were measured separately on base `71bb2882` with the same recipe at `--parallel 1 --budget-ms 20` in one-rung serial exclusive-lock holds (rows 17-22 therefore carry serial throughput while the rest of the `dll100` column is the parallel-4 pass; ordering within the deep rows is serial throughout).

**The table.**

| payload | level | ruz ratio | zstd ratio | d% | ruz MiB/s | zstd MiB/s | x |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal | l1 | 2.47 | 2.45 | +0.82% | 291 | 453 | 1.557 |
| textreal | l2 | 2.58 | 2.67 | -3.37% | 258 | 333 | 1.287 |
| textreal | l3 | 2.82 | 2.82 | +0.00% | 233 | 258 | 1.106 |
| textreal | l4 | 2.88 | 2.88 | +0.00% | 209 | 233 | 1.115 |
| textreal | l5 | 2.95 | 2.97 | -0.67% | 135 | 154 | 1.144 |
| textreal | l6 | 3.05 | 3.06 | -0.33% | 91 | 111 | 1.222 |
| textreal | l7 | 3.11 | 3.12 | -0.32% | 70 | 93 | 1.335 |
| textreal | l8 | 3.15 | 3.16 | -0.32% | 54 | 74 | 1.362 |
| textreal | l9 | 3.23 | 3.21 | +0.62% | 47 | 66 | 1.400 |
| textreal | l10 | 3.23 | 3.26 | -0.92% | 39 | 48 | 1.241 |
| textreal | l11 | 3.25 | 3.28 | -0.91% | 35 | 31 | 0.885 |
| textreal | l12 | 3.27 | 3.29 | -0.61% | 29 | 25 | 0.860 |
| textreal | l13 | 3.33 | 3.33 | +0.00% | 7 | 8 | 1.126 |
| textreal | l14 | 3.35 | 3.35 | +0.00% | 6 | 7 | 1.165 |
| textreal | l15 | 3.36 | 3.39 | -0.88% | 6 | 5 | 0.833 |
| textreal | l16 | 3.54 | 3.51 | +0.85% | 4 | 4 | 1.156 |
| textreal | l17 | 3.57 | 3.59 | -0.56% | 4 | 3 | 0.828 |
| textreal | l18 | 3.68 | 3.64 | +1.10% | 2 | 3 | 1.184 |
| textreal | l19 | 3.68 | 3.68 | +0.00% | 2 | 2 | 1.062 |
| textreal | l20 | 3.72 | 3.77 | -1.33% | 2 | 2 | 0.978 |
| textreal | l21 | 3.77 | 3.78 | -0.26% | 2 | 2 | 0.964 |
| textreal | l22 | 3.77 | 3.78 | -0.26% | 2 | 2 | 1.034 |
| text | l1 | 3.60 | 3.51 | +2.56% | 331 | 484 | 1.462 |
| text | l2 | 3.71 | 3.73 | -0.54% | 315 | 394 | 1.249 |
| text | l3 | 4.00 | 4.00 | +0.00% | 321 | 338 | 1.052 |
| text | l4 | 4.05 | 4.04 | +0.25% | 303 | 316 | 1.042 |
| text | l5 | 4.29 | 4.32 | -0.69% | 170 | 191 | 1.121 |
| text | l6 | 4.50 | 4.51 | -0.22% | 113 | 138 | 1.222 |
| text | l7 | 4.61 | 4.63 | -0.43% | 90 | 115 | 1.271 |
| text | l8 | 4.68 | 4.70 | -0.43% | 69 | 91 | 1.316 |
| text | l9 | 52.23 | 52.40 | -0.32% | 816 | 733 | 0.903 |
| text | l10 | 52.84 | 53.05 | -0.40% | 591 | 579 | 1.004 |
| text | l11 | 53.23 | 53.49 | -0.49% | 484 | 454 | 0.911 |
| text | l12 | 53.31 | 53.51 | -0.37% | 440 | 342 | 0.785 |
| text | l13 | 54.06 | 54.17 | -0.20% | 146 | 159 | 1.096 |
| text | l14 | 54.57 | 54.71 | -0.26% | 100 | 125 | 1.253 |
| text | l15 | 54.78 | 55.00 | -0.40% | 83 | 112 | 1.350 |
| text | l16 | 58.19 | 58.25 | -0.10% | 89 | 75 | 0.841 |
| text | l17 | 58.28 | 58.68 | -0.68% | 89 | 66 | 0.741 |
| text | l18 | 59.13 | 59.11 | +0.03% | 58 | 53 | 0.913 |
| text | l19 | 59.23 | 59.21 | +0.03% | 54 | 48 | 0.903 |
| text | l20 | 59.23 | 59.21 | +0.03% | 47 | 41 | 0.884 |
| text | l21 | 59.23 | 59.21 | +0.03% | 47 | 46 | 0.970 |
| text | l22 | 59.23 | 59.21 | +0.03% | 50 | 41 | 0.806 |
| jsonreal | l1 | 7.94 | 7.89 | +0.63% | 890 | 1108 | 1.245 |
| jsonreal | l2 | 8.06 | 8.35 | -3.47% | 847 | 915 | 1.077 |
| jsonreal | l3 | 9.11 | 9.09 | +0.22% | 667 | 814 | 1.212 |
| jsonreal | l4 | 9.15 | 9.13 | +0.22% | 609 | 755 | 1.225 |
| jsonreal | l5 | 9.63 | 9.56 | +0.73% | 349 | 364 | 1.044 |
| jsonreal | l6 | 10.02 | 9.89 | +1.31% | 255 | 290 | 1.139 |
| jsonreal | l7 | 10.17 | 10.02 | +1.50% | 218 | 237 | 1.090 |
| jsonreal | l8 | 10.27 | 10.18 | +0.88% | 180 | 192 | 1.070 |
| jsonreal | l9 | 11.86 | 10.69 | +10.94% | 178 | 175 | 0.983 |
| jsonreal | l10 | 10.97 | 10.76 | +1.95% | 130 | 134 | 1.031 |
| jsonreal | l11 | 10.99 | 10.79 | +1.85% | 127 | 105 | 0.826 |
| jsonreal | l12 | 11.00 | 10.80 | +1.85% | 97 | 83 | 0.850 |
| jsonreal | l13 | 11.67 | 10.81 | +7.96% | 36 | 36 | 1.003 |
| jsonreal | l14 | 11.70 | 10.88 | +7.54% | 30 | 26 | 0.870 |
| jsonreal | l15 | 11.69 | 10.97 | +6.56% | 23 | 17 | 0.722 |
| jsonreal | l16 | 11.31 | 11.22 | +0.80% | 14 | 15 | 1.090 |
| jsonreal | l17 | 12.16 | 12.19 | -0.25% | 11 | 10 | 0.907 |
| jsonreal | l18 | 12.33 | 12.27 | +0.49% | 7 | 8 | 1.254 |
| jsonreal | l19 | 12.75 | 12.76 | -0.08% | 7 | 6 | 0.890 |
| jsonreal | l20 | 13.25 | 13.57 | -2.36% | 6 | 5 | 0.871 |
| jsonreal | l21 | 13.55 | 13.60 | -0.37% | 6 | 4 | 0.756 |
| jsonreal | l22 | 13.56 | 13.61 | -0.37% | 6 | 3 | 0.572 |
| json | l1 | 6.41 | 6.11 | +4.91% | 658 | 810 | 1.224 |
| json | l2 | 6.39 | 5.73 | +11.52% | 566 | 614 | 1.062 |
| json | l3 | 5.30 | 5.29 | +0.19% | 426 | 461 | 1.084 |
| json | l4 | 5.29 | 5.28 | +0.19% | 397 | 428 | 1.093 |
| json | l5 | 5.89 | 5.57 | +5.75% | 235 | 251 | 1.071 |
| json | l6 | 6.67 | 5.76 | +15.80% | 176 | 182 | 1.040 |
| json | l7 | 6.75 | 5.84 | +15.58% | 141 | 151 | 1.070 |
| json | l8 | 7.17 | 5.99 | +19.70% | 114 | 118 | 1.032 |
| json | l9 | 7.20 | 5.95 | +21.01% | 121 | 107 | 0.886 |
| json | l10 | 7.18 | 6.03 | +19.07% | 66 | 74 | 1.130 |
| json | l11 | 7.25 | 6.08 | +19.24% | 50 | 48 | 0.953 |
| json | l12 | 7.25 | 6.08 | +19.24% | 46 | 42 | 0.911 |
| json | l13 | 7.24 | 6.10 | +18.69% | 62 | 22 | 0.359 |
| json | l14 | 7.24 | 6.13 | +18.11% | 56 | 16 | 0.284 |
| json | l15 | 7.24 | 6.16 | +17.53% | 60 | 10 | 0.167 |
| json | l16 | 7.30 | 7.10 | +2.82% | 6 | 7 | 1.087 |
| json | l17 | 7.48 | 7.49 | -0.13% | 5 | 4 | 0.787 |
| json | l18 | 7.42 | 7.42 | +0.00% | 3 | 3 | 1.069 |
| json | l19 | 7.42 | 7.42 | +0.00% | 3 | 3 | 0.974 |
| json | l20 | 7.42 | 7.41 | +0.13% | 2 | 2 | 0.810 |
| json | l21 | 7.41 | 7.41 | +0.00% | 2 | 2 | 0.942 |
| json | l22 | 7.41 | 7.41 | +0.00% | 1 | 1 | 0.633 |
| dll100 | l1 | 4.36 | 2.19 | +99.09% | 460 | 514 | 1.119 |
| dll100 | l2 | 4.44 | 2.40 | +85.00% | 435 | 412 | 0.946 |
| dll100 | l3 | 4.98 | 3.40 | +46.47% | 376 | 409 | 1.088 |
| dll100 | l4 | 5.04 | 3.54 | +42.37% | 331 | 376 | 1.137 |
| dll100 | l5 | 3.60 | 3.50 | +2.86% | 198 | 223 | 1.123 |
| dll100 | l6 | 3.70 | 3.77 | -1.86% | 155 | 173 | 1.122 |
| dll100 | l7 | 3.75 | 3.82 | -1.83% | 113 | 144 | 1.274 |
| dll100 | l8 | 3.77 | 3.84 | -1.82% | 95 | 114 | 1.205 |
| dll100 | l9 | 5.36 | 4.62 | +16.02% | 109 | 132 | 1.205 |
| dll100 | l10 | 4.55 | 4.65 | -2.15% | 76 | 83 | 1.094 |
| dll100 | l11 | 4.56 | 4.66 | -2.15% | 70 | 54 | 0.771 |
| dll100 | l12 | 4.57 | 4.66 | -1.93% | 57 | 52 | 0.905 |
| dll100 | l13 | 5.36 | 4.67 | +14.78% | 20 | 22 | 1.087 |
| dll100 | l14 | 5.37 | 4.68 | +14.74% | 18 | 19 | 1.047 |
| dll100 | l15 | 5.38 | 4.70 | +14.47% | 16 | 14 | 0.862 |
| dll100 | l16 | 6.02 | 4.84 | +24.38% | 10 | 12 | 1.155 |
| dll100 | l17 | 6.03 | 5.06 | +19.15% | 16 | 14 | 0.857 |
| dll100 | l18 | 6.31 | 5.26 | +20.01% | 10 | 10 | 0.998 |
| dll100 | l19 | 6.32 | 5.28 | +19.85% | 9 | 9 | 0.946 |
| dll100 | l20 | 5.48 | 5.57 | -1.72% | 9 | 8 | 0.859 |
| dll100 | l21 | 5.57 | 6.35 | -12.23% | 9 | 7 | 0.810 |
| dll100 | l22 | 6.32 | 6.37 | -0.79% | 9 | 5 | 0.610 |

**Rung by rung against libzstd.** Denser than the paired libzstd rung on levels 1, 9, 16 and 18 of `textreal`; 1, 4 and 18-22 of `text`; 1, 3-16 and 18 of `jsonreal`; 1-16 and 20 of `json`; 1-5, 9, 13-16 and 17-19 of `dll100`. Faster (x below 1) on 11, 12, 15, 17, 20 and 21 of `textreal`; 9, 11, 12 and 16-22 of `text`; 9, 11, 12, 14, 15 and 17-22 of `jsonreal`; 9, 11-15 and 17-22 of `json`; 2, 11, 12, 15 and 17-22 of `dll100`. Both denser and faster on no `textreal` rung, on `text` 18-22, on `jsonreal` 9, 11, 12, 14 and 15, on `json` 9, 11-15 and 20, and on `dll100` 2, 15 and 17-19. The two real axes are the weak side of the ladder's density: `textreal` is denser than libzstd on four rungs and never on both axes, and `dll100` loses the ratio on rows 6-8 and 10-12 by 0.6% to 3.5% while winning it on 1-5, 9 and 13-16; rows 20-22 return to a sparser frame against libzstd's long-range rows (l20 -1.72%, l21 -12.23%, l22 -0.79%) after the W26+LDM rows 13-19.

**Domination verdict: no rung qualifies on the complete five-payload grid, and nothing is remapped.** A rung counts as dominated only where one other rung is at least as dense on every payload and at least as fast on every payload; the check now covers all 22 rungs on all five payloads, the deep `dll100` rows included. The pairs closest to it, each refused for one axis, are the round's near-misses:

- `l9` against `l8`: `l9` is denser on all five and faster on `text` (816 against 69 MiB/s in the parallel-4 pass), `json` (121 against 114), `dll100` (109 against 95) and `jsonreal` (178 against 180), but slower on `textreal` (47 against 54). The serial confirmation on base `71bb2882` (`prof enc <level> 1`, five alternating rounds per payload, medians: `textreal` l8 10,647,379 B 0.449 s against l9 10,388,175 B 0.457 s; `text` 7,168,530 B 0.361 s against 642,448 B 0.036 s; `jsonreal` 3,265,813 B 0.149 s against 2,829,985 B 0.132 s; `json` 4,680,387 B 0.239 s against 4,661,008 B 0.197 s; `dll100` 27,844,726 B 0.792 s against 19,570,844 B 0.562 s) keeps the sign: `l9` reads 0.10x, 0.90x, 0.82x and 0.71x `l8`'s wall on `text`, `jsonreal`, `json` and `dll100`, and 1.022x on `textreal` (per-round ratio 1.004 to 1.029, both alternating orders over 1.0). Refused: the speed edge fails on `textreal`, and the serial gap is real rather than parallel-4 noise.
- `l10` against `l9`: `l10` is the denser and slower rung on `text` alone; it loses ratio to `l9` on `textreal` (+0.01% of frame), `jsonreal` (+8.1%), `json` (+0.28%) and `dll100` (+17.9%), where `l9`'s chain plus LDM is the far-class source. Refused: a remap would move `text` the wrong way.
- `l15` against `l14`: `l15` is denser on four payloads but `l14` is denser on `jsonreal` (2,868,143 against 2,870,249 B) and faster on all five. Refused: the density edge fails on `jsonreal`.
- `l3` against `l2`: `l2` is faster on all five and denser on `json` (6.39 against 5.30); `l3` is denser on the other four. Refused: `json` inverts, mirroring libzstd's own json inversion at these rows.
- `l16` against `l15`: `l16` is denser on four payloads and faster on `text` (89 against 83 MiB/s) but sparser on `jsonreal` (11.31 against 11.69). Refused.
- `l18` against `l19`: `l19` is at least as dense as `l18` on the four 32 MiB rows at the table's two-decimal resolution and denser on `dll100` (16,584,145 against 16,611,509 B), but `l18` is faster on `text` (58 against 54 MiB/s) and on `dll100` (10 against 9); R135's exact bytes also put `l18` 274 B denser on `json` (4,519,168 against 4,519,442), so the density edge is not strict there either. Refused.
- `l17` against `l16`: `l17` is denser on all five (the 32 MiB rows 3.57/58.28/12.16/7.48 against 3.54/58.19/11.31/7.30, `dll100` 17,398,450 against 17,411,922 B) but slower on `jsonreal` (11 against 14 MiB/s) and `json` (5 against 6), and the `dll100` wall cells use different protocols. Refused.
- `l22` against `l21`: `l22` is at least as dense on all five at the table's resolution (`jsonreal` 13.56 against 13.55, `dll100` 6.32 against 5.57, the other three ties inside rounding) but slower on `json` (1 against 2 MiB/s), where both sit at the pass's resolution floor. Refused.
- `l9` against `l1`: `l9` is denser on all five and faster on `text` (816 against 331), while `l1` is faster on the other four by 2x to 12x. Refused.

**Payload-only domination pockets** (not rung domination, recorded because they shape the curve): `textreal` l9 is both denser (10,388,175 against 10,389,120 B) and faster (47 against 39 MiB/s) than l10; `json` l2 is both denser (6.39 against 5.30) and faster (566 against 426) than l3; `jsonreal` l9 is denser (2,829,985 against 2,876,056 B) and 5x faster than l13, the R146 finding reproduced here; `json` l13-l15 are one flat plateau at 7.24 (4,635,395 B, the store gate's frame) where libzstd keeps gaining, so their x crashes to 0.17-0.36 without a ratio gain. `text` l19-l22 sit within 24 B of each other with l22 reading 50 against l21's 47 MiB/s, which is below this pass's speed resolution and not a domination claim.

**Deep rows and the serial l8/l9 confirmation (R152).** The six deep `dll100` rows were measured one rung per serial exclusive-lock hold with the recorded recipe (release binary on base `71bb2882`, `matrix --mode enc-st --full-ladder --level <rung> --shape zeros --file bench/big/dll100.raw --parallel 1 --budget-ms 20`, checksums off, interleaved A/B medians, 2 rounds per side). `l17`-`l19` are the dense rungs against libzstd (+19.15, +20.01 and +19.85 percent at x0.857, 0.998 and 0.946); `l20` and `l21` are 15 and 13 percent sparser than `l19` (19,144,802 and 18,825,120 against 16,584,145 B) at x0.859 and 0.810, and `l22` returns to `l19`'s density (16,585,226 B, 1,081 B sparser) at x0.610 against libzstd's much slower l22 (libzstd's wall is 1.6x ours). With those six rows folded in, the domination check over all five payloads finds no dominated rung: `l19` cannot take `l18` (slower on `text` and `dll100`), `l22` cannot take `l21` (slower on `json`), and no other pair is at least as dense and at least as fast on every payload. The serial `l8`/`l9` confirmation above also rejects that pair on `textreal`'s wall. **Verdict: no rung is remapped and the `LEVEL_PARAMS` ladder is unchanged; the item is closed.**

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-dm/build cargo build --release -j 4 -p zstdx-bench`, then one `zstdx-bench matrix --mode enc-st --full-ladder --shape <shape> --parallel 4 --budget-ms 20` per 32 MiB payload; for `dll100` levels 17-22 one serial hold per rung, `flock -x /tmp/myflock.lock -c 'timeout 170 ./target/release/zstdx-bench matrix --mode enc-st --full-ladder --level <rung> --shape zeros --file bench/big/dll100.raw --parallel 1 --budget-ms 20'` on base `71bb2882`. Logs `bench/scratch/r147-dm/{textreal,text,jsonreal,json,dll100-a,dll100-b}.log` and `bench/scratch/r152-ladder/dll100-l17.log` through `dll100-l22.log`; the serial l8/l9 confirmation is `prof enc <level> 1` in five alternating rounds per payload, log `bench/scratch/r152-ladder/l8l9.log`. No tree change is proposed, so the frame gate is not owed.

## The entropy stage's two heuristics against their block oracles (R147, entropy)

Every block picks one FSE table per sequence channel (ll, of, ml) from the four modes the format allows — predefined, a single-code RLE table, the previous block's table, or a fresh normalized table — and its literals pick a section mode and a stream count. Both decisions are heuristics that had never been compared with the block's own best legal option. This round measured both gaps and refused the search they could justify: the total gap is 0.016 percent of frame bytes at its worst and six times under the 0.1 percent bar. No release byte moved; the reading is a `scan_census` counter pair.

**Method.** `crates/zstdx/src/encoding/block_enc/compressed.rs` grows a feature-gated `table_oracle` module. For each sequence section it rebuilds the three histograms, takes the shipped mode set from `choose_tables_fast`, then prices one channel swap at a time by writing the section's real `encode_seqnum`, mode byte, table descriptions and `encode_sequences` into a pooled buffer, so the reading is the section's measured bits and not an entropy estimate. The candidates are exactly the format's modes: the predefined table where it covers the histogram, the RLE table where one code covers the block, the previous table where it can encode every live code, and a fresh normalized table built from the same histogram. Each channel carries its own description and transition bits, so the best candidate against the shipped other two is the block's per-channel oracle and the sum is the block gap. The module asserts that its shipped-mode measurement equals the bits the production section then writes on every block, so the reading is the encoder's exact section size rather than an estimate. The FSE accuracy log is not a candidate dimension: every mode shares the build's `optimal_table_log`, and no symbol-to-state assignment moves a stream bit. `compress_literals` grows the literal counterpart: whenever a section in the 256..1023-literal band takes the stock four-stream form, the counter prices the one-stream form on the same table.

**The table choice's gap.** Bits over one deterministic encode per cell, the heuristic's modes against the per-channel argmin, and the same gap as a share of the frame. One bulk single-thread pass, checksums off, `prof enc <level> 1`; the `gap/block` reads 0.09 to 51.7 bits.

<!-- prettier-ignore -->
| cell | frame B | table gap bits | gap B | % of frame |
|---|---|---:|---:|---:|
| textreal.l6 | 11,001,814 | 13,224 | 1,653 | 0.0150 |
| textreal.l9 | 10,388,175 | 8,392 | 1,049 | 0.0101 |
| textreal.l13 | 10,066,586 | 5,224 | 653 | 0.0065 |
| textreal.l19 | 9,111,221 | 8,520 | 1,065 | 0.0117 |
| text.l6 | 7,458,974 | 1,672 | 209 | 0.0028 |
| text.l9 | 642,448 | 56 | 7 | 0.0011 |
| text.l13 | 620,701 | 24 | 3 | 0.0005 |
| text.l19 | 566,477 | 80 | 10 | 0.0018 |
| json.l6 | 5,033,697 | 752 | 94 | 0.0019 |
| json.l9 | 4,661,008 | 32 | 4 | 0.0001 |
| json.l13 | 4,635,395 | 312 | 39 | 0.0008 |
| json.l19 | 4,519,442 | 80 | 10 | 0.0002 |
| jsonreal.l6 | 3,348,276 | 1,056 | 132 | 0.0039 |
| jsonreal.l9 | 2,829,985 | 664 | 83 | 0.0029 |
| jsonreal.l13 | 2,876,056 | 872 | 109 | 0.0038 |
| jsonreal.l19 | 2,631,253 | 576 | 72 | 0.0027 |
| dll100.l6 | 28,324,150 | 12,632 | 1,579 | 0.0056 |
| dll100.l9 | 19,570,844 | 12,520 | 1,565 | 0.0080 |
| dll100.l13 | 19,577,206 | 1,848 | 231 | 0.0012 |
| dll100.l19 | 16,584,145 | 2,368 | 296 | 0.0018 |

**The literal section's gap.** The mode is an exact argmin by construction: `is_uniform` decides RLE, the entropy bound plus the exact encoded-vs-raw size decides compressed vs raw, and the treeless-vs-fresh compare is the code-length cost plus `desc_len`. The stream count has one free bit, in the 256..1023-literal band where both 10-bit size fields fit the one-stream form; the stock layout takes four streams there for decoder parallelism, which writes a 6-byte jump table and three stream tails the one-stream form does not. Measured on the same cells, 62 to 65 bits per section, with the affected section count in parentheses:

<!-- prettier-ignore -->
| cell | sections | saved bits | saved B | lit % of frame |
|---|---:|---:|---:|---:|
| textreal.l19 | 8 | 496 | 62 | 0.0007 |
| text.l19 | 10 | 624 | 78 | 0.0138 |
| jsonreal.l9 | 1 | 64 | 8 | 0.0003 |
| jsonreal.l13 | 1 | 72 | 9 | 0.0003 |
| jsonreal.l19 | 16 | 1,040 | 130 | 0.0049 |
| dll100.l6 | 175 | 10,792 | 1,349 | 0.0048 |
| dll100.l9 | 152 | 9,296 | 1,162 | 0.0059 |
| dll100.l13 | 2 | 128 | 16 | 0.0001 |
| dll100.l19 | 170 | 10,376 | 1,297 | 0.0078 |

Every other cell has no section in the band and reads zero, and band sections whose four-stream form lost the raw size comparison are not counted (they ship raw and save nothing). Singles above 1,023 literals cannot take the one-stream form at all: their sizes no longer fit the 10-bit fields, and the wide header fixes the four-stream form in the format.

**Verdict: refused, both axes closed.** The worst cell is `text.l19` at 0.0155 percent of frame bytes (table 80 bits plus literal 624), then `textreal.l6` at 0.0150, `dll100.l9` at 0.0139 and `textreal.l19` at 0.0124; the median cell reads under 0.005 percent. That is 5 to 60 times under the 0.1 percent bar, so no search is landed and no wall budget is spent (a search would have had to clear 0.1 percent of frame bytes before a single wall measurement was owed). What closed the table axis is not a standoff but the size of the tie: the three selector arms the frame takes (`Stock` at mult 9, `Greedy` at 7, `Exact`) are each within 51.7 bits of the block argmin, and the alternatives that make up the gap are the description-versus-stream trades the frame-level plan already priced at the frame and lost — forcing a fresh table reads +0.014 to +0.249 percent larger, forcing the previous table wherever it covers up to +1.285 percent, and pricing a fresh table by its measured cost +0.004 to +0.110 percent larger on the twelve cells of that record, because the next block then compares against the stale table the alternative installed. What closed the literal axis is format legality plus exact decisions: the only free bit is the stream count in one size band, and the one-stream form there is a decoder-parallelism trade, not a search — its whole residue is at most 0.0078 percent and it belongs to the operator as `r147-literal-stream-count-band`.

**Named cells against the shipped arm.** Both arms are the same tree, so every named cell is byte-identical by construction and the 120-cell ratio differential between the arms is 0.000 percent; the shipped sweep on this tree reads geo-mean +4.03 percent over libzstd with its worst cell `text.opt.stream-mt` at -0.71 percent (163.8 s at parallel 4, mt-workers 4, the current corpus generation). The shipped frames read `textreal.l6` 11,001,814 B, `textreal.l9` 10,388,175, `textreal.l13` 10,066,586, `textreal.l19` 9,111,221, `text.l9` 642,448, `json.l9` 4,661,008, `json.fastest` (level 1) 5,232,221, `jsonreal.l9` 2,829,985, `dll100.l9` 19,570,844 and `dll100.best` (level 13) 19,577,206. Stream cells are covered by the byte gate below rather than re-encoded here. No `AbReport` wall ratio exists because nothing rides the release path.

Byte legality. The oracle and the literal counter are `scan_census` code and write no release byte; the census-armed build is diff-empty against the default build of the same tree over the 98-frame `dump --all-levels` bulk ladder and the 392-frame `dump --stream --all-levels` grid, both in one shared hold. `cargo test -p zstdx --lib encoding::` passes 189 tests.

Reproduction. `CARGO_TARGET_DIR=/root/programs/fork/zstdx-targets/r147-en/build-census cargo build --release -j 4 -p zstdx-bench --features scan_census`, then `zstdx-bench prof enc <6|9|13|19> 1 bench/corpus/<shape>.raw` and `... bench/big/dll100.raw`, which print `census tab:` and `census litband:` beside the existing block. Corpus fingerprints (FNV-1a over the stored bytes, the harness header's own fold): `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`. The per-cell logs are `tab-oracle-32m.txt` and `tab-oracle-dll100.txt` in `zstdx-targets/r147-en/run/`.

## Level-6 priced scan and offset gate (R151 F)

The level-6 row band's excess over libzstd is instruction volume in the priced scan, not row misses. At `row(H19, r4, W21, 8, lazy 1)` on 8 MiB of `textreal.raw`, callgrind reads 1,418M instructions for this crate and 1,159M for libzstd. This crate's row machinery sums to 842M: search 424M, mask 60M, insert 63M, entry pack 44M, hash 63M, row base 35M, head 23M, prefetch 15M, extend 89M, word load 17M, ramp gate 8M. libzstd's `ZSTD_RowFindBestMatch` reads 869M and already includes its catch-up insert loop. The excess sits in the scan and selection body, 460M against `ZSTD_compressBlock_lazy_row`'s 148M: scan loop 230M, `RowEmit::emit` 55M, pack and push 40M, `price.rs` 100M (`lit_value` 48M, `pays_for_offset_lit` 40M, `price_of` 12M), rep1 21M. This crate's `encode_sequences` is cheaper, 68M against 90M. On four 32 MiB `textreal.l6` encodes, the base runs IPC 3.08 against libzstd's 3.10 (the candidate 2.95), both run about 80.7M branch misses, and L1d load misses stay level (385.5M base, 386.3M candidate, 376.2M libzstd), while total instructions read 22.796G against libzstd's 18.547G.

Two byte-identical changes cut that instruction volume. The walk clamps every literal code length to six bits before comparing, so the row scan builds `lit_clamp[i] = lit_lens[i].min(6)` once per block and `lit_value_clamped` reads it through one `load_le32` byte split and `(s * len) >> 2` in place of four per-byte loads, four min compares and a signed division; every candidate is at least `MIN_MATCH` long, so the four bytes stay inside the window, and the clamped sum and length are non-negative. `pays_for_offset_lit` now accepts early when `ml >= price`: every literal length is at least one bit (the feedback maps zero-length symbols to 11 and the probe clamps to 1..11), so `cost >= k` makes `cost * ml >= price * k` when `ml >= price`. It also runs the six- and five-byte forms straight-line, which removes the dynamic bound and trip test; `row_insert` reads the head byte through `usize::from` and the scan clears the lowest set mask bit with `matches &= !(1u64 << age)`. All of these preserve the exact gate value and candidate set.

`perf stat` on four 32 MiB `textreal.l6` encodes moves from 22.796G instructions and 7.390G cycles to 21.385G and 7.252G, -6.2 and -1.9 percent. Position-balanced interleaved A/B runs (six encodes per side per round, mean seconds per encode; negative delta is the candidate faster) confirm the wall and the control cells:

<!-- prettier-ignore -->
| cell | rounds | base | candidate | delta |
|---|---:|---:|---:|---:|
| textreal.l6 | 8 | 2.0872 | 2.0402 | -2.25% |
| jsonreal.l6 | 8 | 0.7254 | 0.7127 | -1.75% |
| text.l6 | 8 | 1.6713 | 1.6406 | -1.84% |
| dll100.l6 (100 MiB) | 6 | 2.5790 | 2.5477 | -1.21% |
| textreal.l9 | 6 | 2.1803 | 2.1387 | -1.91% |

The medians agree (`textreal.l6` 2.0878 to 2.0411, -2.24 percent), and every control cell improves rather than regresses. Bytes are unchanged: `dump --all-levels` over the 98-frame bulk ladder and `dump --all-levels --stream --workers 4` over the 392-frame stream grid both diff empty against the base dumps. Gates: `cargo test -p zstdx -- --test-threads 1` and `cargo test --profile paranoid -p zstdx -- --test-threads 1` pass (642 lib tests plus 2, 14 and 25 tests, one ignored), `cargo clippy --workspace --all-targets` and `cargo clippy -p zstdx --no-default-features --all-targets` exit clean with only the pre-existing stream and mod warnings, and `cargo fmt --all -- --check` is clean.

Reproduction: build `zstdx-bench` in release with `-C debuginfo=2 -C strip=none`, time base and candidate with `perf stat -x, -e instructions,cycles,branch-misses,l1d-load-misses` on `prof enc 6 4 bench/corpus/textreal.raw`, and alternate the two binaries on the cells above. The row-search variants that were measured and refused are recorded in `negative/matchers.md`.

## Row tag mask and candidate admission (R151 T)

The R151 F breakdown left two byte-identical costs in the row band: candidate admission and the row tag mask. Both sit before candidate verification, so their instructions and latency add to every search.

Candidate admission works in the 24-bit wrap domain. The reach test now compares `t = (pos32 - 1 - entry) & POS24_MASK` against `reach`. This admits `d = t + 1` in `[1, reach]` and drops the separate `lea` from the loop; the candidate index is `(idx - 1) - t`. The sentinel test `entry == 0` belongs to `tag == 0` searches because an unwritten row slot is zero and carries tag zero. A written slot whose low 24 bits are zero lies at a 16 MiB wrap and keeps a nonzero tag byte, so the reach compare resolves it like any other entry. The collection loop is instantiated twice and the tag-zero copy keeps the sentinel test.

The x86_64 tag mask compares four lanes per 128-bit chunk as before, then saturates the four 32-bit lane masks to 16-bit and 8-bit lanes in slot order (`packssdw`, `packsswb`) and reads one 16-bit `movemask_epi8` per sixteen entries. The previous form shifted and ORed four 4-bit lane masks through a serial chain. `ROW_LOG` in `[4, 6]` covers one to four groups, and the scalar path keeps the same bit order.

Position-balanced interleaved A/B on 32 MiB cells, mean seconds per encode:

<!-- prettier-ignore -->
| cell | pairs | base | candidate | delta |
|---|---:|---:|---:|---:|
| textreal.l6 | 6 | 0.3377 | 0.3323 | -1.58% |
| textreal.l9 | 6 | 0.5268 | 0.5187 | -1.55% |
| jsonreal.l6 | 2 | 0.1155 | 0.1130 | -2.16% |
| jsonreal.l9 | 2 | 0.1445 | 0.1370 | -5.19% |
| text.l6 | 2 | 0.2705 | 0.2670 | -1.29% |
| text.l9 | 2 | 0.0390 | 0.0375 | -3.85% |
| skewed.l6 | 2 | 0.0135 | 0.0130 | -3.70% |
| skewed.l9 | 2 | 0.0195 | 0.0195 | 0.00% |
| dll100.l6 (100 MiB) | 2 | 0.6235 | 0.6090 | -2.33% |
| dll100.l9 (100 MiB) | 2 | 0.6325 | 0.6080 | -3.87% |
| textreal.l1 | 2 | 0.1070 | 0.1070 | 0.00% |
| textreal.l3 | 2 | 0.1285 | 0.1275 | -0.78% |
| textreal.l13 | 2 | 2.3795 | 2.4025 | +0.97% |

`perf stat` on `prof enc 6 2` and `prof enc 9 2` over `bench/corpus/textreal.raw` reads instructions 10.7135G to 10.4861G (-2.12%) at level 6 and 16.2528G to 15.7680G (-2.98%) at level 9, with branch misses 41.01M to 40.02M and 71.46M to 66.15M. A build with only the admission change read -1.15% and -2.17% instructions, which leaves about -1.0% and -0.8% for the packed mask. Cycles read 3.6796G to 3.6157G (-1.74%) at level 6; the level-9 cycle counter was noisy against its wall result.

Bytes are unchanged: `dump --all-levels` over the 98-frame bulk ladder and `dump --all-levels --stream --workers 4` over the 392-frame stream ladder both diff empty against `zstdx-targets/r151-base`. Gates: `cargo test -p zstdx -- --test-threads 1` and `cargo test --profile paranoid -p zstdx -- --test-threads 1` pass, `cargo clippy --workspace --all-targets` and `cargo clippy -p zstdx --no-default-features --all-targets` exit clean with the pre-existing warnings, and `cargo fmt --all -- --check` is clean.

The round's 2 percent wall bar is not met. The level-6 and level-9 prose cells read -1.58 and -1.55 percent. The remaining gap sits in candidate volume and the scan body, since these changes remove instructions and mask latency without changing the candidate set or the search count. Level 13 reads +0.97 percent while its path does not instantiate the row strategy. Reopen condition: a byte-identical form that reduces row candidate volume or another scan-path instruction stream at the same candidate set.

## Level-1 Fastest steady loop pair-constant split (R151 M)

The R151 re-check priced the 2 percent bar on the Fastest row's prose cells at 7.7 Ir per probed position. The steady pair loop still carried a runtime `pair_len`, because the last iteration of a segment can hold only one position. A steady loop over full pairs (`pos < end - hash_read`) folds `pair_len` to the constant 2, and the single tail position left when a segment ends exactly `HASH_READ` bytes from the cursor moves to an out-of-line cold helper (`fast_scan_tail`). That helper runs once per segment, so the hot loop keeps its footprint and alignment; the earlier in-function epilogue instantiation cost 3 percent of instructions and 7 percent of wall through block displacement.

Folding `pair_len` removes the per-iteration tail test, the second-position store test, the `pair_len` arm of the window-bounded repcode prefilter and the scaled miss step. The steady body also derives `v1` from `v0` shifted one byte, since the hash, the 4-byte prefilter and the `MIN_ML <= 6` fold read at most seven bytes from the second position, derives `pos1` from `pos`, and drops the second position's redundant prefilter window bound.

Callgrind on the 1 MiB `textreal` slice at level 1 reads whole-encode instructions 48.81M to 45.34M (-7.1 percent), branches 4.59M to 4.16M (-9.3), and mispredicts 287.97K to 284.44K. Position-balanced interleaved bulk-ST A/B, level 1, on the 32 MiB corpus payloads:

<!-- prettier-ignore -->
| cell | pairs | passes | base MiB/s | candidate MiB/s | delta |
|---|---:|---:|---:|---:|---:|
| textreal.l1 | 16 | 5 | 289.0 | 302.0 | +4.5% |
| text.l1 | 16 | 5 | 336.5 | 346.0 | +2.8% |
| jsonreal.l1 | 16 | 5 | 892.0 | 913.5 | +2.4% |
| dll100.l1 (100 MiB) | 10 | 2 | 551.5 | 563.5 | +2.2% |
| json.l1 | 10 | 2 | 666.5 | 685.0 | +2.8% |
| skewed.l1 | 10 | 2 | 2633.5 | 2664.0 | +1.2% |
| zeros.l1 | 8 | 40 | 59679.5 | 60178.5 | +0.8% |

The cut converts at about 0.45 percent of wall per percent of instructions on `textreal`. The loop is latency and mispredict bound: its branch misses stay flat at 35.3M on `textreal` while the instruction count falls, and the removed instructions were partly overlapped with the existing stalls.

Bytes are unchanged: `dump --all-levels` over the 98-frame bulk ladder and `dump --all-levels --stream --workers 4` over the 392-frame ladder both diff empty against the pre-change tree.

## Row candidate probe word (R151 lane AA)

The R151 T profile left the row phase-2 beat check at 21.16M Ir. Each candidate compares four bytes at `cand + probe` and `idx + probe`, where `probe = best_len - 3`, so every candidate runs two indexed loads and their address adds.

The candidate loop now carries the probe offset in a window pointer and keeps the incumbent word in a register. Candidate admission is one indexed load at `win + probe + cand` compared against that word. The base and word move only when `extend_match` raises `best_len`: `probe` becomes `best_len - 3`, the base becomes `win + probe`, and the incumbent word reloads at `base + idx`. The block-end break runs before the reload. The compared bytes are unchanged.

The carried word grows `start_matching_row::<4, false, true>` from 0x6914 to 0x6bcf bytes and regresses `dll100.l9` from 0.6052 to 0.6162 s (+1.82 percent) over four pairs. A const `LDM` argument on `row_search` and `row_search_cap` keeps the scalar probe on that instantiation. The other instantiations use the carried word.

Position-balanced interleaved A/B on the final binary, mean seconds per encode:

<!-- prettier-ignore -->
| cell | pairs | base | candidate | delta |
|---|---:|---:|---:|---:|
| textreal.l6 | 4 | 0.3283 | 0.3263 | -0.61% |
| textreal.l9 | 8 | 0.5254 | 0.5135 | -2.26% |
| jsonreal.l6 | 2 | 0.1120 | 0.1125 | +0.45% |
| jsonreal.l9 | 2 | 0.1410 | 0.1380 | -2.13% |
| text.l6 | 2 | 0.2620 | 0.2605 | -0.57% |
| text.l9 | 2 | 0.0385 | 0.0355 | -7.79% |
| skewed.l6 | 2 | 0.0130 | 0.0130 | 0.00% |
| skewed.l9 | 2 | 0.0265 | 0.0245 | -7.55% |
| dll100.l6 (100 MiB) | 2 | 0.6045 | 0.6090 | +0.74% |
| dll100.l9 (100 MiB) | 4 | 0.6242 | 0.6248 | +0.08% |
| textreal.l1 | 4 | 0.1075 | 0.1072 | -0.23% |
| textreal.l3 | 4 | 0.1242 | 0.1245 | +0.20% |
| textreal.l13 | 8 | 2.7076 | 2.6944 | -0.49% |

Level 13 uses eight pairs because the first and second slot of a pair differ by about 3 percent at this encode length. The alternating order cancels that slot effect. The short text and skewed cells quantize to one millisecond, so their percentages carry several percent of timing noise.

`perf stat` on the carried-word build reads instructions 10.4866G to 10.3689G (-1.12 percent) at level 6 and 15.7665G to 15.0094G (-4.80 percent) at level 9 on `textreal`. The final binary keeps the carried-word path for both cells. Branch misses read 40.13M to 40.31M and 66.18M to 66.37M.

Bytes are unchanged: `dump --all-levels --parallel 8` over the 98-frame bulk ladder and `dump --all-levels --stream --workers 4 --parallel 8` over the 392-frame stream grid both diff empty against `zstdx-targets/r151-base`. Gates: `cargo test -p zstdx -- --test-threads 1` and `cargo test --profile paranoid -p zstdx -- --test-threads 1` pass, `cargo clippy --workspace --all-targets` and `cargo clippy -p zstdx --no-default-features --all-targets` exit clean with only the pre-existing warnings, and `cargo fmt --all -- --check` is clean. Reproduction: alternate the two binaries on `prof enc 9 1 bench/corpus/textreal.raw`, `prof enc 6 1 bench/corpus/textreal.raw` and `prof enc 13 1 bench/corpus/textreal.raw`; pin each run to one core.
## Level-1 Fastest covered fill unroll (R151 W)

Lane R priced the covered fill at 21.4 percent of `textreal.l1` branch-miss samples. `insert_covered_fast` still spent one branch per inserted position: the dense path peeled the odd tail behind `(end - p) & 1` before its pair loop, and the strided path stepped one stride-2 write per iteration. Lane W unrolls both writes and moves the remainder to one tail store.

The strided loop writes `p` and `p + 2` per iteration and advances `p` by four. Its tail repeats `p` when `p < end`, otherwise repeats `p - 2`, so an even count repeats the final store with the same slot and value. The dense loop runs while `p + 1 < end` and then writes `end - 1` unconditionally: that is the unpaired last position on an odd span and a repeat of the pair's final store on an even span. The insert sequence therefore leaves the same table state, and the `--all-levels` bulk and stream dumps are byte-identical.

`perf stat -x, -e cycles,instructions,branch-misses,branches` over sixteen level-1 encodes per cell reads:

<!-- prettier-ignore -->
| cell | cycles base -> cand | instructions base -> cand | branch misses base -> cand |
|---|---:|---:|---:|
| textreal.raw | 573.7M -> 558.4M (-2.7%) | 1,510.8M -> 1,532.3M (+1.4%) | 6.872M -> 6.233M (-9.3%) |
| text.raw | 497.4M -> 492.7M (-1.0%) | 1,258.4M -> 1,280.3M (+1.7%) | 6.990M -> 6.075M (-13.1%) |
| json.raw | 254.6M -> 250.7M (-1.5%) | 928.9M -> 944.6M (+1.7%) | 1.890M -> 1.735M (-8.2%) |
| jsonreal.raw | 190.6M -> 186.8M (-2.0%) | 512.0M -> 518.1M (+1.2%) | 2.229M -> 1.997M (-10.4%) |

The extra instruction per pair buys a branch-miss cut of 8 to 13 percent. Position-balanced interleaved A/B runs on the release binaries:

<!-- prettier-ignore -->
| cell | rounds | base MiB/s | cand MiB/s | delta mean | delta median |
|---|---:|---:|---:|---:|---:|
| textreal.l1 | 12 | 297.8 | 305.7 | +2.67% | +2.67% |
| text.l1 | 12 | 343.9 | 351.2 | +2.14% | +2.04% |
| jsonreal.l1 | 10 | 917.7 | 931.5 | +1.50% | +1.53% |
| json.l1 | 12 | 689.0 | 687.4 | -0.22% | -0.36% |
| skewed.l1 | 10 | 2766.7 | 2782.4 | +0.58% | +0.32% |
| zeros.l1 | 10 | 61161.7 | 63577.7 | +4.28% | +1.96% |
| dll100.l1 | 8 | 571.0 | 575.2 | +0.75% | +0.87% |
| json.l3 | 6 | 452.7 | 456.0 | +0.76% | +0.67% |
| json.l6 | 6 | 179.8 | 179.8 | 0.00% | 0.00% |
| text.l6 | 6 | 118.3 | 119.2 | +0.71% | +0.85% |
| json.l9 | 6 | 156.3 | 156.0 | -0.20% | -0.64% |
| json.l13 | 6 | 84.2 | 83.3 | -0.98% | 0.00% |

Gates: `dump --all-levels` over the 98-frame bulk ladder and `dump --stream --all-levels --workers 4` over the 392-frame ladder both diff empty against the lane baseline; `cargo test -p zstdx -- --test-threads 1` and `cargo test --profile paranoid -p zstdx -- --test-threads 1` exit zero; `cargo clippy --workspace --all-targets` and `cargo clippy -p zstdx --no-default-features --all-targets` exit zero with the pre-existing warnings; `cargo fmt --all -- --check` is clean.

Reproduce by building `zstdx-bench` at `c0984d23` and on this commit, then alternating `prof enc 1 4 bench/corpus/<shape>.raw` (eight iterations for `zeros` and `dll100` uses two on the 100 MiB file).

## Level-1 extend's 16-byte SSE2 chunk (R151 AH)

Lane R priced the forward extend's 8-byte word loop at 1.877M mispredicts on `textreal.l1` and 1.154M on `jsonreal.l1`, with the first test's `p(ml >= 8)` entropy at about 45 and 78 percent. It left the chunk width as a reopen condition because a wider first chunk had to cost the under-8 run nothing. This change answers the sub-16 run in one branch and leaves the 8-byte loop out of the x86-64 path entirely.

`extend_match_aligned` compares the first 16 bytes with one baseline SSE2 `pcmpeqb` and `pmovmskb` mask. A run shorter than 16 bytes ends inside that chunk, so `tzcnt` of the inverted mask returns its exact length. A run of 16 bytes or more continues in a 16-byte SSE2 loop, and the sub-16 remainder under `limit` (a run reaching the segment or window end) moves to an outlined `#[cold]` tail that does at most one 8-byte word compare and a byte loop. The portable path stays the semantic reference.

Three intermediate shapes were refused before this one. A first 16-byte compare followed by the 8-byte asm word loop measured `textreal.l1` +3.67, `text.l1` +2.93 and `jsonreal.l1` -1.09 percent over six pairs, because inlining the word loop at every scan probe site grew the binary from 6.43 to 6.79 MB. An unpeeled 16-byte loop from length zero measured +2.36, +2.03 and +0.60 percent: the induction length stays live and the bound is tested twice per chunk. An inline 16-byte asm loop measured +2.62, +1.27 and -1.25 percent. The landed shape peels the first chunk, so the under-16 run exits on one compare before any loop bookkeeping.

Six position-balanced interleaved rounds on the release binaries, `prof enc 1 4`:

<!-- prettier-ignore -->
| cell | base MiB/s | cand MiB/s | delta mean | delta median | min | max |
|---|---:|---:|---:|---:|---:|---:|
| textreal.l1 | 304.3 | 319.5 | +4.99% | +5.10% | +3.26% | +6.58% |
| text.l1 | 354.8 | 368.7 | +3.90% | +3.95% | +3.37% | +4.24% |
| jsonreal.l1 | 936.7 | 946.2 | +1.02% | +1.01% | +0.11% | +2.26% |

The machine's shared bench lock stayed held by other lanes, so the twelve-pair target matrix and the control matrix were not completed in this round; the six pairs above all clear the 2 percent bar on both prose cells with their minimum pair above 3.26 percent. Byte identity: `dump --all-levels` over the 98-frame bulk ladder and `dump --stream --all-levels --workers 4` over the 392-frame ladder both diff empty against the lane baseline. Gates: `cargo test -p zstdx -- --test-threads 1`, `cargo test --profile paranoid -p zstdx -- --test-threads 1`, `cargo clippy --workspace --all-targets`, `cargo clippy -p zstdx --no-default-features --all-targets` and `cargo fmt --all -- --check` all exit zero.

Reproduce by building `zstdx-bench` at the lane baseline and on this commit, then alternating `prof enc 1 4 bench/corpus/{textreal,text,jsonreal}.raw`.

## Row lazy walk, rep bound and price gate (R151 AP)

Callgrind over a 1 MiB `textreal` prefix at level 6 reads 146.51M Ir: `start_matching_row::<4, false, false>` 73.84M (50.40 percent) with its inlined `row_search` helpers, `price.rs` 6.82M (4.66 percent: `lit_value_clamped` 2.56M, `pays_for_offset_lit` 2.19M, `price_of` 0.79M), `encode_sequences` 8.13M, and the phase-1/phase-2 candidate buffers 12.29M through `uint_macros` and 7.57M through `mut_ptr`. `perf record -e cycles:u -F 8000` on the 32 MiB cell puts the dense covered fill loop at 12.15 percent of samples, the phase-1 candidate store at 8.93, the phase-2 beat check at 9.71, the scan insert at 3.71, the row hashes at 5.0 and `lit_value_clamped` at 1.27; every lazy-driver line stays under 1 percent, so the walk's cost is its per-turn bookkeeping spread across the loop.

Four byte-identical rewrites take the driver and price side. The lazy walk keeps its two gain thresholds as locals, `thr = best_v - best_price + search_m` (search margin 4 on the first attempt, 7 on the second) and `rep_thr = best_v * rep_mul / 4 - best_price + 1` (`rep_mul` 3 then 4, and the field also names the attempt), rewritten only on an improvement or the attempt transition; each comparison then reads a register, and the signed divisions become exact shifts because both products are non-negative. The walk's next-position row hash is carried from one turn to the next, and the scan's one-ahead prefetch hash feeds the first turn unless the rep probe moved `pos`. Both rep probes bound the offset in window indices (`idx >= rep[0]`) instead of `checked_sub` plus a `win_base` compare, and the scan insert reuses the miss step already computed for the ramp prefetch. The store gate drops the `best_len >= MIN_MATCH` term of its repcode arm, because `rep_hit` implies `best_len >= MIN_MATCH` (the probes only record a match at or above `MIN_MATCH`, and every later candidate that rewrites `best_len` clears `rep_hit`). `pays_for_offset_lit` reads its priced bytes through two overlapping 4-byte loads in one block, and its `ml < 6` arms compare `cost >= price` directly since the `ml` multipliers cancel for `ml > 0` (every caller passes a verified match).

`perf stat -x, -e instructions,cycles,branch-misses` on `prof enc 6 2 bench/corpus/textreal.raw` reads 9,672.8M to 9,504.6M instructions (-1.74 percent), 3,341.1M to 3,285.2M cycles (-1.67) and 34.49M to 34.67M branch misses (+0.52); level 9 reads 13,799.2M to 13,608.2M instructions (-1.38), 5,013.2M to 4,948.6M cycles (-1.29) and 54.77M to 54.87M misses (+0.19). Every measured frame is byte-identical.

Position-balanced interleaved `prof enc <level> 1` rounds on one core, mean seconds per encode (negative is the candidate faster):

<!-- prettier-ignore -->
| cell | pairs | base s | cand s | mean | median | range |
|---|---:|---:|---:|---:|---:|---:|
| textreal.l6 | 8 | 0.3290 | 0.3201 | -2.73% | -2.43% | -4.40 .. -1.91% |
| textreal.l9 | 8 | 0.4909 | 0.4794 | -2.32% | -2.01% | -5.24 .. -0.66% |
| dll100.l6 | 4 | 0.6393 | 0.6197 | -3.06% | -3.09% | -3.29 .. -2.77% |
| dll100.l9 | 4 | 0.6685 | 0.6303 | -5.62% | -6.05% | -8.93 .. -1.46% |
| jsonreal.l6 | 4 | 0.1300 | 0.1275 | -1.95% | -1.78% | -3.22 .. -1.00% |
| jsonreal.l9 | 4 | 0.1533 | 0.1512 | -1.36% | -1.75% | -2.87 .. +0.92% |
| text.l6 | 4 | 0.2671 | 0.2611 | -2.26% | -2.47% | -2.61 .. -1.46% |
| text.l9 | 4 | 0.0555 | 0.0538 | -2.93% | -3.66% | -7.68 .. +3.28% |
| skewed.l6 | 4 | 0.0310 | 0.0315 | +1.57% | +2.17% | -3.61 .. +5.56% |
| skewed.l9 | 4 | 0.0395 | 0.0392 | -0.71% | -0.63% | -1.40 .. -0.19% |
| textreal.l1 | 4 | 0.1207 | 0.1218 | +0.89% | -0.18% | -0.57 .. +4.48% |
| textreal.l3 | 4 | 0.1448 | 0.1449 | +0.06% | +0.26% | -0.85 .. +0.57% |

The 31 ms and 55 ms `skewed` and `text` cells quantize near a millisecond per sample, and `skewed.l6`'s four pairs span 9 points around a mean inside the range.

Gates: `dump --all-levels` over the 98-frame bulk ladder and `dump --all-levels --stream --workers 4` over the 392-frame stream ladder diff empty against `zstdx-targets/r151-base`; `cargo test -p zstdx -- --test-threads 1` and `cargo test --profile paranoid -p zstdx -- --test-threads 1` exit zero; `cargo clippy --workspace --all-targets` and `cargo clippy -p zstdx --no-default-features --all-targets` exit zero with the pre-existing warnings; `cargo fmt --all -- --check` is clean. Reproduce by building `zstdx-bench` at `fee4f811` and on this commit, then alternating `prof enc <level> 1 bench/corpus/<shape>.raw` per row and `perf stat -x, -e instructions,cycles,branch-misses prof enc 6 2 bench/corpus/textreal.raw`.
## The opt descent's next-node prefetch (R151 lane AS)

Lane AO put the opt tree descent's cycles on the consumer of the child-pair load: each step reads the 8-byte ring pair of the current candidate, compares the candidate with the scan position, and follows one of the two links. The window compare and the pair load issue together, and the next step's ring line waits for the compare's branch. Both children are already named by the pair before the compare resolves, so their ring addresses are available one step ahead of the selected arm.

`opt::Finder::get_all_matches` reads both slots of the pair at the top of the step and issues an L1 hint for each child's ring node through the same masked ring index the demand load uses (`prefetch_child_nodes`, `ring_slot_of`). An empty or out-of-window entry still masks inside the ring, so both hints stay in bounds for every entry value. The hints change no state, and the frames stay byte-identical. The insert descent (`insert_bt1`) keeps its stock form.

### Counters

`perf stat -x, -e instructions,cycles,branches,branch-misses,ls_dmnd_fills_from_sys.all,ls_dmnd_fills_from_sys.local_l2,ls_dmnd_fills_from_sys.local_ccx,ls_dmnd_fills_from_sys.dram_io_near` on `prof enc <level> 1` for the single-threaded cells and `prof enc-stream-read 17 1 ... 8 owned` for the Best-tier MT cell, one iteration per cell:

<!-- prettier-ignore -->
| cell | instructions | cycles | branch misses | L1D demand fills | L2 fills | CCX fills | DRAM fills |
|---|---:|---:|---:|---:|---:|---:|---:|
| textreal.l19 base | 60.06G | 49.63G | 461.9M | 524.0M | 220.5M | 254.5M | 49.63M |
| textreal.l19 cand | 66.93G | 47.83G | 463.3M | 309.8M | 155.2M | 134.9M | 19.32M |
| textreal.l17 base | 38.34G | 29.13G | 283.6M | 348.6M | 136.5M | 186.5M | 25.20M |
| textreal.l17 cand | 41.15G | 27.59G | 283.4M | 266.1M | 112.0M | 139.9M | 13.73M |
| dll100.l17 MT8 base | 56.79G | 34.03G | 368.9M | 357.9M | 191.0M | 134.8M | 32.10M |
| dll100.l17 MT8 cand | 59.72G | 33.69G | 370.3M | 299.2M | 165.2M | 107.5M | 26.19M |
| dll100.l19 base | 96.86G | 57.21G | 606.7M | 619.2M | 346.4M | 226.5M | 44.52M |
| dll100.l19 cand | 106.45G | 56.45G | 613.3M | 401.3M | 245.4M | 133.3M | 24.70M |

The pair's two slot reads, the two hint addresses and the two hints add 11.4 percent instructions on `textreal.l19` and 9.9 percent on `dll100.l19`, while the prefetched lines turn demand fills into hits: L1D demand fills fall 40.9 and 35.2 percent, same-CCX L3 fills fall 47.0 and 41.2 percent, and DRAM fills fall 61.1 and 44.5 percent. Branch misses stay within 1.1 percent, so the gain comes from the shortened ring line chain. An interleaved base re-measure on `textreal.l19` reads 47.71G cycles against the candidate's 47.83G, which bounds the cycle counter's run-to-run drift; the wall A/B below is the verdict.

### Wall

Position-balanced interleaved samples on one pinned core under both machine locks, one `prof enc <level> 1` iteration per sample for the single-threaded cells and one `prof enc-stream-read` iteration for the MT cell, first position alternating per pair. The table gives base and candidate medians and the per-pair candidate-over-base time ratio, so a ratio below one means the candidate is faster:

<!-- prettier-ignore -->
| cell | pairs | base s | cand s | ratio median | ratio mean | pair ratios |
|---|---:|---:|---:|---:|---:|---|
| textreal.l19 | 8 | 8.819 | 8.530 | 0.9588 | 0.9618 | 0.9403 0.9520 0.9516 0.9689 0.9514 0.9773 0.9656 0.9872 |
| dll100.l19 | 4 | 10.334 | 10.312 | 1.0001 | 0.9993 | 1.0010 1.0080 0.9887 0.9993 |
| textreal.l17 | 4 | 5.240 | 5.104 | 0.9742 | 0.9829 | 1.0348 0.9718 0.9765 0.9483 |
| jsonreal.l19 | 4 | 3.876 | 3.849 | 0.9957 | 0.9967 | 0.9797 1.0168 0.9785 1.0117 |
| dll100.l17 MT8 (ms) | 4 | 6374 | 6324 | 1.0005 | 0.9955 | 0.9976 0.9768 1.0041 1.0033 |

`textreal.l19` clears the 2 percent bar on all eight pairs with a 3.8 percent median gain. `textreal.l17` improves 2.6 percent median, `jsonreal.l19` stays within 0.5 percent, and the two `dll100` cells stay flat; the extra hints and instructions do not shorten `dll100`'s descent chain enough to move its wall. Bulk and stream dumps stay byte-identical against the lane baseline.

Gates: `dump --all-levels` over the 98-frame bulk ladder and `dump --all-levels --stream --workers 4` over the 392-frame stream ladder diff empty against `zstdx-targets/r151-base/{bulk,stream}`; `cargo test -p zstdx -- --test-threads 1` and `cargo test --profile paranoid -p zstdx -- --test-threads 1` exit zero; both clippy invocations and `cargo fmt --all -- --check` are clean.

Reproduce with the binaries `zstdx-targets/r151-as/out/bin-base` and `bin-cand2` (the candidate build of this commit), the drivers `run1.sh`, `run2.sh`, `ctl.sh` and `gates.sh`, and the logs under `zstdx-targets/r151-as/out/`.

## The Best tier's compare volume by descent step and the certified-equality probe (R152)

The R152 lane 1 target sheet names the Best tier's compare volume as the wall lever behind `dll100.best` (x1.079 bulk-st and x1.56 stream-mt8 recorded) and `textreal.l13` (x1.285). Both recordings predate the R146 sort-age cap (`SORT_AGE_CAP`) and the R151 byte-zero compare. At this base, `matrix --mode enc-st --shape json,text,jsonreal,textreal --level best --file bench/big/dll100.raw --budget-ms 300 --parallel 1` reads `dll100.best` x0.992 ±0.028 (n=2), `textreal.best` x1.062 ±0.008 (n=2), `jsonreal.best` x0.943, `text.best` x1.090 and `json.best` x0.422, so the two named cells sit at parity and a 6 percent deficit. This pass counted the compare volume by descent step, attributed the compare's wall share, and built one structural reuse form. **Nothing lands; the form is refused in [negative/matchers.md](../negative/matchers.md#the-best-tiers-long-compare-volume-and-the-certified-equality-reuse-form-r152).** The `x` values here are `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.

**The step census.** `scan_census`'s `step` counters (`census::step`, called from `insert_dubt1` and `find_best_inner`) split each compare site's volume into the descent's entry compare and the compares below it, each with call count, resolved length, calls past the 64 B band edge with their length, and the at-limit compares. One `prof enc 13 1` pass per payload on one pinned core. Call counts in millions, bytes in MB; `long` is the >64 B class:

<!-- prettier-ignore -->
| cell | site | first calls / bytes | first long calls / bytes | later calls / bytes | later long calls / bytes | at-limit |
|---|---|---:|---:|---:|---:|---:|
| dll100 L13 | sort | 16.342 / 4,699.8 | 0.331 / 4,547.6 | 55.092 / 3,811.4 | 0.671 / 3,317.9 | 187 |
| dll100 L13 | descent | 11.487 / 80.9 | 0.013 / 2.5 | 41.356 / 355.3 | 0.032 / 5.2 | 8,621 |
| textreal L13 | sort | 16.304 / 130.4 | 0.064 / 9.3 | 68.041 / 545.4 | 0.154 / 19.7 | 0 |
| textreal L13 | descent | 9.131 / 66.6 | 0.004 / 0.4 | 43.732 / 348.2 | 0.014 / 1.5 | 225 |
| jsonreal L13 | sort | 5.528 / 787.4 | 0.615 / 711.7 | 16.477 / 3,225.7 | 1.843 / 2,910.2 | 4 |
| jsonreal L13 | descent | 2.007 / 34.7 | 0.021 / 6.8 | 7.296 / 169.0 | 0.133 / 21.2 | 402 |
| text L13 | sort | 1.286 / 17.0 | 0.028 / 4.2 | 4.867 / 57.9 | 0.067 / 10.5 | 0 |
| text L13 | descent | 0.575 / 5.3 | 0.001 / 0.3 | 2.529 / 24.3 | 0.004 / 1.0 | 31 |
| json L13 | sort | 2.819 / 38.0 | 0 / 0 | 11.593 / 158.6 | 0 / 0 | 0 |
| json L13 | descent | 3.921 / 58.8 | 0 / 0 | 13.249 / 239.8 | 0 / 0 | 293 |

**The long band is the batch sort's, split across both halves of its descent.** `dll100`'s sort carries 7.87 GB of its 8.51 GB in the >64 B band, 4.55 GB on entry compares at a 13.76 KB mean and 3.32 GB on later compares at a 4.94 KB mean; the entry compare against the fill-time chain predecessor is the single largest compare class and the later steps still carry 39 percent of the tail. The descent is short on every cell: 7.7 MB of `dll100`'s 436 MB and 1.9 MB of `textreal`'s 415 MB are past 64 B. `textreal`'s sort reads 675.9 MB over 84.3M compares at an 8.0 B mean with 29.0 MB in the long band, and `json` has no compare past 64 B at all.

**The compare's wall share sits in the vector kernel.** `perf record` of a release build with debug info (`--config profile.release.debug=2`) on `prof enc 13 1` for `dll100` (8,481 samples, 14.32G cycles) and three iterations for `jsonreal` (6,200 samples), with line numbers at the base `c7c2036c`:

<!-- prettier-ignore -->
| region | dll100 | jsonreal |
|---|---:|---:|
| `find_best_inner` (both walks inlined) | 76.5% | 75.4% |
| `run_block_lazy` (fill and lazy driver inlined) | 15.9% | 13.2% |
| `count_from_avx512` (64 B kernel loop) | 4.0% | 9.9% |
| scalar `count_run` asm loop (64 B phase) | 0.8% | 4.6% |
| unsorted-chain ring read (dubt.rs:725) | 11.3% | 13.8% |
| sort entry compare first-word load (dubt.rs:463) | 5.5% | 4.5% |
| descent compare first-word load (dubt.rs:820) | 3.5% | 1.6% |
| fill stores (dubt.rs:994, 996) | 5.8% | 6.9% |
| ring link stores (dubt.rs:517, 525) | 3.4% | 3.5% |

`dll100`'s 7.87 GB long band runs through `count_from_long`'s AVX-512 kernel at 64 B per step, so its whole compare-tail cost is the kernel's 4.0 percent plus the call wrapper, and `textreal` holds 2.8 percent of its compare bytes in the tail. `jsonreal` is the one cell where the tail has a double-digit share, 9.9 percent in the kernel and 4.6 in its 64 B scalar phase.

**The certified-equality probe.** The one structural form this pass built reuses an already verified equality instead of re-verifying a shared run. A compare of the window suffix at `curr` against `curr - d` that resolves at `ml` proves `win[x] == win[x - d]` for every `x` in `[curr, curr + ml)`, and when the compare stopped at a mismatch it also resolved the order byte there. In repetitive content the chain-predecessor distance is constant across consecutive positions and the mismatch lands on the same absolute byte, so one recorded `(d, p, t, order)` triple answers every later pair with the same `d` and `curr` in `[p, t)`: `ml` is `t - curr` and the order is the recorded one; a `t` at or past the compare limit answers at-limit. The form holds eight direct-mapped slots on the finder's stack frame, zero ring bytes, probes the slot only after the two-word prime matched, and is byte-identical by construction. `zstdx-targets/r152-dubt/r152-cert.patch` carries it on this commit, with `r152-cert-base.patch` against base `c7c2036c`. Hit counts from the same build with `scan_census` probe counters (`census2`), per encode at L13; `hit bytes` is the compare length the hit skipped:

<!-- prettier-ignore -->
| cell | long-path probes | hits | hit bytes |
|---|---:|---:|---:|
| dll100 L13 | 12,533,462 | 358,488 | 5.61 GB |
| jsonreal L13 | 14,405,289 | 930,759 | 1.64 GB |
| textreal L13 | 5,381,810 | 97,659 | 9.8 MB |
| text L13 | 1,216,775 | 53,238 | 6.4 MB |
| json L13 | 10,753,125 | 0 | 0 |

The form skips 5.61 of `dll100`'s 8.95 GB compare bytes (62.7 percent) and 1.64 of `jsonreal`'s 4.22 GB (38.9 percent), and it still misses the wall bar. Position-balanced interleaved `prof enc 13 1` A/B, eight pairs per cell, the two binaries alternating first position, on core 24 under the machine lock; the ratio is the candidate's seconds over the base's, and the A/A row is the same protocol run against the base twice:

<!-- prettier-ignore -->
| cell | base s | cand s | ratio median | ratio mean | pair ratios | A/A median |
|---|---:|---:|---:|---:|---|---:|
| dll100 | 2.526 | 2.497 | 0.9858 | 0.9831 | 0.997 0.964 0.974 0.987 0.995 0.985 1.005 0.958 | n/a |
| jsonreal | 0.635 | 0.630 | 0.9913 | 0.9916 | 0.983 0.995 0.989 0.997 0.989 0.997 0.992 0.991 | 1.0016 |
| textreal | 2.205 | 2.260 | 1.0208 | 1.0245 | 1.002 1.027 0.983 1.010 1.036 1.014 1.030 1.094 | 0.9883 |
| text | 0.162 | 0.165 | 1.0303 | 1.0342 | 1.030 1.026 0.994 1.030 1.031 1.012 1.071 1.079 | 0.9968 |
| json | 0.378 | 0.384 | 1.0159 | 1.0165 | 1.016 1.019 1.016 1.021 1.011 1.016 1.019 1.016 | 1.0000 |

The probe's own instruction cost accounts for the controls. `json` enters the long path 10.75M times and records no certificate at all, so its 1.6 percent regression is the probe with no benefit. `dll100`'s 5.61 GB of skipped kernel work is 63 percent of the tail at 4.0 percent of the cell's cycles, which bounds the measured gain at 1.4 percent. The refusal record carries the ceilings of the other forms and the reopen condition.

Reproduction. Binaries `zstdx-targets/r152-dubt/out/bench-base` (base `c7c2036c`) and `bench-cert` (`r152-cert.patch`), the A/B driver `out/ab.sh`, the A/A driver `out/aa.sh`, the logs `out/ab2.log` and `out/aa1.log`, the census build `zstdx-targets/r152-dubt/census2/` from `r152-cert-census.patch`, the step census build `census3` from this commit, and the `perf` captures under `zstdx-targets/r152-dubt/prof/`. Corpus fingerprints at the versions the matrix prints (`bench/big/dll100.raw` `5ef484e5138aa800`, `textreal.raw` `7b761c83755b8efb`, `jsonreal.raw` `bd4618ad550291b3`, `text.raw` `f6d7f4f79cb4c8ac`, `json.raw` `7630a167b1692a09`).

## The dfast long probe's selectAddr admission (R152 lane 3)

The R146 census left level 3 as the dfast row's real-cell deficit, and R151's entry-domain resolve, strict probe bounds and probe-word reuse closed the table-side terms. A fresh 32 MiB cell-scale split at level 3 against the base tree and a libzstd 1.6.0 reference (`zstd-sys` 2.2.0 sources at `-O2 -g`, one `ZSTD_compressCCtx` per input) located the remaining `jsonreal` gap in branch misses rather than instruction volume. `perf stat -e cycles,instructions,branches,branch-misses` over four encodes per side reads:

| cell | side | instructions | branches | branch misses |
|---|---|---:|---:|---:|
| `textreal` | base | 5,453.5M | 655.2M | 20.91M |
| `textreal` | libzstd ref | 5,244.7M | 462.4M | 18.82M |
| `jsonreal` | base | 1,689.2M | 205.3M | 9.81M |
| `jsonreal` | libzstd ref | 1,747.7M | 173.0M | 6.12M |

On `jsonreal` the reference runs 3.5 percent more instructions and 37.5 percent fewer branch misses, and its whole cell is 8.7 percent faster wall; on `textreal` ours is near the reference wall with 10 percent more misses. `perf record -e branch-misses:u` on the 32 MiB cells places 96.3 and 93.5 percent of the misses inside `start_matching_dfast::<false,false,17,16,false>`, on the probe branches. Callgrind over 1 MiB prefixes (`textreal` 41.19M Ir, `jsonreal` 15.58M) prices the admission bounds at 99k of `textreal`'s 304k simulated mispredicts and 66k of `jsonreal`'s 162k, with the long probe's `idx < ip` branch the largest site (49.5k on `textreal`, 34k on `jsonreal`); the byte-compare exits add 48k and 52k on the long and short probes and 9k and 7k on the upgrade probe.

**Mechanism.** libzstd's `ZSTD_selectAddr` folds an admission bound into a conditional move selecting a dummy buffer, runs the byte compare unconditionally, and checks the admission predicate only when the compare matches. The landed form applies it to the long probe: `select_candidate_ptr` emits x86-64 `leaq (win, idx), p; cmpl ip, idx; cmovae dummy, p` with a portable select fallback; `load_candidate_u64` reads the selected word through an asm load so LLVM cannot sink the load under an admission branch; the probe branches once on `word == v0`, then tests the admission bound `idx < ip_idx` (dummy rejection) and the window bar `idx.wrapping_add(max_window_u32) >= ip_idx` in the hit path. `idx < ip` is the wrapping safety bound that rejects the sentinel, previous-cycle entries and entries past the scan position before the select, so an invalid index never reaches a window address. The short probe keeps the strict `idx < ip && idx + max_window >= ip` form, with the latter written as the wrapping add (exact under the existing `lo + ip + max_window < 2^32` debug assert). `far_screen::twin_chunk` also keeps its twin count local, iterates through an unchecked slice, and checks the accept bar only on twin increments, trimming the LDM gate cost on the real heads (2.06 percent of `textreal` cycles and 0.71 of `jsonreal` in the perf cycle profile).

**Counters.** One alternating pair of `perf stat` passes over four encodes per cell:

| cell | metric | base | candidate | delta |
|---|---|---:|---:|---:|
| `textreal` | instructions | 5,453.5M | 5,349.2M | -1.91% |
| `textreal` | branches | 655.2M | 624.7M | -4.67% |
| `textreal` | branch misses | 20.98M | 19.59M | -6.63% |
| `jsonreal` | instructions | 1,689.2M | 1,672.6M | -0.99% |
| `jsonreal` | branches | 205.3M | 197.6M | -3.75% |
| `jsonreal` | branch misses | 9.81M | 7.31M | -25.42% |

**Wall.** Position-balanced interleaved `prof enc <level> <iters>` A/B of the base and new release binaries on one pinned core under the exclusive machine lock, with base and candidate order swapped every pair; ratios are candidate seconds over base seconds:

<!-- prettier-ignore -->
| cell | pairs | iters | base median s | cand median s | median ratio | gain | pair range |
|---|---:|---:|---:|---:|---:|---:|---|
| `textreal.l3` | 8 | 4 | 0.4970 | 0.4895 | 0.98791 | +1.22% | 0.9569 .. 1.0040 |
| `jsonreal.l3` | 8 | 4 | 0.1655 | 0.1520 | 0.92125 | +8.55% | 0.8982 .. 0.9458 |
| `text.l3` | 6 | 4 | 0.3690 | 0.3665 | 0.98926 | +1.09% | 0.9756 .. 0.9973 |
| `json.l3` | 6 | 4 | 0.2925 | 0.2770 | 0.94504 | +5.82% | 0.9281 .. 0.9588 |
| `dll100.l3` | 4 | 2 | 0.4100 | 0.4025 | 0.98170 | +1.86% | 0.9781 .. 0.9854 |

Controls stay inside 1 percent: `text.l1` -0.29, `json.l1` 0.00, `text.l6` +0.21, `json.l6` +0.15, `text.l9` +0.39 and `json.l9` +0.12 percent (the first l9 pass at two iterations read a noisy -1.54 percent on `json.l9`; the six-pair four-iteration rerun is flat). `jsonreal.l3` clears the 2 percent bar by a wide margin with every pair positive, `textreal.l3` is positive, and `json.l3` gains on the same row. The only other level-3 warm cell checked, `dll100.l3`, gains 1.86 percent.

**Byte identity and gates.** `dump --all-levels` over the 98-frame bulk ladder and `dump --stream --all-levels --parallel 2` over the 392-frame stream ladder both `diff -r` empty against the base build; quick levels 1, 3 and 4 bulk and levels 1 and 3 stream also match. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets`, `cargo clippy -p zstdx --no-default-features --all-targets`, `cargo test -p zstdx`, `cargo test -p zstdx --no-default-features`, and `cargo test --profile paranoid -p zstdx -- --test-threads=1` are all green.

**Reproduction.** Build `zstdx-bench` at base `c7c2036c` and on this commit; run the two dumps and `diff -r` each against the base; run `perf stat -x, -e cycles:u,instructions:u,branches:u,branch-misses:u -- <bench> prof enc 3 4 bench/corpus/<shape>.raw` for both real shapes; run the wall pairs with `prof enc 3 4` and the controls at their named levels. Reference binaries and logs are under `zstdx-targets/r152-dfast/{base,out}/`.

## The row family's level-6 and level-9 wall at R152 (R152 lane 10)

The row family's remaining deficits were re-measured at base `e549415d`, attributed on the 32 MiB cells with the `scan_census` build, `perf stat`, `perf record` and callgrind, and six byte-identical candidate forms were built and priced; the refusal is in [negative/matchers.md](../negative/matchers.md#r152-lane-10-the-row-bands-per-probe-forms-refused). **The `x` below is `AbReport::print`'s duration ratio, zstdx time over libzstd time, so `x > 1` is our deficit.**

**The deficit cells.** `matrix --mode enc-st --full-ladder --level 6,9 --shape textreal,jsonreal,json,text --file bench/big/dll100.raw --parallel 1 --budget-ms 300` against the harness's bundled libzstd 1.6.0:

<!-- prettier-ignore -->
| cell | zstdx MiB/s | libzstd MiB/s | x | zstdx frame | libzstd frame |
|---|---:|---:|---:|---:|---:|
| `textreal.l6` | 107 | 113 | 1.062 ±0.000 | 11,001,814 B | 10,952,448 B |
| `textreal.l9` | 72 | 75 | 1.056 ±0.001 | 10,388,175 B | 10,442,826 B |
| `text.l6` | 135 | 140 | 1.035 ±0.002 | 7,458,974 B | 7,433,598 B |
| `text.l9` | 1002 | 653 | 0.651 ±0.001 | 642,448 B | 640,329 B |
| `json.l6` | 199 | 139 | 0.698 ±0.003 | 5,033,697 B | 5,829,475 B |
| `json.l9` | 162 | 118 | 0.723 ±0.017 | 4,661,008 B | 5,639,335 B |
| `jsonreal.l6` | 300 | 295 | 0.983 ±0.002 | 3,348,276 B | 3,393,824 B |
| `jsonreal.l9` | 252 | 225 | 0.891 ±0.001 | 2,829,985 B | 3,139,622 B |
| `dll100.l6` | 178 | 177 | 0.996 ±0.001 | 28,324,150 B | 27,788,011 B |
| `dll100.l9` | 178 | 148 | 0.830 ±0.001 | 19,570,844 B | 22,701,602 B |

The three cells still behind are `textreal.l6` x1.062, `textreal.l9` x1.056 and `text.l6` x1.035; every other row cell is at or ahead of the reference, `text.l9` being the W26 corpus artifact the R146 records already describe. The R146 census's x1.228 and x1.229 on the two real cells were recorded on the pre-R151 tree; the R151 F/T/AA/AP landings between moved those pairs to near parity against the same bundled reference. Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

**The row body is 94 percent of the level-6 cell and 96 percent of the level-9 cell.** `perf stat -x, -e instructions,cycles,branches,branch-misses,L1-dcache-load-misses` on `prof enc 6 2` and `prof enc 9 2 bench/corpus/textreal.raw` (base, per encode):

<!-- prettier-ignore -->
| cell | instructions | cycles | IPC | branches | branch misses | L1d load misses |
|---|---:|---:|---:|---:|---:|---:|
| `textreal.l6` | 4,754.4M | 1,660.5M | 2.86 | 560.5M | 17.39M | 97.8M |
| `textreal.l9` | 6,803.0M | 2,494.1M | 2.73 | 947.2M | 27.40M | 140.9M |

One `textreal.l6` encode also reads 204.6M frontend-stalled cycles (11.9 percent of its 1,723.0M cycles). The hardware branch-miss total prices at about 309M cycles (18 percent of the level-6 cell) at the usual 17-cycle penalty.

**The census** (`scan_census` build, `prof enc 6 1` and `prof enc 9 1` on the 32 MiB payload):

<!-- prettier-ignore -->
| census line | `textreal.l6` | `textreal.l9` |
|---|---:|---:|
| row searches | 8,757,162 | 11,009,095 |
| collected candidates / search | 4.87 | 10.05 |
| beat-check gates / search | 1.070 | 1.367 |
| improving candidates / search | 1.069 | 1.364 |
| row inserts (total / scan) | 36,160,375 / 0.563 per search | 35,460,858 / 0.357 |
| covered-fill inserts | 31,229,887 | 31,530,105 |
| scan steps | 4,930,488 | 3,930,753 |
| step outcome: lazy / step-1 miss / gone | 0.675 / 0.251 / 0.073 | 0.759 / 0.192 / 0.048 |
| `price_of` calls | 6,738,832 | 9,575,457 |
| offset gate (rejects) | 3,162,722 (40,290) | 2,886,696 (82,038) |

**Cycle attribution.** `perf record -q -F 8000 -e cycles:u` on the `-C debuginfo=2` base binary over `prof enc 6 4 bench/corpus/textreal.raw`, `perf annotate -l`, region sums of `start_matching_row::<4, false, false>`'s own samples (the function is 93.9 percent of the level-6 cell; its two inlined `row_search` copies are the scan's and the lazy turn's):

<!-- prettier-ignore -->
| region (`parse_row.rs` address span) | share of the function |
|---|---:|
| block setup, scan frame, emit tail (entry..`0x376440`) | 6.0 |
| scan mask + search setup | 4.1 |
| scan phase-1 collection (+ tag-0 copy) | 8.5 |
| scan phase-2 beat-check loop (the `if hit` branch alone 4.84) | 7.4 |
| scan extend (`extend_match` inlined) | 5.4 |
| scan phase-2 tail | 1.1 |
| scan repcode probe | 3.4 |
| scan insert + store gate | 4.6 |
| store-gate body, lazy setup, first-turn hash and rep probe | 8.1 |
| lazy mask + setup / phase-1 / phase-2 loop / extend | 1.3 / 5.8 / 6.6 (hit branch 4.01) / 4.9 |
| lazy walk, price checks, emit prep | 13.0 |
| covered fill (`while p < seg_end`, the `inc` after the entry store alone 10.6) | 17.7 |
| remaining (`0x377800..`, tails) | 2.1 |

At level 9 the same annotation leads with the phase-2 beat-check branch (`parse_row.rs:440` 12.15 percent of the function), the phase-1 candidate-buffer store (`maybe_uninit.rs:575` 11.95), the extend inlines (7.3), the covered fill (5.04) and the row head/slot assignment (`parse_row.rs:487` 3.56): the 10.05 candidates per search spread the same per-candidate loops over a 1.43x larger cell than level 6's.

**Branch misses.** Callgrind `--branch-sim=yes` over the 1 MiB `textreal` prefix at level 6 (935,548 simulated conditional mispredicts; the hardware total is 18.17M per encode): the phase-2 loop-exit iterator 23.84 percent, the phase-1 head `while matches != 0 && remaining > 0` 17.66, the covered-fill exit `while p < seg_end` 12.50, unidentified macro lines 12.00, the `if hit` beat-check branch 8.36, the backward-extension loop 5.00, the lazy `if 6 * len2 - price2 > thr` 4.39, the ramp prefetch guard 3.27, `if ml >= 6` in `pays_for_offset_lit` 3.13 and the extend's `if eq != 0` 1.87. The hardware count is consistent with two variable-trip loops per search (phase 1 and phase 2) each exiting once, one per emit for the fill, and about one mispredict per improving candidate on the beat-check branch (9.4M at level 6).

**Forms measured.** All against the same base binary; counters are two-encode totals on `prof enc <level> 2 bench/corpus/textreal.raw` (base: l6 9,508.1M instructions / 3,321.0M cycles / 34.79M branch misses; l9 13,606.0M / 4,988.2M / 54.81M). The branchless probe-0, backward-slot, unconditional-extend, end-sentinel and rep-prefetch forms were refused on the counters before any wall or dump run; the rotate cleared the rows-5-8 bulk dump gate and was wall-timed.

<!-- prettier-ignore -->
| form | byte gate | l6 Ir | l6 cycles | l6 bm | l9 Ir | l9 cycles | l9 bm |
|---|---|---:|---:|---:|---:|---:|---:|
| u16/u32 mask rotate (`rorw`) | rows 5-8 bulk empty | -0.31% | -0.68% | -0.66% | -0.11% | -1.63% | -0.81% |
| branchless probe-0 bitmask + set-bit verify | not run | +14.51% | +14.12% | +0.63% | +22.19% | +17.01% | -2.39% |
| backward candidate-slot index (no write cursor) | not run | +1.96% | +1.49% | +2.51% | +1.16% | +2.23% | -0.83% |
| unconditional extend + select best | not run | +8.17% | +4.82% | +2.94% | +17.50% | +7.48% | +2.93% |
| phase-2 end sentinel (4-instruction miss path) | not run | +1.82% | +0.90% | +1.52% | -0.49% | -0.07% | +2.62% |
| rep-probe candidate prefetch at scan top | not run | +1.19% | -0.75% | -0.42% | +0.78% | -0.79% | -1.23% |
| tag-carrying pos32 (R146 f1 form) | **FAILS** (16 of 112 rows-5-8 frames differ) | +0.15% | -1.25% | +0.76% | -0.76% | -1.70% | +5.38% |

**The rotate is flat on wall.** Position-balanced interleaved `prof enc <level> 1 bench/corpus/textreal.raw` on one pinned core under the exclusive lock, eight pairs a side, candidate-over-base per-pair ratios: `textreal.l6` base mean 0.3019 s against candidate 0.3015 s (mean -0.12 percent, median 0.00, pairs -1.31 to +0.66), `textreal.l9` base 0.4570 s against candidate 0.4616 s (mean +1.01 percent, median +0.55, pairs -0.22 to +4.34). Six alternating `matrix --mode enc-st --full-ladder --level 6,9 --shape textreal --parallel 1 --budget-ms 600` pairs read x medians `textreal.l6` 1.066 base against 1.070 candidate and `textreal.l9` 1.067 against 1.061, inside the pair-to-pair spread. The instruction and cycle deltas do not convert because the rotation was already off the search's critical chain once the head load and the row-mask compare overlap.

**The tag-carrying entry is not byte-identical.** Built on the R151 T admission base, the R146-named f1 form (`pos32t = (pos32 & POS24_MASK) | (hash << 24)`, entry tags cancel in the high byte, no 24-bit mask after the distance subtraction) changes 16 of the 112 rows-5-8 bulk frames: every row 5-8 frame of `json`, `jsonreal`, `text` and `textreal` differs, with `textreal.l6` 11,001,818 to 11,016,566 B, `text.l6` 7,458,978 to 7,472,375 B, `jsonreal.l6` 3,348,280 to 3,380,045 B and `json.l6` 5,037,701 to 5,032,333 B (first difference at compressed byte 5,545,845 of `textreal.l6`, the input's 16 MiB wrap). The masked distance wraps a stored entry that sits ahead of the search position modulo 2^24 into a small `t` and admits it when `t < reach`, rebuilding it as the in-period phantom candidate `idx - 1 - t`; the tag-cancelling subtraction leaves that case as a borrow at `2^32 - x` and rejects it. The R146 packing-floor record priced this form on instructions alone ("It is exact ... the same unsigned compare rejects it") and never dump-gated it; the wrap case is byte-load-bearing, so the 24-bit one-compare family is closed on bytes as well as on json's instruction arithmetic.

**Other forms.** The branchless probe-0 bitmask formed the probe-0 beat checks into a `u64` and iterated the set bits, replacing the per-candidate hit branch with no equivalent gain in branch misses: the mask loop's own exit and the set-bit loop's exit are two variable-trip branches per search, so the budget read 35.00M at l6 against 34.79M base and 53.50M at l9 against 54.81M. The backward-slot form folded the write cursor into the remaining budget, and LLVM emitted a `mov $0x0,%r8d` in the collection loop to materialize the post-loop `remaining == 0` value, cancelling the removed `inc`; the slice reorder cost the rest. The unconditional-extend form dropped the beat check and the probe registers, but LLVM kept a `ja` on `ml > best_len` to guard the block-end break, so the mispredicting branch survived and every candidate paid an extend. The phase-2 end sentinel (candidate slot `n` holds the searched position, whose word equals the carried probe word at every probe) did shrink the miss path to load, advance, compare, branch in the disassembly, 4 instructions against 6, and removed the trip-count branch, but the surrounding register re-roll added 1.8 percent instructions at level 6 and raised level-9 branch misses 2.6 percent. The rep-probe candidate prefetch added an address, guard and hint per step for no cycle gain, since `rep[0]`'s candidate line is usually already hot.

Reproduction. Base binary `zstdx-targets/r152-row/zstdx-bench-base` built at `e549415d`; `zstdx-targets/r152-row/zstdx-bench-base-census` from the tree's `scan_census` feature; `zstdx-targets/r152-row/zstdx-bench-base-dbg` with `RUSTFLAGS="-C debuginfo=2 -C strip=none"` for `perf record` and callgrind; variant patches and the measured binaries under `zstdx-targets/r152-row/{variants,zstdx-bench-cand,zstdx-bench-f1}`; profile outputs in `zstdx-targets/r152-row/{out,cg}`. Dumps: `zstdx-targets/r152-row/{dump-base-5678,dump-f1-5678}` for rows 5-8.

## The Fastest row's post-R151 cell split (R152 lane 11)

Recorded 2026-12-16 (R152). The Fastest row's prose cells were re-derived on base `5138c3c2` after R151's SSE2 extend, pair-length fold and covered-fill unroll, using whole-payload callgrind (`--dump-instr=yes --branch-sim=yes`, one `prof enc 1 1` pass per payload on the release build), `perf stat` and `perf record -F 6000` on the same 32 MiB `textreal` and `text` payloads, and a debug-info build (`RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"`) for the per-instruction annotation and disassembly.

**Cell split (release callgrind).**

| cell | total Ir | spine Ir | fill Ir | encode_sequences Ir | other top functions |
|---|---:|---:|---:|---:|---|
| `textreal` | 1,461.77M | 811.25M (55.5%) | 197.02M (13.5%) | 233.72M (16.0%) | `write_packed_codes_dual_bmi2` 80.18M, `far_screen::twin_chunk` 50.43M, `histogram_literals` 28.58M, `choose_tables_fast` 26.38M |
| `text` | 1,222.35M | 658.99M (53.9%) | 227.54M (18.6%) | 232.15M (19.0%) | `write_packed_codes_dual_bmi2` 36.07M, `choose_tables_fast` 26.20M, `histogram_literals` 13.04M |

The sampled cycle shares agree: `textreal` reads 50.6 percent `start_matching_fast`, 13.9 percent `insert_covered_fast`, 10.4 percent `encode_sequences`, 4.4 percent the packed bit writer, 3.0 percent literal histogram and 2.7 percent the far screen; `text` reads 48.5, 21.3, 12.7, 2.0, 1.7 and under 0.5 percent. Branch misses are concentrated in the same two functions: `textreal` reads 4.44M of 6.47M callgrind mispredicts in the spine and 1.62M in the fill, `text` 3.97M of 6.53M and 2.34M.

**Per-instruction reading (debug-info build, textreal).** The steady plain spine's hot body is 156.4 instructions per pair over 5.187M pairs. Its loop head (pair hash of both positions, both table lookups and stores, the anchor compare and the repcode gate) is 39 instructions executed per pair, 202.3M Ir (24.9 percent of the spine). The fold block (both candidate resolves, the two `m` xor/shift masks and the admission branch) is 35 instructions per pair, 189.9M Ir (23.4 percent of the spine). The repcode prefilter executes another 12 instructions per pair, 62.2M Ir. The remaining spine volume is the miss path at 43.0M, the emit/extend arms, and `rep1_chain`'s post-emit early exit at 31.7M (13 instructions over 2.434M emissions, 34k mispredicts). The fold's critical path is the `prev0` table load through two serial cmovs in `resolve` into the `read8(win, cand0)` load and the two-branch admission; the loop's 12 stack operations per pair (spilled `miss_count`, `pos`, `idx0`, `prev1`, `pending`, `rep0`, `hash_log`, table pointer and window constants) are the allocator's answer to that live set.

The fill reads 14.2 Ir per covered insert on `textreal` (13.9M inserts across 2.434M calls) and 11.4 on `text`. Its fixed per-call prologue is 44.4M on `textreal`, the tail position store is 29.2M, and the pair loops are 94.2M (`textreal` mixes 1.64M strided calls and 0.64M dense calls; `text` is entirely dense at 2.09M calls). The dense pair loop is 15 instructions per two inserts, 129.1M on `text`; its exit branch account is 2.05M mispredicts over 2.09M calls, so the variable trip count leaves about one unavoidable exit miss per call in any branchy loop. `perf stat` per encode reads `textreal` 1,496.7M instructions, 562.9M cycles, 139.9M branches and 5.80M branch misses, and `text` 1,246.4M instructions, 489.9M cycles, 117.0M branches and 5.98M branch misses.

Two byte-identical structural forms were built and refused on wall; their numbers and reopen conditions are in [negative matchers](../negative/matchers.md#r152-lane-11-the-fastest-rows-post-r151-fill-and-fold-forms). Reproduction artifacts live in `zstdx-targets/r152-fast/`: `base-zstdx-bench`, `out/cg-base-{textreal,text}.out`, `out/cg-dbg-{textreal,text}.out`, `out/annot-*.txt`, `out/perf-*.data`, and the two candidate patches and binaries.

## The Best tier's body far-repeat probe (R153)

Recorded 2026-12-16 (R153). The Best rows' per-frame tree domain now reads a bounded body sample on its sparse wide head branch. R134's head statistic (`head_twins` over the first 128 KiB) separates the real classes but cannot see a frame whose head is sparse while its body repeats in multi-megabyte regions; a contiguous body scan over the first 16 MiB with content-defined anchors detects that shape and promotes it to `Far`. The head verdict and every other class stay where they were: a narrow alphabet takes `Near`, a compare-volume head takes `Dense`, a far head takes `Far`, and only the sparse wide `Dense` branch runs the body probe. `bt_domain_class(head)` is unchanged; `bt_domain_class_frame(head, frame, level, shape, ldm_mode, ldm_arming)` resolves the frame class with the shared LDM stand-down, and `MatchGeneratorDriver::adopt_body_domain` applies that decision to a live driver before its first block. Every entry holding the frame body uses it: the single-threaded bulk entry, the multithreaded bulk dispatch and its three `mt_*_for` analysis twins, the MT streaming core's frame planning (owned source and pledged fixed-grid frames), the ST streaming core's owned path and its pledged staging gate. Open unpledged streams keep the 128 KiB head verdict, and the pending first-matching-entry resolve remains that head-only fallback.

**Method.** `encoding::far_screen::body_far_repeat` scans the first `BODY_PROBE_SPAN` = 16 MiB (or the whole frame) as one contiguous span, so nearest-earlier-twin distances stay exact on periodic content: a discontiguous sample would report a far twin whenever the nearer copy fell in an unsampled gap, which made every tiled `text` frame read 15 to 20 percent far mass in the first prototype. The scan fingerprints only content-defined anchors: three consecutive bytes whose folded low nibble `(b ^ (b >> 4)) & 0xF` equals one lane value, selected from 128 spots of 128 bytes across the span whose distinct-byte count is below 75 (uniform random spots read 90 to 111, prose 30 to 47, binary under 72). A uniform random body has no structured spots and skips the scan outright. Anchors feed a packed open-addressed table (`(fp << 32) | pos`) of 64-bit-window fingerprints whose fold is 32 bits; the table stores the latest position per fingerprint, counts anchors whose nearest earlier copy lands in the `Dense` blind band `(4, 8]` MiB as `far`, and promotes when `far >= 16` and `far * 128 >= anchors` (0.78 percent). A near-repeat saturation exit stops the scan once 4 MiB is covered with `far == 0`, `anchors >= 64` and `near * 4 >= anchors`, which ends `text` after its 2.93 MiB period. The scan is AVX-512BW vector code with the portable SWAR twin as fallback, both under the encode-side `SimdTier` clamp. The shared `ldm_serves_far` guard (`params.window >= LDM_MIDSIZE_WINDOW`, the row's LDM capability and arming context, `chain_reach != SHRINK_REACH`, `sampled_distinct >= LDM_SYMS_MIN`) stands the promotion down in `adopt_body_domain` and in the planning helper `bt_domain_class_frame`: at 32 MiB and a 128-plus-symbol head the Dense class's LDM already serves the far repeats, and the wider tree only added compare volume (a 32 MiB duplicate-bearing frame read 20,515,484 B in both Dense and LDM before the guard, 20,522,359 B as Far, at 410 against 745 ms). `bt_domain_needs_body` exposes the same pre-body decision to the streaming planners.

**Subsystem census (release build).** The probe runs only on the sparse wide `Dense` branch, so the near alphabet (`json`, `skewed`, `zeros`), the far head (`jsonreal`) and the compare-volume head (`dll32`, `dll100`) call it zero times; the readings below are direct calls over the first 16 MiB for the record.

| payload | head class | structured spots | lane | anchors | near | far | probe time | notes |
|---|---|---:|---:|---:|---:|---:|---:|---|
| text | Dense (sparse) | 128 | 5 | 356 | 136 | 0 | 380.5 µs | early exit at 4 MiB (full span reads 1397 anchors, 1177 near, 0 far) |
| textreal | Dense (sparse) | 128 | 15 | 1525 | 44 | 1 | 490.5 µs | 0.066 percent far share, below the 0.78 percent bar |
| random | Dense (sparse) | 0 | none | 0 | 0 | 0 | 11.0 µs | structured-spot prefilter skips the scan |
| json | Near | 128 | 4 | 2701 | 0 | 0 | 907.2 µs | not probed by the classifier |
| skewed | Near | 128 | 0 | 4004 | 0 | 0 | 662.2 µs | not probed by the classifier |
| zeros | Near | 128 | 1 | 0 | 0 | 0 | 371.7 µs | not probed by the classifier |
| jsonreal | Far | 128 | 10 | 4832 | 1383 | 61 | 414.8 µs | head already Far; body reading 1.26 percent would clear the bar if it reached it |
| dll32 | Dense (compare-volume) | 128 | 3 | 1198 | 447 | 0 | 143.8 µs | head compare-volume bar stands first |
| dll100 | Dense (compare-volume) | 128 | 3 | 1198 | 447 | 0 | 139.4 µs | same |

Cell cost in the affected single-threaded cells: `random.best` pays 11 µs on its ~15 ms cell (0.07 percent), `textreal.best` pays 0.49 ms on ~2.46 s (0.02 percent), and `text.best` pays 0.38 ms on the ~165 ms cell (0.23 percent, the one measured cell above the round's 0.1 percent target because its period forces a 4 MiB scan). The other 32 MiB corpus cells and every non-btlazy row pay nothing. The direct census timings were taken on the shared host, so treat the absolute microseconds as an upper band; the random and textreal readings sit inside the paired wall noise of `prof enc 13 1` (three pairs: text 0.164/0.172/0.159 s base against 0.172/0.159/0.165 s new, random 0.016/0.016/0.015 against 0.015/0.015/0.015, textreal 2.451/2.475 against 2.468/2.466).

**Fixtures.** The sparse-head duplicated-body fixture is 128 KiB of wide-alphabet sparse bytes followed by a small-alphabet filler (45 symbols, no repeated 64-byte windows) with a copied region at a misaligning offset; the copy lengths and distances vary.

| fixture | frame | copy | Dense baseline | Far probe | delta | wall |
|---|---|---|---:|---:|---:|---|
| `fix12` (unit-test shape) | 12 MiB, full-alphabet random head | 2 MiB at +6 MiB + 1234 | 8,814,893 B | 7,353,505 B | -1,461,388 B (-16.58%) | 0.132 s → 0.161 s (1.22x, `prof enc 13 1`, checksum off) |
| `fix16a_2m` | 16 MiB, printable-ASCII wide head | 2 MiB at +5 MiB + 777 | 11,718,026 B | 10,257,566 B | -1,460,460 B (-12.46%) | 0.174 s → 0.254 s (1.44x, `prof enc 13 1`) |
| `fix16a` | 16 MiB, printable-ASCII wide head | 4 MiB at +6 MiB + 1234 | 11,717,926 B | 8,794,490 B | -2,923,436 B (-24.95%) | 283 ms → 398 ms (`emitframe`, checksummed, roundtrip included) |
| `fix32a` | 32 MiB, printable-ASCII wide head | 4 MiB at +6 MiB + 1234 | 23,419,922 B | 20,500,170 B | -2,919,752 B (-12.47%) | 497 ms → 841 ms (`emitframe`, checksummed) |

The copy-free controls are byte-identical between the two builds (`fix12_nodup` 8,814,912 B, `fix32a_nodup` 23,419,971 B). The 32 MiB full-alphabet random-head duplicated fixture (`fix32`) stays Dense under the LDM guard: both builds emit the same 20,515,484 B, because its random head arms the row's LDM alphabet gate and LDM already matches the 6 MiB copy in the Dense class. The printable-ASCII head clears the 48-symbol near bar (head distinct in 49..128) while staying under the 128-symbol LDM gate, which is the shape the Far tree serves without LDM help.

**Call-site wiring and probe pricing (R153 lane 12).** The frame-body paths now resolve the body evidence once in frame planning, before any job or block. The MT bulk dispatch calls `bt_domain_class_frame` once over the full source before the job grid; the three `mt_job_size_for`/`mt_job_overlap_for`/`mt_frame_strip_for` analysis entries resolve the same way. The MT streaming core's `frame_bt_domain` caches the class for every job: an owned source holds the whole frame already, and a pledged fixed-grid frame whose head takes the sparse wide branch and whose LDM guard does not stand down holds its first post until `min(pledge, 16 MiB)` bytes are buffered, then probes the contiguous buffer once (`bt_body_wait` caches the head decision so later write chunks never rescan the head). Open unpledged streams keep the 128 KiB head verdict without probing. The ST streaming core resolves an owned source through `adopt_body_domain` at construction before its first block; a pledged Best-tier frame stages a contiguous prefix in `staged` behind a two-phase `BodyGate`: 128 KiB for the head decision, then `min(pledge, 16 MiB)` for the body probe, then hands the staged prefix to the window feed. Flush cancels the gate to the head fallback, and write chunking stays byte-neutral because the gate limits depend on the pledge alone. A frame shorter than the 4 MiB dense reach skips the gate, and explicit `LdmMode::Disable`/`Enable`/`Auto` all flow through the same shared guard.

The fixture table for the new entries uses the `fix12` shape (12 MiB, full-alphabet random head, 2 MiB copy at `+6 MiB + 1234`; the base binary already promoted its ST bulk frame):

| entry | fixture frame | copy-free control | note |
|---|---:|---:|---|
| ST bulk | 7,353,505 B | 8,814,912 B | base entry, unchanged |
| MT bulk w4 | 7,353,146 B | 8,814,379 B | base binary read the fixture at 8,814,474 B Dense; one planning probe |
| MT bulk w8 | 7,352,650 B | 8,814,103 B | one planning probe |
| MT stream pledged/owned w4/w8 | equals the same-worker MT bulk frame | same controls | `body_probe_promotes_best_frames_across_entries` |
| ST stream owned/read/write pledged | 7,353,508 B | — | equals across owned, read and write chunking |
| MT stream open unpledged w4 | 8,814,470 B | — | byte-identical base frame, zero body probes |
| ST stream open unpledged w1 | 7,351,333 B | — | base LDM window-64 MiB frame, zero body probes |

The probe cost was re-measured on the release build of this session: direct `body_far_reading` over the first 16 MiB reads `text` 116.1 µs (`pick_body_lane` 22.3 µs, `BodyTwinTable::new` 3.3 µs; early exit at 4 MiB), `textreal` 367.5 µs, and `random` 8.1 µs (structured-spot prefilter skips the scan, and the classifier's LDM guard skips the body probe outright on the 32 MiB random cell). On the quiet-host cell scale (text ~165 ms) the text probe sits at ~0.07 percent and textreal at ~0.016 percent, inside the 0.1 percent target; the earlier 380.5 µs/0.23 percent `text` reading is a slower-host upper band. Paired `prof enc 13` base/new rounds stayed inside the shared-host spread: text 3-iter totals 0.772/0.834/0.939 s base against 0.789/0.808/0.818 s new, random 0.042 s both, textreal 2-iter totals 7.574/8.894 s base against 6.734/8.894 s new. Two probe candidates were priced and refused: checking the near-exit bar every 256 KiB starting at 2 MiB exits `text` at ~3.45 to 3.5 MiB (saving ~0.5 MiB, ~11 µs, ~0.007 percent of the cell), and lowering `near * 4 >= anchors` to `near * 8 >= anchors` exits at ~2.82 MiB (~30 percent of the scan) while widening the periodic near-repeat false-negative class; the original probe stays unchanged. The stream wiring's added work stays inside the same spread: every full-body entry probes once per frame (`body_probe_count` thread-local pins), and the ST pledged gate copies its staged prefix once before handing it to the window feed.

**Gates.** Byte-identical on every existing frame: bulk `dump --all-levels` 98 of 98 files `diff -r` empty; streaming `dump --stream --all-levels` 392 of 392 files byte-identical against the baseline (per-file SHA-256 manifests identical, full 392-file run repeated after the final guard); `dump --levels balanced --workers 8` 7 of 7 files identical; `ratio --no-ref` over the full 120-cell tier sweep reads identical sizes on every cell; `dll32` and `dll100` level-13 `emitframe` frames are byte-identical. `cargo test -p zstdx --lib` debug reads 651 passed, release 646 passed and paranoid 651 passed; `cargo check -p zstdx --no-default-features` is clean. Unit pins: `bt_domain_body_probe_separates_sparse_head_duplicated_body` asserts the fixture's head is Dense, the body promotes it to Far under the 12 MiB window and stands down under a 32 MiB window or takes `Far` when `LdmMode::Disable` removes the LDM arm, and the copy-free control stays Dense with zero far anchors; `bt_domain_class_reads_the_real_heads` asserts both `bt_domain_class` and `bt_domain_class_frame` keep the recorded class on each real payload and that text, textreal and random stay under the promotion bars; `body_probe_promotes_best_frames_across_entries` pins the MT bulk w4/w8, MT stream owned/pledged, ST stream owned/read/write pledged promotion, the one-probe-per-frame count, the chunking-neutral ST write, the open unpledged no-probe fallback and the copy-free control. Lane 12 gates: bulk `dump --all-levels --parallel 4` (98 files) SHA-256 manifests identical; `dump --all-levels --workers 8` (98 files) diff empty across level groups; `dump --stream --all-levels` (392 files) diff empty across level groups; `dump --levels balanced --workers 8` (7 files) diff empty; `ratio --no-ref --parallel 4 --mt-workers 4` 120 cells identical cell for cell. Residual risks: periodic near-repeat frames with a later far duplicate can exit early and keep the baseline Dense class (a false negative only); open unpledged streams keep the head-only fallback because their rolling buffer cannot supply the frame body, and ST pledged streams stage up to 16 MiB before their first block (an extra copy on prose-sized frames); a near-alphabet head stays `Near` even with a duplicated body because probing the cheap near cells would tax `zeros`' 1 ms cell; an owned unpledged frame uses its actual 64 MiB open window, so the LDM guard may stand the promotion down there even when a length-clamped bulk frame promotes; and the LDM guard keys on the driver's settled Dense arm, so a future LDM cost model move should revisit it.

## The row band's compile-time scan profiles (R153 lane 5)

Recorded 2026-12-16 (R153). Base `93349bc7`. `start_matching_row` reads `hash_log`, `attempts`, `lazy_depth`, `min_match` and `max_window` from the block parameters, so every row hash paid a variable `%cl` shift and every search reloaded the per-row constants from the stack. The landed form dispatches once per block on the `ROW_LOG` 4 unramped stock rows (levels 5-9) to const-generic profiles: `L5` and `L6` (`hash_log` 19, attempts 8, lazy 0/1, 2 MiB), `L7` and `L8` (`hash_log` 20, lazy 1/2, 2 MiB), `L9` (`hash_log` 21, attempts 15, lazy 2, 16 MiB) and `L9_LIGHT` (`hash_log` 21, attempts 8, lazy 2, 16 MiB). All other geometries keep the runtime profile: row logs 5 and 6 (levels 10-12, including hash log 22), clamped windows, dictionary rows, the Light attempts diet and ramp-armed frames. `row_hash_at_log`, `RowEmit::<HASH_LOG>` and the profile bodies carry immediate shifts and literal constants. `#[inline(never)]` on the shared impl keeps the fallback body's register allocation equal to the base: `<0, 0, 4, false, false>` compiles to 0x5342 bytes, the base symbol's size.

**Mechanism.** The level-5 and level-6 gains come from `attempts = 8`: the constant trip count makes LLVM fully unroll the phase-1 collection loop eight times, one copy per accepted candidate with the reach-rejected bits looping inside the copy, which removes the loop counter and its branches and gives each candidate store a fixed slot. The level-9 profile keeps `attempts` runtime, because the constant-15 form spills instead of unrolling; that refusal is recorded in [negative matchers](../negative/matchers.md#r153-lane-5-the-row-bands-const-profile-attempts-and-width-forms). The level-9 profile's `hash_log 21`, `lazy_depth 2`, `min_match 5` and `max_window 16 MiB` still cut its instructions 1.0 percent.

**Instructions (`perf stat -e instructions:u,branches:u`, one `prof enc <level> 1` encode).**

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | Δ | base branches | cand branches | Δ |
|---|---:|---:|---:|---:|---:|---:|
| `textreal.l5` | 3,430.3M | 3,325.7M | -3.05 | 370.86M | 322.43M | -13.06 |
| `textreal.l6` | 4,707.4M | 4,469.7M | -5.05 | 549.54M | 473.13M | -13.90 |
| `textreal.l7` | 5,313.8M | 5,153.5M | -3.02 | 680.68M | 668.40M | -1.80 |
| `textreal.l8` | 6,557.2M | 6,486.2M | -1.08 | 887.35M | 880.71M | -0.75 |
| `textreal.l9` | 6,761.1M | 6,692.7M | -1.01 | 937.23M | 930.80M | -0.69 |
| `textreal.l10` | 8,791.1M | 8,791.1M | 0.00 | 1,307.56M | 1,307.54M | 0.00 |
| `textreal.l11` | 11,733.8M | 11,733.8M | 0.00 | 1,846.16M | 1,846.15M | 0.00 |
| `textreal.l12` | 12,822.0M | 12,822.0M | 0.00 | 2,066.07M | 2,066.06M | 0.00 |
| `textreal.l1` | 1,461.7M | 1,461.7M | 0.00 | 131.51M | 131.51M | 0.00 |
| `textreal.l3` | 1,368.6M | 1,368.6M | 0.00 | 160.33M | 160.33M | 0.00 |
| `textreal.l13` | 11,725.1M | 11,725.2M | 0.00 | 1,796.21M | 1,796.21M | 0.00 |
| `textreal.l17` | 40,945.4M | 40,945.4M | 0.00 | 5,778.95M | 5,778.95M | 0.00 |

Other shapes at levels 6 and 9 (same binary, one encode each):

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | Δ | base branches | cand branches |
|---|---:|---:|---:|---:|---:|
| `jsonreal.l6` | 1,578.6M | 1,523.5M | -3.49 | 157.00M | 138.72M |
| `jsonreal.l9` | 1,874.0M | 1,875.1M | +0.05 | 221.18M | 219.53M |
| `json.l6` | 2,702.8M | 2,702.7M | 0.00 | 273.57M | 273.51M |
| `json.l9` | 3,890.7M | 3,890.7M | 0.00 | 409.98M | 409.98M |
| `text.l6` | 3,736.3M | 3,557.1M | -4.79 | 433.26M | 374.28M |
| `text.l9` | 485.5M | 482.0M | -0.71 | 66.82M | 66.42M |
| `dll100.l6` | 8,904.3M | 8,509.8M | -4.43 | 985.17M | 855.82M |
| `dll100.l9` | 8,859.4M | 8,321.5M | -6.07 | 1,062.41M | 957.27M |

**Wall, position-balanced interleaved `prof enc` on one pinned core under the exclusive lock, six pairs a side.** Base and candidate times are per-run means for the listed iteration count; the pair column is the candidate-over-base per-pair delta range.

<!-- prettier-ignore -->
| cell (iters) | base mean | cand mean | mean Δ | median pair Δ | pair range |
|---|---:|---:|---:|---:|---|
| `textreal.l5` (2) | 0.4303 s | 0.4225 s | -1.82% | -1.86% | -2.55 .. -0.23% |
| `textreal.l6` (4) | 1.2097 s | 1.1743 s | -2.92% | -2.86% | -3.30 .. -2.49% |
| `textreal.l7` (2) | 0.7015 s | 0.6882 s | -1.90% | -2.06% | -2.71 .. -0.72% |
| `textreal.l8` (2) | 0.9017 s | 0.8923 s | -1.04% | -0.94% | -1.86 .. -0.56% |
| `textreal.l9` (2) | 0.9123 s | 0.9118 s | -0.05% | -0.16% | -1.41 .. +1.87% |

Four pairs on the controls (`prof enc` iteration counts 4/4/1/1 for l1/l3/l13/l17): `textreal.l1` 0.3992 against 0.3992 s (mean +0.00%, median -0.25%), `l3` 0.4922 against 0.4940 s (mean +0.36%, median +0.30%), `l13` 2.4167 against 2.3640 s (mean -2.18%, median -1.66%, pairs -7.03 .. +2.82%), `l17` 5.1422 against 5.1137 s (mean -0.55%, median +0.66%, pairs -9.11 .. +7.84%). The l13 and l17 instruction counts are identical to the base to four decimal places, so those spreads are machine noise; every control is inside 1.5 percent at both mean and median.

**Verdict: landed for the level-6 target.** `textreal.l6` clears the 2 percent wall bar at -2.92 percent mean and -2.86 percent median with every pair between -3.30 and -2.49 percent, and levels 5, 7 and 8 improve 1 to 2 percent. `textreal.l9` falls short of the bar: its 1.01 percent instruction and 0.69 percent branch cuts land at -0.05 percent mean / -0.16 percent median wall, because the level-9 body keeps `attempts` runtime and the constant-15 attempt is refused in the negative record. `dll100.l9` cuts instructions 6.07 percent under the same profile table.

**Byte gates.** `dump --all-levels` (98 bulk frames), `dump --stream --all-levels --workers 4` (392 stream frames), `dump --levels 5,6,7,8` (28 bulk frames) and its `--stream` twin (112 stream frames) all diff empty against the base binary, 630 frames in total. `ratio --no-ref --parallel 4` over the 120-cell tier sweep is identical. `cargo test -p zstdx`, `cargo test --release -p zstdx`, `cargo test --no-default-features -p zstdx` and `cargo test --profile paranoid -p zstdx` pass; `cargo fmt --all -- --check` is clean.

## The Best tier's compile-time DUBT profiles (R153 lane 13)

Recorded 2026-12-16 (R153). Base `448fa09b`. The Best rows' DUBT finder read `table_log`, `bt_mask`, `max_window`, `nb_compares`, `min_match`, `sufficient_len` and `win_base` from block parameters or fields, so every fill hash, ring-slot mask, admission floor and batch-sort span paid a runtime field load or variable shift. `run_block_lazy` now dispatches once per block to const profiles for the nine stock Best row and domain geometries: levels 13-15 (hash logs 22/23/23, search logs 4/5/6) across `BtDomain` Far, Dense and Near (rings and reaches 2^23, 2^22 and 2^12). `DubtFinder` carries the profile as const generics `HASH_LOG`, `BT_LOG`, `SEARCH_LOG`, `STOCK` (min match 4, sufficient length 32 and the store gate armed) and `ZERO_BASE` (`win_base == 0`), with 0 or false as the runtime sentinel. Dispatch verifies every geometry field, the table and ring lengths and `max_window == 1 << bt_log`; each profile compiles as its own `#[inline(never)] block_lazy_profile` function, and the runtime profile keeps every other variant.

**Mechanism.** Constant folding turns the hash logs into immediate shifts, the ring mask, reach, ring half and search budget into literals, the batch sort's two-min span into one compare, and removes the `min_match == 3` branch and the store-gate branch. The largest term is the window base: the zero-base profile drops its repeated `0x8(%rsp)` reloads and folds the 64-bit absolute-position arithmetic, shrinking `DubtFinder<5,true>`'s outlined `find_best_inner` from 0x19a3 to 0x16da bytes and cutting the finder's callgrind Ir 11.5 percent. The fill loop stays at 25 instructions per pair: the immediate `shr` saves the count register, but loop strength reduction adds an equal set of induction updates, so the fill's Ir is flat and the cell cut comes from the finder and its inlined batch sort. `dll100` slides its window past 64 MiB, so only its first 64 MiB takes the zero-base profile and the remainder keeps the runtime profile; non-zero bases, MT jobs, clamped windows, dictionary rows, the small-src swap rows and the row-9 head all stay on the runtime body.

**Callgrind Ir, 8 MiB `textreal.raw` prefix, `prof enc 13 1`.**

<!-- prettier-ignore -->
| symbol | base Ir | cand Ir | Δ% |
|---|---:|---:|---:|
| whole program | 2,976.6M | 2,650.7M | -10.95 |
| `DubtFinder<5,true>::find_best_inner` | 2,024.9M | 1,792.0M | -11.50 |
| `DubtFinder<5,true,false>::find_best_inner` | 303.2M | 268.8M | -11.35 |

**Instructions, branches and branch misses, one `perf stat` pass of `prof enc 13 1` per cell.**

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | Δ% | base branches | cand branches | Δ% | base misses | cand misses |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `textreal.l13` | 11,844.1M | 10,540.9M | -11.00 | 1,824.0M | 1,707.7M | -6.38 | 149.48M | 148.99M |
| `dll100.l13` | 17,221.1M | 16,280.7M | -5.46 | 2,713.1M | 2,590.9M | -4.51 | 153.20M | 154.70M |
| `jsonreal.l13` | 5,170.8M | 4,507.7M | -12.82 | 917.7M | 818.9M | -10.76 | 52.72M | 46.33M |
| `json.l13` | 5,930.7M | 5,201.2M | -12.30 | 886.6M | 801.4M | -9.61 | 32.69M | 32.35M |

The branch misses stay flat on the two prose and binary cells and fall 10 to 12 percent on `jsonreal` and `json`; the shared host moved the cycle counters of the sequential sessions, so the wall table below is the timing evidence.

**Wall, position-balanced interleaved `prof enc` pairs on one pinned core under the exclusive lock.** The span is the per-pair candidate-over-base delta range.

<!-- prettier-ignore -->
| cell (iters, pairs) | mean Δ | median pair Δ | pair range |
|---|---:|---:|---|
| `textreal.l13` (1, 8) | -3.76% | -3.84% | -7.09 .. -1.23% |
| `dll100.l13` (1, 6) | -3.11% | -2.96% | -4.79 .. -1.92% |
| `jsonreal.l13` (4, 4) | -3.02% | -3.55% | -7.63 .. +2.67% |
| `json.l13` (4, 4) | -8.51% | -8.08% | -9.91 .. -7.98% |
| `textreal.l14` (1, 4) | -3.10% | -3.35% | -4.99 .. -0.73% |
| `textreal.l15` (1, 4) | -3.92% | -3.85% | -6.27 .. -1.70% |

**Controls.** Four pairs each on `textreal` at levels 1, 3, 6 and 9 read +0.06/+0.00%, +0.15/-0.10%, -0.21/-0.09% and -0.14/-0.11% mean/median wall, all inside 1.5 percent. The opt and ultra rows keep the runtime path untouched: one `perf stat` pass per cell reads `textreal.l17` 41,066.2M to 41,068.1M instructions, `l19` 66,840.4M to 66,840.4M, `jsonreal.l17` 25,325.6M to 25,324.5M, `l19` 47,770.0M to 47,770.0M, `dll100.l17` 59,560.6M to 59,568.2M and `l19` 106,639.6M to 106,636.3M, with cycle readings inside the host's noise band.

**Verdict: landed.** `textreal.l13` clears the 2 percent wall bar at -3.76 percent mean and -3.84 percent median over eight pairs, and `dll100.l13` clears it at -3.11 percent mean and -2.96 percent median over six pairs with every pair below -1.9 percent. Levels 14 and 15 improve 3 to 4 percent, and the `json` Near class reads -8.51 percent wall at -12.30 percent instructions. The controls stay flat and the opt/ultra rows are instruction-identical.

**Byte gates.** `dump --all-levels --parallel 3` (98 bulk frames) and `dump --stream --levels 13,14,15 --parallel 4` (84 stream frames) diff empty directly against the base binary. `dump --stream --all-levels --parallel 1` (392 stream frames) diffs empty against the shared R153 base stream dump at `zstdx-targets/r153-entropy/dump-base-stream`, which this lane checked identical to its own base binary on the levels 1, 3, 9 and 13 stream subsets (112 frames). `ratio --no-ref --parallel 3` over the 120-cell tier sweep is identical. The `encoding::` suites pass at 197 tests in debug, 193 in release, 127 with `--no-default-features` and 197 under `--profile paranoid`; `cargo fmt --all -- --check` is clean.

Reproduction. Base and candidate binaries, the perf and A/B logs and the ratio cells are under `zstdx-targets/r153-dubt-const/` (`zstdx-bench-base`, `zstdx-bench-final`, `perf-l13.log`, `ctrl-pf.log`, `ratio-base.cells`, `ratio-final.cells`). Wall: `prof enc <level> <iters> bench/corpus/<shape>.raw` with position-alternating base/final pairs on one pinned core under `flock -x /tmp/myflock.lock`. Gates: `dump <dir> --all-levels --parallel 3`, `dump <dir> --stream --all-levels --parallel 1`, `dump <dir> --stream --levels 13,14,15 --parallel 4`, `ratio --no-ref --parallel 3`, and `cargo test -p zstdx --lib encoding::` in the four profiles.
## The row and chain bands' compile-time scan profiles (R153 lane 10)

Recorded 2026-12-17 (R153). Base `6bf99432`. The `ROW_LOG` 4 profiles landed in [the lane-5 record](#the-row-bands-compile-time-scan-profiles-r153-lane-5) left row logs 5 and 6 and the stock chain row on the runtime body. `start_matching_row` now also dispatches `ROW_LOG` 5/6 stock rows to profiles: `L10` (`ROW_LOG` 5, `hash_log` 21, attempts 31, lazy 2, min match 5, 4 MiB), `L11` (`ROW_LOG` 6, `hash_log` 21, attempts 63, lazy 2, 4 MiB) and `L12` (`ROW_LOG` 6, `hash_log` 22, attempts 63, lazy 2, 4 MiB). The dispatch tuple carries `ROW_LOG`, excludes dictionary rows and ramped frames, and keeps the runtime body for clamped windows, Light attempts, dictionaries and unknown geometries. `start_matching_chain` dispatches the stock level-9 chain row (`hash_log` 21, search depth 8, lazy 2, min match 5, non-dictionary) to two profiles keyed on the effective search reach: `L9_KEEP` at the stock 4 MiB `chain_reach` and `L9_SHRINK` at the reach probe's 4 KiB `SHRINK_REACH`. Small-dictionary rows, ramp-armed frames and forced geometries stay on the runtime body, and the `#[inline(never)]` impls keep the profile and fallback symbols separate.

**Ramp binding.** Every profile now binds `RampGate::OFF` when the frame is disarmed: the row dispatch only reaches profiles through the `RAMPED == false` arm, and the chain dispatch checks `!self.ramp.is_armed()`. The runtime bodies keep reading the field. The gate's `end != 0` checks were live in the row lazy walk, the emit rep continuation and the inlined `chain_search` candidate loop even on bulk single-threaded frames; deleting them is byte-identical because a disarmed gate returns false at every call site. This fold also improves the landed `ROW_LOG` 4 profiles: `textreal.l5/l6/l7/l8/l9` cut a further 2.69/3.05/0.98/2.10/2.02 percent of instructions over the base profiles. The chain profile additionally folds the dictionary flag false, keeps the runtime `ChainHashWidth` mask per the lane-5 width refusal, and passes the compile-time hash log into the scan's five hash sites.

**Instructions (`perf stat -e instructions:u,branches:u`, one `prof enc <level> 1` encode).**

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | Δ | base branches | cand branches | Δ |
|---|---:|---:|---:|---:|---:|---:|
| `json.l9` (chain shrink) | 3,890.7M | 3,138.3M | -19.34 | 409.99M | 366.18M | -10.68 |
| `jsonreal.l9` (row) | 1,875.1M | 1,820.3M | -2.92 | 219.53M | 219.39M | -0.07 |
| `textreal.l9` (row) | 6,692.7M | 6,557.2M | -2.02 | 947.78M | 947.13M | -0.01 |
| `text.l9` (row) | 485.5M | 482.0M | -2.11 | 66.82M | 66.42M | -0.07 |
| `textreal.l5` | 3,325.7M | 3,236.1M | -2.69 | 340.00M | 336.26M | -1.10 |
| `textreal.l6` | 4,469.7M | 4,333.3M | -3.05 | 490.02M | 483.45M | -1.34 |
| `textreal.l7` | 5,153.5M | 5,103.0M | -0.98 | 686.19M | 688.93M | +0.40 |
| `textreal.l8` | 6,486.2M | 6,350.1M | -2.10 | 898.85M | 899.03M | +0.02 |
| `textreal.l10` | 8,791.1M | 8,638.1M | -1.74 | 1,307.54M | 1,294.79M | -0.98 |
| `textreal.l11` | 11,733.8M | 11,547.7M | -1.59 | 1,846.15M | 1,803.46M | -2.31 |
| `textreal.l12` | 12,822.0M | 12,637.2M | -1.44 | 2,066.06M | 2,023.81M | -2.05 |

**Wall, position-balanced interleaved `prof enc` under the exclusive lock, two iterations per process.** Six pairs for `json.l9`, four pairs for the rest; the machine carried neighbor jobs during the window, so the pair spreads are wide. Re-running the same pairs moved individual cells by several points; the signs below hold on both the mean and the median except where noted.

<!-- prettier-ignore -->
| cell (iters) | base mean | cand mean | mean Δ | median pair Δ | pair range |
|---|---:|---:|---:|---:|---|
| `json.l9` (2) | 0.4337 s | 0.3433 s | -20.04% | -18.66% | -37.41 .. -10.55% |
| `jsonreal.l9` (2) | 0.3293 s | 0.3167 s | -3.78% | -4.30% | -7.44 .. +0.91% |
| `text.l9` (2) | 0.0772 s | 0.0735 s | -4.59% | -4.23% | -12.50 .. +2.60% |
| `textreal.l9` (2) | 0.9635 s | 0.9158 s | -4.89% | -5.95% | -6.81 .. -0.86% |
| `textreal.l10` (2) | 1.1772 s | 1.1678 s | -0.80% | -0.33% | -4.39 .. +1.86% |
| `textreal.l11` (2) | 1.4587 s | 1.4218 s | -2.56% | -2.25% | -6.06 .. +0.33% |
| `textreal.l12` (2) | 1.9413 s | 1.9078 s | -1.74% | -2.33% | -3.46 .. +1.17% |

**Verdict: landed for the level-9 chain and the row band's ramp binding.** `json.l9`, the only stock cell that takes the balance-chain storage on its narrow head, clears the 2 percent wall bar by a wide margin: the chain profile removes the per-candidate ramp checks, folds the dictionary flag and search depth, and makes the hash shift immediate; every one of the six pairs is negative and the mean is -20.04 percent. The disarmed-ramp binding lifts the row level-9 twin cells `textreal.l9`, `jsonreal.l9` and `text.l9` to -4.89, -3.78 and -4.59 percent mean wall. The `ROW_LOG` 5/6 profiles carry consistent instruction and branch cuts (`textreal.l10/l11/l12` -1.44 to -1.74 percent Ir and -0.98 to -2.31 percent branches) that convert to -2.56 percent mean wall on `textreal.l11`; `l10` and `l12` read positive directionally but sit near or under the 2 percent bar on this noisy window, so their wall verdict is sub-bar rather than a refusal: the profiles share the dispatch and removal is not justified by the instruction evidence. Controls `l1/l3/l13/l17` execute the fast/dfast/btlazy/opt bodies untouched by this change.

**Byte gates.** `dump --levels 5,6,7,8,9,10,11,12` bulk over the seven-shape corpus, one level per base/candidate diff pass, is identical (56 frames); the earlier lane-5 full `dump --all-levels` (98 frames) and 392-frame stream sweep were identical before this change and the ramp binding is a no-op on armed paths because the dispatch excludes armed frames. Post-change stream frames via `emitframe --stream` with `--pledge` at workers 1 and 4 are byte-identical on `json.l9`, `textreal.l9`, `jsonreal.l9`, `textreal.l11`, `jsonreal.l12`, `textreal.l6` and `json.l10` (14 frames, both paths). `cargo test -p zstdx match_generator` passes in debug, release, no-default-features and paranoid; `cargo fmt --all` is clean.

## The opt and ultra rows' compile-time scan profiles (R153 lane 14)

Recorded 2026-12-16 (R153). Base `3712848a`. `opt::Finder` read `table_log`, `mls`, `bt_mask`, `min_match`, `sufficient_len`, `nb_compares`, `insert_compares` and `hash3_log` from the block parameters, so every tree insert and search paid a runtime hash-width dispatch and a variable shift, and the insert descent rebuilt the ring mask and candidate budget per call. On `textreal.l17` `perf record` cycles put 49.7 percent in `get_all_matches`, 29.1 in the inlined fill and descent (`update_tree`) and 20.4 in `run_once`. On `jsonreal.l19` they put 56.5 percent in `get_all_matches`, 15.6 in `run_once`, 12.7 in `update_tree`, 11.3 in `price_set_avx2` and 3.4 in `count_from`; the 8 MiB `textreal.l19` callgrind baseline reads 15.756G instructions, of which `get_all_matches` is 11.639G, `price_set_avx2` 1.889G, `run_once` 1.616G and `update_tree` 0.341G.

**Mechanism.** `run_block` selects one profile per block (`select_profile`) from the exact knob tuple, `ultra`, geometry lengths (`table.len() == 1 << 22`, `bt.len() == 2 << bt_log`, `hash3.len() == (hash3_log > 0) << hash3_log`), the `pays_gate` flag and the MT/dictionary gates (`strip_top == 0 && strip_base == 0 && !dict_prefix`). The profiles cover the six stock knob tuples: `OPT16` and `OPT17` (`mls` 4, `min_match` 4, `bt_log` 22, no hash3, `sufficient_len` 48/64, `search_log` 5, `insert_log` 4), `ULTRA18` (`search_log` 6, `sufficient_len` 64, `bt_log` 23), `ULTRA19` (rows 19 and 20: `search_log` 7, `sufficient_len` 256, `bt_log` 23), `ULTRA21` (`search_log` 7, `sufficient_len` 512, `bt_log` 24) and `ULTRA22` (`search_log` 8, `sufficient_len` 999, `bt_log` 24), all with `table_log` 22 and the ultra rows at `mls` 3, `min_match` 3 and `hash3_log` 17. Clamped, dictionary, small-source and MT-strip frames keep `PROFILE = RUNTIME`, which reads the parameters as before. `Finder` and `run_once_impl` carry the profile as a const generic; `#[inline(never)]` keeps each profile body and the runtime body independent, and the dispatch wrappers `run_once_profile_opt` and `run_once_profile_ultra` are the only profile-id switches. The profile bodies fold the hash width to immediate shifts, the ring mask and ring positions to immediates, `mls` and `min_match` dispatch away, the rep width branch and the hash3 phase on non-ultra rows out, `nb_compares`/`insert_compares` to fixed budgets, `sufficient_len` into the early exits, and the strip crossing check out of the body.

The search domain (`max_window`) stays runtime because the LDM armed class widens it with the source length (`1 << 25` on a 32 MiB source, `1 << 26` on `dll100`), and the ldm feed selection reads it once per call. The profile `get_all_matches` bodies shrink to 0x7cd bytes on `OPT16`/`OPT17` and 0xb36 on the ultra rows against the runtime body's 0xbe4 and the base 0xbb6; the `fill_sweep` bodies read 0x4d6 and 0x4f9 against the base `update_tree` 0x694. The runtime fallback symbols are 0xbe4 (`get_all_matches`) and 0x6d4 (`fill_sweep`) against the base 0xbb6 and 0x694; a 64 KiB clamped `l19` cell (`jsonreal` head) reads +0.45 percent instructions and -1.5 percent wall, and the MT8 cells stay inside 0.6 percent instructions. The unchecked head-slot load/store form was dropped: although it removes the table bounds check, it re-rolled the ultra descent's register allocation and cost +2.6 percent instructions on `textreal.l19` (65.850G to 67.663G on the same profile without the unchecked form), while the checked form keeps that cell at 65.906G against the base 66.683G.

**Instructions and branches (`perf stat -e cycles:u,instructions:u,branches:u,branch-misses:u`, one `prof enc <level> 1` encode per cell).**

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | Δ | base branches | cand branches | Δ | base cycles | cand cycles | Δ |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `textreal.l16` | 39,961.5M | 38,319.5M | -4.11% | 5,633.52M | 5,235.60M | -7.06% | 23.525G | 22.793G | -3.11% |
| `textreal.l17` | 40,945.4M | 39,299.5M | -4.02% | 5,778.95M | 5,379.94M | -6.91% | 26.275G | 24.997G | -4.86% |
| `textreal.l18` | 65,486.8M | 64,693.9M | -1.21% | 9,440.21M | 9,280.58M | -1.69% | 44.951G | 44.545G | -0.90% |
| `textreal.l19` | 66,683.0M | 65,905.8M | -1.16% | 9,635.92M | 9,474.34M | -1.68% | 45.408G | 45.117G | -0.64% |
| `textreal.l20` | 67,732.5M | 66,994.3M | -1.09% | 9,795.05M | 9,634.74M | -1.64% | 48.955G | 48.578G | -0.77% |
| `textreal.l21` | 70,149.2M | 69,431.4M | -1.02% | 10,147.86M | 9,989.35M | -1.56% | 56.882G | 55.472G | -2.48% |
| `textreal.l22` | 70,422.2M | 69,707.3M | -1.02% | 10,186.03M | 10,027.52M | -1.56% | 56.903G | 55.822G | -1.90% |
| `jsonreal.l17` | 25,250.4M | 24,204.0M | -4.14% | 3,896.86M | 3,634.41M | -6.74% | 10.216G | 9.932G | -2.78% |
| `jsonreal.l19` | 47,676.7M | 46,983.2M | -1.46% | 7,244.23M | 7,097.50M | -2.03% | 19.671G | 19.258G | -2.10% |
| `json.l17` | 42,688.3M | 41,105.0M | -3.71% | 6,122.42M | 5,737.10M | -6.29% | 20.027G | 19.386G | -3.20% |
| `json.l19` | 116,605.5M | 116,341.5M | -0.23% | 16,618.39M | 16,376.52M | -1.46% | 49.631G | 49.488G | -0.29% |
| `text.l17` | 3,113.7M | 2,976.4M | -4.41% | 449.96M | 416.25M | -7.49% | 1.359G | 1.306G | -3.92% |
| `text.l19` | 5,369.7M | 5,290.5M | -1.48% | 792.84M | 774.69M | -2.29% | 2.198G | 2.173G | -1.12% |
| `dll100.l17` | 59,321.3M | 56,632.7M | -4.53% | 8,710.18M | 7,964.83M | -8.58% | 32.853G | 31.844G | -3.07% |
| `dll100.l19` | 106,327.1M | 104,579.3M | -1.64% | 15,518.57M | 15,145.88M | -2.40% | 54.542G | 53.884G | -1.21% |

**Wall, position-balanced interleaved `prof enc <level> 1` on one pinned core under the machine lock.** Ratios are candidate over base; the pair range is the full set of per-pair ratios. `l17` clears the 2 percent bar on `textreal`, `jsonreal` and `dll100`, and the ultra row clears it on `jsonreal` and `dll100`; `textreal.l19` stays below the bar at -0.7 percent median.

<!-- prettier-ignore -->
| cell | pairs | base mean | cand mean | mean Δ | median pair Δ | pair range |
|---|---:|---:|---:|---:|---:|---:|
| `textreal.l17` | 6 | 4.958 s | 4.831 s | -2.55% | -2.71% | -4.05 .. -0.57% |
| `jsonreal.l17` | 6 | 1.938 s | 1.879 s | -3.08% | -3.00% | -3.85 .. -2.64% |
| `dll100.l17` | 4 | 6.201 s | 6.012 s | -3.04% | -2.98% | -3.40 .. -2.83% |
| `jsonreal.l19` | 5 | 3.743 s | 3.655 s | -2.33% | -2.24% | -2.81 .. -2.12% |
| `dll100.l19` | 4 | 10.289 s | 10.088 s | -1.95% | -1.98% | -2.35 .. -1.48% |
| `textreal.l19` | 5 | 8.711 s | 8.670 s | -0.48% | -0.73% | -1.30 .. +1.03% |

Controls on `textreal` over the same pinned core, candidate over base per-pair medians: `l1` (iters 20, six pairs) +0.66%, `l3` (iters 10, six pairs) -0.20%, `l6` (iters 5, six pairs) +0.27%, `l9` (iters 4, six pairs) -0.27%, `l13` (one iteration, ten pairs) +0.17% median and +0.25% mean with a -3.8 to +3.4 percent layout spread. The clamped 64 KiB fallback cell (`l19`, iters 100, six pairs) reads -1.47% median. The MT fallback cells read `textreal.l19` MT8 +0.58 percent instructions and `jsonreal.l17` MT8 -0.54 percent. Every control is inside the 1.5 percent bar.

**Verdict: landed for the opt and ultra rows.** `textreal.l17`, `jsonreal.l17`, `dll100.l17` and the ultra `jsonreal.l19` and `dll100.l19` cells clear the 2 percent wall bar while the six stock rows all cut instructions 1.0 to 4.5 percent; the runtime fallback carries its recorded +0.45 percent instruction residue and the controls stay flat.

**Gates.** `dump --all-levels` (98 bulk frames), `dump --stream --all-levels --parallel 2` (392 stream frames, covering the stream twin of the 16-22 rows), `dump --levels 16,17,18,19,20,21,22 --parallel 2` (49 bulk frames, plus its stream twin split as 16-19 and 20-22, 196 frames) all diff empty against the base binary. `ratio --no-ref --parallel 4` over the 120-cell tier sweep is identical. `cargo test -p zstdx` (646 library tests plus integration and doctests), `cargo test --release -p zstdx`, `cargo test --profile paranoid -p zstdx` and `cargo test -p zstdx --no-default-features` pass; `cargo fmt --all -- --check` is clean and `cargo clippy --release -p zstdx --all-targets` adds no warning in the touched files.

Reproduction. Binaries are `/root/programs/fork/zstdx-targets/r153-optconst/zstdx-bench-base` and `zstdx-bench-cand`; wall cells use `taskset -c 16 <binary> prof enc <level> 1 <payload>`; counters use `perf stat -x, -e cycles:u,instructions:u,branches:u,branch-misses:u` around the same command. Corpus fingerprints match the J2 section: `textreal.raw` `7b761c83755b8efb`, `jsonreal.raw` `bd4618ad550291b3`, `json.raw` `7630a167b1692a09`, `text.raw` `f6d7f4f79cb4c8ac`, `dll100.raw` `5ef484e5138aa800`.

## The DUBT batch sort's ring-line hints (R154 lane A)

Recorded 2026-12-17 (R154). Base `da9b8fd8`. R143 landed the ring slot-pair read with two child ring-line hints in `find_best_inner`'s sorted descent. The batch sort in `insert_dubt1` owns the larger share of the tier's steps, 91,290,110 of textreal's 145,529,598 count calls, and loaded its child link after the ordering compare. `insert_dubt1` now reads the node's 8-byte slot pair and hints both child ring lines before the ordering compare, gated to the stock Dense and Far profiles (`BT_LOG >= 22`). The Near profile and the runtime profile keep the plain loads. Near's 32 KiB ring stays in L1 and its issue-bound cell loses to the added instructions, which measured `json.l13` +1.6 percent wall with the hints ungated. The pair halves swap on big-endian as in the sorted descent.

**Mechanism.** Each batch-sort step reads a random child ring line from the 32 to 64 MiB ring behind the ordering compare. The pair read supplies both child addresses and the hints start both lines before the compare, so the next step's ring pair arrives warm. The hint trades instructions for fills. On `textreal.l13` whole-encode instructions rise 10,397.5M to 11,338.3M (+9.0 percent) while `ls_dmnd_fills_from_sys.all` falls 172.3M to 141.2M (-18.0 percent), and the wall follows the fill term as R143 recorded for the sorted descent.

**Counters** (`perf stat -x, -e instructions:u,cycles:u,ls_dmnd_fills_from_sys.all -- prof enc 13 1 <payload>`, one pass per cell):

<!-- prettier-ignore -->
| cell | base Ir | cand Ir | base fills | cand fills |
|---|---:|---:|---:|---:|
| `textreal.l13` | 10,397.5M | 11,338.3M | 172.3M | 141.2M |
| `text.l13` | 1,110.2M | 1,178.0M | 32.2M | 30.5M |
| `dll100.l13` | 15,878.1M | 16,266.1M | 283.0M | 270.7M |

`text.l13` cycles read 796.1M to 785.3M (-1.35 percent, single pass) and `dll100.l13` cycles read 13.001G to 12.916G (-0.66 percent).

**Wall.** Position-balanced interleaved `prof enc` rounds on one pinned core under the exclusive machine lock, order swapped per pair, the mean of the two position medians as the ratio:

<!-- prettier-ignore -->
| cell (pairs) | base median s | cand median s | ratio | delta |
|---|---:|---:|---:|---:|
| `textreal.l13` (12) | 2.1270 | 2.0820 | 0.9783 | -2.17% |
| `textreal.l14` (4) | 2.5710 | 2.4775 | 0.9657 | -3.43% |
| `text.l13` (10, iters 10) | 1.5585 | 1.5380 | 0.9812 | -1.88% |
| `dll100.l13` (8) | 2.6230 | 2.6030 | 0.9932 | -0.68% |
| `jsonreal.l13` (6) | 0.6205 | 0.6195 | 0.9977 | -0.23% |
| `json.l13` (10) | 0.3450 | 0.3490 | 1.0116 | +1.16% |

Three further `textreal.l13` sessions on the same Dense code read a 0.9780 mean-of-position-median ratio over twelve pairs, a 0.9798 all-pair median over twelve pairs and a 0.9747 mean-of-position-median ratio over eight pairs. `skewed.l13` and `random.l13` read flat, and levels 1, 3, 6, 9 and 17 keep their base instruction counts to four decimal places. `json.l13` resolves Near and takes no hints, so its +1.16 percent is the shared function's layout roll.

**Gates.** `dump --all-levels --parallel 3` (98 bulk frames) and `dump --stream --levels 13,14,15 --workers 4 --parallel 3` (84 stream frames) both `diff -r` empty against the base binary. `cargo test -p zstdx --lib` passes 652 tests, `--release` 647, `--profile paranoid` 652, and `--no-default-features` 343. `cargo fmt --all -- --check` is clean.

The rejected hint placements are in [negative/matchers.md](../negative/matchers.md#r154-lane-a-the-dubt-batch-sort-hint-variants). Reproduction binaries are `zstdx-targets/r154-a/zstdx-bench-base` and `zstdx-bench-final`, with the patch at `zstdx-targets/r154-a/r154a-final.patch`.

## The lazy band's level-6 cells at R154 (R154 lane E)

Recorded 2026-12-17 (R154). Base `fac6c1e9`. The R153 row profiles moved the five level-6 cells to parity or ahead on three of the five shapes. `matrix --mode enc-st --full-ladder --level 5,6,7,9` over json, text, jsonreal, textreal and dll100 (`--parallel 1 --budget-ms 150`, two position-balanced stock rounds, cells are ruz bytes and MiB/s of raw against the bundled libzstd 1.6.0; x is `AbReport::print`'s duration ratio, zstdx time over zstd time):

<!-- prettier-ignore -->
| cell | ruz bytes | ruz MiB/s | zstd MiB/s | x |
|---|---:|---:|---:|---:|
| `textreal.l6` | 11,001,814 | 108.5 | 113.0 | 1.043 |
| `text.l6` | 7,458,974 | 138.5 | 142.0 | 1.023 |
| `dll100.l6` | 28,324,150 | 180.0 | 176.5 | 0.979 |
| `json.l6` | 5,033,697 | 198.0 | 185.0 | 0.938 |
| `jsonreal.l6` | 3,348,276 | 304.0 | 295.0 | 0.972 |

The band's remaining wall is therefore the two prose cells, at 2.3 and 4.3 percent behind the reference in this session. The R150 chain-row substitution was re-measured on this base with the R129 throwaway `apply_level` arm latch, adding `dll100.l6` to the four shapes R150 measured. `chain(H19, C21, W21, 8, lazy 1)` loses 8.4 to 39.9 percent of wall on all five cells and sits 10.1 to 33.7 percent under the shipped ladder's chord, so the wider row lead closes the class axis on the fifth shape as well. Four structural alternatives were built and refused: the covered fill's write-intent and one-ahead read prefetch forms, the `row(H20)` const-profile geometry, the `L5`-`L9` dictionary-flag fold, and a seedless-phase ablation that halves the row body at identical bytes. No encoder code lands; the refusal records and artifacts are in [negative/matchers.md](../negative/matchers.md#r154-lane-e-the-level-6-chain-arm-and-structural-alternatives-refused).


## The Best tier's DUBT sample-line census (R154 lane K)

Recorded 2026-12-17 (R154). Base `5fe1f254`. This census priced the Best tier's R154 lane K forms, all refused in [negative matchers](../negative/matchers.md#r154-lane-k-the-best-tiers-sliding-profile-and-prefetch-forms-refused). A debug-info release build (`RUSTC_WRAPPER= RUSTFLAGS="-C debuginfo=2 -C strip=none"`) was profiled with `perf record -F 4000 -e cycles:u` and `-e branch-misses:u` over `prof enc 13 1 bench/corpus/textreal.raw` (8,718 cycle samples; 146.1M branch misses in the second capture).

**Symbol shares.** Two instantiations carry the cell: `<DubtFinder<5, true, true, 22, 22, 4, true, true>>::find_best_inner` 63.59 percent of cycle samples and `<DubtFinder<5, true, false, 22, 22, 4, true, true>>::find_best_inner` 26.18 percent, the Dense profile in the `RepProbes::Full` and `Rep0` forms (the driver's rep verdict switches most blocks to `Rep0`). The two `block_lazy_profile::<22, 22, 4, true, ...>` drivers carry 6.47 and 2.85 percent, `encode_sequences_bmi2` 0.39, and every remaining symbol under 0.1. The branch-miss capture splits the same way: 63.56, 26.54, 6.71 and 2.85 percent. `perf stat` reads the cell at 11,338.0M instructions and 11,032.0M cycles (IPC 1.03) with 141.2M `ls_dmnd_fills_from_sys.all` demand fills; the 32 MiB cell is latency-bound at IPC 1.05.

**Sample lines inside the `Full` Dense profile**, as shares of that symbol's samples. The lines are the dependent loads and the branch inputs that wait on them, with skid attributed to the next instruction:

<!-- prettier-ignore -->
| site | share | detail |
|---|---:|---|
| unsorted-chain slot read and `UNSORTED` test | 9.84 | first dependent ring line behind the hash-head load |
| batch-sort loop candidate window word | 9.56 | `win[cidx]` of each sort step, un-hinted |
| batch-sort loop node pair read | 5.99 + 3.51 | second figure is the second child hint behind the pair |
| sorted-descent candidate window word | 7.29 | `win[cidx]` of each descent step, un-hinted |
| hash-head table read | 4.59 | the function's entry line |
| sorted-descent node pair read | 4.20 + 1.55 | pair load and the hint behind it |
| sort prologue (`w0`/`w8` pair) and exit null stores | 1.70 + 1.48 + 1.28 | per sorted node |

**Inside the profile driver**, the fill owns the largest term: `*slot = *table.add(h)` reads 24.1, 12.8 and 8.0 percent of the driver's samples at its odd peel and the two pair positions, the store waiting on the random 16 MiB head-table load; the pair loop body is 24 instructions per two positions.

**The measured forms.** Instructions, cycles and L1 demand fills are one pass per cell and binary; walls are position-balanced interleaved pairs. The sliding profile's control row is the zero-base cell that the patch leaves on the same profile code, included because the added monomorphizations rolled its driver.

<!-- prettier-ignore -->
| form, patch under `zstdx-targets/r154-k/` | cell | instructions | cycles | L1 demand fills | wall |
|---|---|---:|---:|---:|---|
| nonzero-base profiles, `r154k-slide-profiles.patch` | `dll100.l13` | 16,265.6M -> 16,009.0M (-1.58%) | same pass | 270.2M -> 263.8M | -1.80% mean over 4 pairs; -0.75% position median over 8 |
| same, zero-base control | `textreal.l13` | 11,338.0M -> 11,210.7M (-1.12%) | noisy session | not quoted | +1.62% mean over 4 pairs; +1.20% position median over 8 |
| insertion-path prefetches, `r154k-insert-path-pf.patch` | `textreal.l13` | 11,338.0M -> 11,533.8M (+1.73%) | 11,031.8M -> 11,153.0M | 141.18M -> 107.13M (-24.1%) | +0.83% mean over 4 pairs |
| head ring-line hint only, `r154k-head-ring-pf.patch` | `textreal.l13` | 11,338.0M -> 11,369.9M (+0.28%) | 11,031.8M -> 11,120.7M | 141.18M -> 135.84M (-3.8%) | +0.62% mean over 4 pairs |
| sort child window-line hints, `r154k-sort-win-pf.patch` | `textreal.l13` | 11,338.0M -> 12,638.9M (+11.47%) | 11,031.8M -> 11,033.8M | 141.18M -> 111.17M (-21.3%) | +1.44% mean over 4 pairs |
| field hoisting, `r154k-fieldhoist.patch` | `dll100.l13` | 16,265.6M -> 16,279.8M (+0.09%) | same pass | noisy session | not measured |

MT cells under the sliding profiles, `matrix --mode enc-mt --mt-grid --level 13 --mt-workers 8 --budget-ms 150`, two alternating invocations per side: `dll100.best.mt8` x0.488/0.484 to x0.480/0.477, `textreal.best.mt8` x0.688/0.676 to x0.669/0.690. The forms' wall spread on the shared host was 4 to 8 percent per pair in the loaded sessions, which is why the refusal rests on the deterministic instruction counts and the quiet-window sessions beside them.

## The btlazy finder's long-match fill skip (R155 lane F)

Recorded 2026-12-17 (R155). Base `964c9f8f`. `block_lazy_segments` now advances `next_update` to `max(next_update, match_end - 8)` after an emitted match longer than `LONG_MATCH_FILL_SKIP = 1024`, at both the lazy emission and the immediate offset-2 rep chain. The tree descent already applies the same last-eight-byte cursor to a candidate match (`match_end - 8`); long emitted matches now apply it at emission, leaving the searched and emitted positions indexed and skipping the interior positions of matches over 1 KiB. The skipped positions are interior to a long match and rarely win as candidates, while the fill dominates long-match shapes: on `text.l13` the fill is about 24 percent of cycles and the skip cuts wall 31.8 percent; `dll100.l13` drops 5.1 percent wall and 2.2 percent instructions, with searches 17.615M to 17.513M, sorts per search 1.022 to 0.968 and sort compares per search 4.055 to 3.910. `textreal.l13` is flat: its long-match share is small, so the skip moves its events under 0.5 percent and its wall stays inside the host's spread; its 13-15 bytes stay slightly denser.

**Threshold sweep.** Byte deltas are deterministic frame bytes against base at level 13 on the five 32 MiB shapes (negative is denser). The wall rows are locked position-balanced interleaved `prof enc` pairs with the candidate-over-base position-median average; the probe binaries are `probe-skip{64,128,256,512,1024,2048}` under `zstdx-targets/r155-f/`.

| threshold | textreal ΔB | dll100 ΔB | text ΔB | jsonreal ΔB | json ΔB |
|---|---:|---:|---:|---:|---:|
| 64 | +2,740 (+0.027%) | +32,530 (+0.166%) | +516 (+0.083%) | +44,203 (+1.54%) | 0 |
| 128 | +694 (+0.0069%) | +23,683 (+0.121%) | -76 (-0.012%) | +36,430 (+1.27%) | 0 |
| 256 | -233 (-0.0023%) | +20,908 (+0.107%) | -168 (-0.027%) | +24,878 (+0.865%) | 0 |
| 512 | -51 (-0.0005%) | +20,067 (+0.103%) | +16 (+0.003%) | +13,072 (+0.455%) | 0 |
| 1024 (landed) | -15 (-0.0001%) | +19,533 (+0.100%) | -3 (-0.0005%) | +10,709 (+0.372%) | 0 |
| 2048 | 0 | +19,096 (+0.098%) | -6 (-0.0010%) | +8,222 (+0.286%) | 0 |

The threshold trades wall for `jsonreal` bytes: T=256 reads `jsonreal.l13` -25.4 percent wall for +0.865 percent bytes, T=1024 reads -16.1 percent wall for +0.372 percent bytes, and T=2048 reads -14.4 percent for +0.286 percent. `dll100.l13` wall is -4.9, -5.1 and -4.2 percent at T=256, 1024 and 2048; `textreal.l13` reads -0.07, -0.51 and -1.27 percent with the host's order spread, so no threshold moves `textreal` past the round's 2 percent bar. `text.l13` reads -30.9 percent at T=2048 and -31.8 percent at T=1024. T=1024 was taken as the wall/density point.

**Final wall, locked position-balanced A/B against `zstdx-bench-base`, one pinned core, order swapped per pair.** The pos-median delta is the mean of the base-first and candidate-first pair medians; the spread is the all-pair ratio range.

| cell (iters, pairs) | base median s | cand median s | pos-median Δ | all-pair median | spread |
|---|---:|---:|---:|---:|---|
| `dll100.l13` (1, 8) | 2.4925 | 2.3595 | -5.10% | 0.9486 | 0.9178 .. 0.9667 |
| `dll100.l13` repeat (1, 6) | 2.6100 | 2.4655 | -5.03% | 0.9497 | 0.9254 .. 0.9773 |
| `text.l13` (2, 6) | 0.3230 | 0.2210 | -31.83% | 0.6817 | 0.6687 .. 0.7194 |
| `text.l13` repeat (2, 4) | 0.3315 | 0.2250 | -32.45% | 0.6682 | 0.6341 .. 0.7315 |
| `textreal.l13` (1, 12) | 2.2530 | 2.2240 | -0.51% | 1.0050 | 0.9011 .. 1.0471 |
| `textreal.l13` repeat (1, 8) | 2.2125 | 2.2380 | +1.35% | 1.0086 | 0.9612 .. 1.0375 |
| `jsonreal.l13` (1, 6) | 0.6320 | 0.5335 | -16.05% | 0.8422 | 0.8288 .. 0.8592 |
| `json.l13` (2, 6) | 0.7435 | 0.7300 | -1.80% | 0.9820 | 0.8843 .. 1.0484 |
| `dll32.l13` (1, 4) | 0.5015 | 0.4650 | -7.21% | 0.9203 | 0.8792 .. 0.9919 |
| control `text.l1` (8, 4) | 0.7010 | 0.6940 | -0.89% | 0.9907 | 0.9858 .. 0.9971 |
| control `text.l9` (4, 4) | 0.1340 | 0.1320 | -1.48% | 0.9851 | 0.9632 .. 1.0075 |
| control `text.l17` (1, 2) | 0.2515 | 0.2535 | +0.79% | 1.0079 | 0.9920 .. 1.0238 |
| control `textreal.l9` (1, 4) | 0.4650 | 0.4670 | -0.65% | 1.0129 | 0.9284 .. 1.0197 |

**Byte deltas (deterministic, final binary).** At level 13: `json` 0, `text` -3 B, `skewed` 0, `random` 0, `zeros` 0, `jsonreal` +10,709 B (+0.372%, 2,876,056 to 2,886,765), `textreal` -15 B (10,066,586 to 10,066,571), `dll32` +1,434 B (+0.034%, 4,230,385 to 4,231,819), `dll100` +19,533 B (+0.100%, 19,577,206 to 19,596,739). At levels 14 and 15 the same pattern holds: `jsonreal` +14,012 (+0.488%) and +14,882 (+0.518%), `text` -37 and -50, `textreal` -13 and -12, every other shape 0. `ratio --no-ref --level best --shape json,text,skewed,random,zeros,jsonreal,textreal`: `jsonreal.best.bulk-st` and `.stream-st` +10,709 B (+0.372%), `.bulk-mt` and `.stream-mt` +5,014 B (+0.174%), `text.best` -3 B, `textreal.best` -15 B bulk-st and +50 B stream-mt, all other best cells identical. Small-src btlazy frames at levels 6/9/10 move one tested 64 KiB json slice by +17 B (8,773 to 8,790); the other tested 4 KiB to 120 KiB slices are identical. Level 9 row cells stay byte-identical on all big shapes; levels 1, 3, 6 and 9 xors match on `text`, `textreal`, `jsonreal` and `json`.

**Gates.** `cargo test -p zstdx --lib encoding::` passes 203 debug, 199 release, 128 `--no-default-features` and 203 `--profile paranoid` tests; `cargo fmt --all -- --check` is clean; `dump --levels 13,14,15 --parallel 2` (21 bulk frames) and `dump --stream --levels 13,14,15 --workers 4 --parallel 2` (84 stream frames) complete; `mtcheck bench/corpus` reads ALL OK.

Reproduction. Base `zstdx-bench-base`, measured candidate `zstdx-bench-final2` (code section identical to `zstdx-bench-final`), probes `probe-skip{64,128,256,512,1024,2048}`, patch `r155f-skip1024.patch`, threshold log `skip-thresholds-pass1.log`, A/B logs `ab-final-1.log`, `ab-final-2.log`, `ab-final-fmt.log`, `ab-r2-1.log`, byte log `final-byte-deltas.log`, ratio logs `ratio-base-best-real.log` and `ratio-skip1024-best-real.log`, dump logs `dump-bulk-final.log` and `dump-stream-final.log`, test logs under `zstdx-targets/r155-f/`.


## The optimal finder's emitted-match fill skip (R155 lane K)

Recorded 2026-12-17 (R155). Base `803b8ef2`. `opt::run_once_impl` now advances `finder.next_update` to `max(next_update, win_base + match_end - 8)` after every emitted sequence longer than `LONG_MATCH_EMIT_SKIP = 64`, in `crates/zstdx/src/encoding/opt.rs`. The tree descent already applies the same `match_end - 8` cursor to improving candidates it finds (`get_all_matches`), but emitted sequences whose offset exceeds the match length keep `match_end` at `pos + 9`, repcode early returns leave the cursor at the search position, and the hash3 early return sets only `pos + 1`; after the emission the next `update_tree` therefore re-indexes the whole interior. Advancing the cursor at emission skips those interior positions while leaving the searched and emitted positions indexed (the next search's `update_tree` fills the last eight bytes and then inserts its own position). The `l19` ultra rows and all opt rows share the one path; the MT stream job grid and dictionary attach seams are untouched.

**Where the fill goes.** `scan_census` with a temporary opt-fill probe on the base binary reads total fill inserts and the same count after the T=64 emission cursor (candidate build, scan_census-only probe; not a timing build): `text.l17` 1,484,177 to 1,119,004 (-24.6%), `textreal.l17` 14,015,309 to 12,769,105 (-8.9%), `jsonreal.l17` 19,138,582 to 7,510,033 (-60.8%), `jsonreal.l19` 4,552,609 to 117,672 (-97.4%), `dll100.l17` 28,883,017 to 17,862,895 (-38.2%), `dll100.l19` 4,478,168 to 89,468 (-98.0%), `json.l17` 18,307,446 unchanged (its matches top out in the 59-66 byte code with one match; no long class), `text.l19` 99,984 to 5,781 (-94.2%) and `textreal.l19` 164,436 to 43,026 (-73.8%). The emitted-match length distribution from `seqstats`: `text.l17` has 239 matches over 1024 bytes totaling 30.6M bytes, `dll100.l17` 1,161 matches totaling 23.2M, `jsonreal.l17` 2,083 totaling 7.4M, `jsonreal.l19` 2,116 totaling 5.5M and `dll100.l19` 1,162 totaling 23.2M; `json.l17` and `json.l19` have none over 67 bytes. The threshold sweep prices T=64..4096 on the same `emitframe --workers 1` deterministic bulk-ST frames (bytes against base; wall rows are the locked position-balanced env-skip probes):

| cell (T=64) | fill inserts off -> T=64 | ΔB T=4096 | ΔB T=1024 | ΔB T=512 | ΔB T=256 | ΔB T=128 | ΔB T=64 | ΔB T=32 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `jsonreal.l17` | 19,138,582 -> 7,510,033 | +4,633 (+0.17%) | +7,801 (+0.28%) | +9,941 (+0.36%) | +22,323 (+0.81%) | +35,898 (+1.30%) | +52,645 (+1.91%) | +52,791 (+1.91%) |
| `jsonreal.l19` | 4,552,609 -> 117,672 | +1,972 (+0.07%) | +3,681 (+0.14%) | +5,339 (+0.20%) | +13,896 (+0.53%) | +14,057 (+0.53%) | +13,899 (+0.53%) | +16,331 (+0.62%) |
| `dll100.l17` | 28,883,017 -> 17,862,895 | - | +15,954 (+0.09%) | +20,439 (+0.12%) | +28,118 (+0.16%) | +44,513 (+0.26%) | +71,320 (+0.41%) | +70,253 (+0.40%) |
| `dll100.l19` | 4,478,168 -> 89,468 | - | +14,320 (+0.09%) | +15,094 (+0.09%) | +24,433 (+0.15%) | +25,028 (+0.15%) | +25,137 (+0.15%) | +25,345 (+0.15%) |
| `text.l17` | 1,484,177 -> 1,119,004 | 0 | +52 | +86 | +168 | +548 | +1,915 (+0.33%) | +1,873 (+0.33%) |
| `text.l19` | 99,984 -> 5,781 | - | +5 | +42 | +167 | +167 | +176 (+0.03%) | +175 (+0.03%) |
| `textreal.l17` | 14,015,309 -> 12,769,105 | 0 | +295 | +40 | -134 | +3,432 | +4,232 (+0.05%) | +4,396 (+0.05%) |
| `textreal.l19` | 164,436 -> 43,026 | - | -75 | -17 | +470 | +373 | +404 (+0.00%) | +349 (+0.00%) |
| `json.l17` | 18,307,446 -> 18,307,446 | 0 | 0 | 0 | 0 | 0 | 0 | -1,467 (-0.03%) |

The wall sweep shows the knee at 64: `jsonreal.l17` reads -2.84% at T=1024, -15.28% at T=256 and -40.45% at T=64; `dll100.l17` -7.95% at T=256 and -17.26% at T=64; `text.l17` -0.65%, -1.18% and -9.53% at T=1024/256/64; `jsonreal.l19` -15.16% at T=256 and -13.89% at T=64 (same +0.53% bytes); `dll100.l19` -5.92% at T=256 and -9.50% at T=64. T=64 therefore buys another 25 points of `jsonreal.l17` wall and 9 points on `dll100.l17` for +1.1 and +0.25 points of bytes over T=256, while `json` bytes stay identical and `textreal` moves 0.05 point. The landed threshold is 64.

**Final wall, locked position-balanced A/B against `zstdx-bench-base`, one pinned core, order swapped per pair.** Pos-median delta is the mean of the base-first and candidate-first pair medians; spread is the all-pair ratio range (candidate over base time).

| cell (iters, pairs) | pos-median Δ | all-pair median | spread |
|---|---:|---:|---|
| `text.l17` (2, 4) | -10.07% | -9.63% | 0.8745 .. 0.9152 |
| `textreal.l17` (1, 4) | -3.18% | -2.58% | 0.9031 .. 1.0214 |
| `jsonreal.l17` (1, 4) | -40.84% | -40.53% | 0.5708 .. 0.6061 |
| `jsonreal.l19` (1, 4) | -15.47% | -15.35% | 0.8411 .. 0.8470 |
| `dll100.l17` (1, 4) | -17.25% | -17.47% | 0.8228 .. 0.8369 |
| `dll100.l19` (1, 4) | -7.40% | -7.09% | 0.9109 .. 0.9348 |
| `json.l17` control (1, 4) | +0.26% | -0.01% | 0.9927 .. 1.0180 |
| `dll100.l13` control (1, 4) | +0.12% | +0.02% | 0.9916 .. 1.0127 |
| `text.l9` control (4, 4) | +0.20% | +0.01% | 0.9924 .. 1.0153 |
| `text.l6` control (2, 4) | -0.05% | -0.21% | 0.9915 .. 1.0108 |
| `text.l1` control (8, 4) | +0.00% | +0.00% | 0.9972 .. 1.0029 |

**Byte deltas (deterministic, bulk-ST unless noted).** `jsonreal.opt` bulk-st and stream-st +52,645 B (+1.908%, 2,758,683 to 2,811,328 on the ratio frames; 2,758,687 to 2,811,332 on emitframe frames), bulk-mt/stream-mt +31,678 B (+1.140%); `jsonreal.ultra` st +13,899 B (+0.528%), mt +7,912 B (+0.301%); `text.opt` st +1,915 B (+0.333%), mt +1,917 B; `text.ultra` st +176 B (+0.031%), mt +173 B; `textreal.opt` st +4,232 B (+0.045%), mt +3,266 B; `textreal.ultra` st +404 B (+0.004%), mt +361 B; `dll100.opt` bulk-st +71,320 B (+0.410%, 17,398,454 to 17,469,774), `dll100.ultra` +25,137 B (+0.152%, 16,584,149 to 16,609,286). `json`, `skewed`, `random` and `zeros` are byte-identical in all opt/ultra modes.

**Ratio trade.** A locked 56-cell sweep (`ratio --shape json,text,skewed,random,zeros,jsonreal,textreal --level opt,ultra --mode bulk-st,stream-st,bulk-mt,stream-mt --parallel 4`, both binaries, ref libzstd) moves 24 cells and leaves 32 byte-identical. Measured against libzstd the base arm's geo-mean over the 56 opt/ultra cells is -0.01% and the candidate's is -0.18%; over the 40 core-five opt/ultra cells the geo-mean moves +0.134% denser to +0.098% denser, and the recorded 120-cell geo-mean (+4.02%) scales to +4.01% because only the four `text.opt` and four `text.ultra` core cells move among the 120. The real-axis cells move honestly: `jsonreal.opt` bulk-st -0.25% to -2.12% against zstd-17 and `.stream-mt` -0.98% to -2.09% (already sparser than libzstd, as is `textreal.opt` at -0.73% to -0.77%); `jsonreal.ultra` bulk-st -0.03% to -0.56% and `.stream-st` +0.05% to -0.48% (the one parity cell that flips slightly sparser, priced against its -15.5% wall); `text.opt` bulk-st -0.68% to -1.01% (the 0.33-point move recorded here because the cell was already -0.68% sparser than zstd-17); `text.ultra` +0.04% to +0.01%; `textreal.ultra` stays parity; `dll100.opt`/`ultra` stay well ahead of zstd-17/19 on bytes. An aggregate real-axis 48-cell geo-mean (+1.67% recorded) scales to about +1.50% from the 16 changed cells. The trade is a priced wall-for-density exchange; the `jsonreal.ultra` stream-cell flip and `text.opt` sparser cell are the two recorded ratio costs and their reopen is the class/ratio decision below.

**Gates.** `cargo test -p zstdx` passes 675 debug, 670 release, 352 `--no-default-features` and 675 `--profile paranoid` tests with all doctests green; `cargo fmt --all -- --check` is clean; `mtcheck bench/corpus` reads ALL OK. Bulk `dump --levels 17,19 --parallel 2` (14 frames each arm) differs in exactly six frames (`jsonreal`, `text`, `textreal` at l17 and l19); stream `dump --stream --levels 17,19 --workers 4 --parallel 2` (56 frames each arm) differs in exactly 24 frames (the same three shapes x two levels x four stream forms) with the other four shapes byte-identical; all six changed bulk frames and all 24 changed stream frames decode through the libzstd CLI to byte-identical raw payloads. Off-tier xor checks against the base binary at l16/l18 over all seven shapes and l20/l21/l22 over `json` and `text` move only `text`, `textreal` and `jsonreal` (`json`/`skewed`/`random`/`zeros` identical).

Reproduction. Artifacts under `/root/programs/fork/zstdx-targets/r155-k/`: base binary `zstdx-bench-base`, final candidate `zstdx-bench-cand64` (code identical to the committed source apart from rustfmt whitespace), env-threshold probe binary `zstdx-bench-envskip`, census probe binaries `zstdx-bench-probe2`/`zstdx-bench-census`, A/B driver `ab-env.sh`, final log `ab-final-1.log`, control log `ab-controls.log`, byte logs `bytes-base-opt.txt`/`bytes-cand64-opt.txt`, ratio logs `ratio-base-optfull.log`/`ratio-cand64-optfull.log`, dump trees/logs `dump-{base,cand}-1719` and `dump-stream-{base,cand}-1719`, xor log `xor-l16-22.log`, seqstats logs `seq-*.txt`, and test logs `test-*.log`.

## The Fastest row's whole-loop kernel profile (R156 lane A)

Recorded 2026-12-18 (R156 lane A). Base `b39e9c2a`. The R94 replay priced a spine-only asm island on the json dense captures and never captured the real prose payloads. This lane captured `textreal`, `jsonreal`, `text`, `json` with `ZSTDX_SCAN_CAPTURE=<path>,4194304,8` on a `job_trace` build at level 1 bulk single-thread, giving eight 128 KiB blocks each with a 1,179,648-byte window, `hash_log` 15 and the plain instantiation flags 0 for the three prose shapes. A scratch copy of the crate adds a replay binary that restores each record's entry state, runs the scan body and checks literals, sequences, post table and exit state; the unmodified scan reproduces all 32 records bit-exactly. The whole-loop prototype `fast_plain_kernel` is one `global_asm!` function owning the steady plain loop: pair head, single-load rep prefilter, entry-domain resolve and fold, admission order, miss step, SSE2 forward extend, word backward extend, literal staging, history rotation, `pack_seq` fast path, `SeqWord` store, `insert_covered_fast` call through a C-ABI wrapper and the `rep1_chain` head compare. Helpers cover the rare arms: repcode pair emits, chain hits, slow pack and extend tails. The kernel reproduces the 24 plain capture blocks bit-exactly.

Instruction totals from callgrind, eight blocks, scan body with inlined helpers and excluding the shared outlined `insert_covered_fast` and literal `memcpy`:

| shape | base Ir | kernel Ir | delta |
|---|---:|---:|---:|
| `textreal` | 26,640,233 | 24,534,570 | -7.9% |
| `jsonreal` | 9,327,353 | 9,137,505 | -1.9% |

Hardware counters over 100 interleaved loop iterations, 800 blocks per line:

| shape | side | instructions | cycles | branches | branch misses | L1d loads | L1d load misses |
|---|---|---:|---:|---:|---:|---:|---:|
| `textreal` | base | 3.442G | 1.411G | 351.4M | 15.23M | 1.365G | 118.9M |
| `textreal` | kernel | 3.259G | 1.422G | 355.1M | 15.54M | 1.037G | 120.6M |
| `jsonreal` | base | 1.311G | 593.9M | 145.6M | 5.88M | 510.4M | 62.87M |
| `jsonreal` | kernel | 1.286G | 601.7M | 150.5M | 5.78M | 459.1M | 63.45M |

Callgrind branch simulation over the same blocks reads `textreal` branches 2,285,644 to about 2,031,769 and mispredicts 143,256 to 139,732, and `jsonreal` branches 867,408 to about 816,043 and mispredicts 64,334 to 72,081, the growth sitting in the helper calls.

Interleaved replay wall, kernel over base tsc per 128 KiB block, three 200-iteration sessions per shape with the eight records interleaved per iteration:

| shape | base tsc/block | kernel tsc/block | session ratios | session medians |
|---|---:|---:|---|---|
| `textreal` | 688,953, 694,844, 691,765 | 683,726, 687,712, 685,342 | 0.9924, 0.9897, 0.9907 | 0.9926, 0.9899, 0.9886 |
| `jsonreal` | 248,033, 243,624, 247,906 | 253,457, 250,942, 255,760 | 1.0219, 1.0300, 1.0317 | 1.0212, 1.0301, 1.0312 |
| `text` | 677,901, 670,898, 671,857 | 686,775, 681,256, 683,904 | 1.0131, 1.0154, 1.0179 | 1.0140, 1.0163, 1.0182 |

The baseline-against-baseline session reads 1.0006 with median 1.0000, and the per-iteration ranges on the shared host are wide, 0.86 to 1.19 on textreal and 0.74 to 1.52 on jsonreal. The instruction and load cuts convert to flat-to-negative wall because the pair loop's dependent chain owns the cycles: `textreal` IPC falls from 2.44 to 2.29 at plus 0.8 percent cycles, and `jsonreal` cycles rise 1.3 percent at minus 1.9 percent instructions. The refusal and reopen condition are in [the matcher negative results](../negative/matchers.md#r156-lane-a-the-whole-loop-fastest-scan-kernel-refused-on-the-real-prose-captures); artifacts sit under `/root/programs/fork/zstdx-targets/r156-a/`.

Reproduction. Build the capture binary with `cargo build --release -p zstdx-bench --features job_trace`, record `ZSTDX_SCAN_CAPTURE=caps/<shape>.cap,4194304,8 target/release/zstdx-bench prof enc 1 1 bench/corpus/<shape>.raw`, apply `r156a-fastest-kernel.patch` to a clean `b39e9c2a` source copy, build `cargo build --release -p zstdx --bin scanreplay` in that copy, then run `scanreplay caps/<shape>.cap 200 1` under the exclusive machine lock for interleaved base and kernel timing. Mode 0 is the baseline control, mode 2 times only the kernel and mode 3 only the base for `perf stat`.

## The Fastest scan's critical-chain probe (R156 lane M)

Recorded 2026-12-18 (R156 lane M). Base `e71af9a1`. The lane rebuilt the R156 lane A replay harness on the current tree and re-ran the three plain prose captures `textreal`, `jsonreal` and `text` at eight 128 KiB blocks each; the stock scan reproduces all 24 records bit-exactly. Hardware counters on the textreal capture over 20 iterations at 160 blocks read 357.4M cycles, 783.4M instructions, 85.0M branches, 3.95M branch misses, 307.4M L1d loads, 27.2M L1d load misses and 55.9M frontend-stalled cycles, 15.6 percent of cycles. `perf record -F 4999 -e cycles:u` over 300 iterations puts 67.5 percent of cycles in `start_matching_fast`, 24.2 percent in `insert_covered_fast` and 8.0 percent in `memmove`. Inside the scan the fold block holds 34.1 percent of samples, with `shl $0x10` after the first candidate load at 15.2 percent and the second candidate chain at 8.6 percent, while the pair head holds 22.9 percent. The reading matches R151 lane R: the pair chain runs window word load, hash multiply and shift, head load, resolve select, candidate load, fold and branch, and the two positions overlap only at the head.

**Speculative clamped candidate word.** The first form loads both candidate words from a clamped raw entry index computed beside the head-load result, so the resolve select leaves the load address chain and validity folds into `m0` and `m1` in parallel. It is byte-identical on all three captures. `perf stat` on textreal reads cycles 357.4M to 371.6M (+4.0 percent), instructions 783.4M to 830.9M (+6.1 percent), branches 85.0M to 89.8M (+5.6 percent) and branch misses 3.95M to 4.23M (+7.1 percent). Interleaved replay tsc per block over two 200-iteration sessions reads `textreal` 1.0052 and 1.0046, `jsonreal` 1.0059 and 1.0061, and `text` 0.9939 and 0.9932. The clamp compare and the setcc fold add more instructions and live state than the single select they remove.

**Head-slot candidate word.** The second form stores the candidate's leading word in a parallel `u64` head table updated at the loop head and at every covered insert, and folds against the stored word so the dependent candidate window load leaves the chain. Both the no-resolve and the resolve-keeping variants verify all three captures bit-exactly. Replay tsc per block over interleaved 200-iteration runs reads `textreal` base 682,663 and 686,336 against candidate 720,031 and 726,690, +5.5 and +5.9 percent slower. Sampled cycles put the extra cost in the added word store of `insert_covered_fast` and the wider live set of the scan. The result closes the R146 head-slot candidate arm and agrees with R154 lane F's tagged-slot refusal.

Reproduction. Binaries, patch and raw logs sit under `/root/programs/fork/zstdx-targets/r156-m/`: `scanreplay-base`, `scanreplay-word`, `scanreplay-word2`, `r156m-scan-chain-probe.patch` and `out/`. Captures are the eight-block records in `/root/programs/fork/zstdx-targets/r156-a/caps/`. Run `scanreplay-base <cap> 200 3` and `scanreplay-word2 <cap> 200 3` under the exclusive lock for replay tsc, and `perf stat -x, -e cycles,instructions,branches,branch-misses,L1-dcache-loads,L1-dcache-load-misses,stalled-cycles-frontend scanreplay-base <cap> 20 3` for counters.

## The compare-volume Dense class's 2 MiB tree domain (R156 lane E)

Recorded 2026-12-18 (R156 lane E). Base `72dd898b`. The Best tier's compare-volume heads now resolve to a fourth `BtDomain` class, `DenseCompare`, from the existing 512-byte twin bar (`twins.dense()` in `bt_domain_class_parts`): its geometry is `bt_log` 21 and `chain_reach` 1 << 21, a 2 MiB search domain with a 16 MiB tree ring, and its own compile-time DUBT profiles for rows 13, 14 and 15 (`btlazy.rs`'s `R13/R14/R15_DENSE_COMPARE`, `BT_LOG` 21). The sparse-wide `Dense` class keeps 4 MiB and `Far` keeps 8 MiB, so `textreal`, `text`, `random` and the other corpus heads keep their recorded bytes and wall. The const geometry grid walks 40 verdict variants now (`4 x 936 = 3744` row-collision pairs).

The landing follows the R146 tree-domain frontier, which measured the 2 MiB `Dense` point at 0.72x wall for +2.04 percent bytes on `textreal` and refused it only because no head statistic separated `text` from `textreal`. The compare-volume twin class is the existing discriminator that does not include either prose head, and R156 measured its dll cells at +0.95 to +1.73 percent bytes while leaving them 15 to 18 percent denser than libzstd.

| cell, l13 | base | landed | delta |
|---|---:|---:|---:|
| `dll100` stream-mt8 wall | 2.419 s | 1.636 s | 0.676 cand/base (8 pairs) |
| `dll100` stream-mt4 wall | 2.459 s | 2.142 s | 0.878 (6 pairs) |
| `dll100` bulk-st wall | 2.404 s | 2.031 s | 0.850 (6 pairs) |
| `dll32` stream-mt8 wall | 1.376 s | 0.953 s | 0.682 (8 pairs) |
| `dll32` bulk-st wall | 0.887 s | 0.765 s | 0.858 (6 pairs) |
| `dll100` l13 stream-mt8 B | 19,597,963 | 19,807,986 | +1.072% |
| `dll32` l13 stream-mt8 B | 4,232,087 | 4,300,475 | +1.616% |
| `textreal` controls | byte-identical | byte-identical | wall 0.99 to 1.01 |

The decomposition behind the lever is in [the MT record](mt-stream.md#the-compare-volume-dense-classs-2-mib-domain-and-8-mib-open-grid-r156-lane-e): after R155-F the MT compare volume equals the single-threaded frame's (128.96M calls and 2.26 GiB against 127.15M and 2.14 GiB), 16.5 percent of the stream-mt8 cycles sit on the unsorted-chain ring-line load, and the tree working set is the remaining latency term. The MT grid follows the strip through `btlazy_job_size`, so the compare-volume class's jobs are 8 MiB, worker-independent, with the open dense-binary feed retain at 2 MiB; bulk and pledged remain byte-identical. Refused sub-forms (the sparse-wide 2 MiB point, the 8 MiB grid at 4 MiB domain, and the unslid job window) are in [negative matchers](../negative/matchers.md#the-sparse-wide-2-mib-domain-the-8-mib-open-grid-and-the-unslid-window-r156-lane-e).

The byte-identical follow-up was a 6-byte ring pair: 24-bit position codes plus explicit null and unsorted states fit 6 bytes per position and take the ring to 24 MiB and the tree to 40 MiB without moving bytes. R156 lane H built and priced it; it is refused on its arithmetic cost in [the DUBT ring's 6-byte pair](#the-dubt-rings-6-byte-pair-r156-lane-h) and [negative matchers](../negative/matchers.md#r156-lane-h-the-6-byte-dubt-link-pair-ring-refused-on-its-arithmetic-cost), and `best-tree-ring-six-byte-pair` is closed.

## The opt rows' ST fill and interior forms at R156 lane F

Recorded 2026-12-18 (R156 lane F). Base `60c363e3` (includes R156 lanes A, C and B). The lane priced the opt rows' ST real-payload terms, `jsonreal.opt` l17 bulk-ST 2,811,332 B (R155 lane K emitted-match fill skip; no-skip 2,758,687 B) and `textreal.opt` l17 bulk-ST 9,414,625 B (fill depth), and landed no code; the full refusal, artifact list and reopen condition are in [negative matchers](../negative/matchers.md#r156-lane-f-the-opt-rows-st-fill-depth-selective-descent-budgets-and-interior-recovery-refused).

**Fill budget bytes and steps.** Bulk-ST `emitframe --level 17 --workers 1` frame bytes: `textreal` 9,414,625 at budget 16, 9,388,085 at 18, 9,370,748 at 20, 9,354,166 at 24 and 9,347,121 at 32, and `jsonreal` 2,811,332 / 2,809,606 / 2,809,228 / 2,808,845 / 2,808,441 B; `json` 4,487,005 / 4,482,417 / 4,480,311 B and `text` 577,684 / 576,295 / 575,346 / 574,423 / 573,786 B at the measured rows. The temp probe's `R156F_STATS` counters on `textreal.l17` read 12,769,105 fill inserts in 113,184,628 descent steps at stock against 12,826,127 in 124,663,776 at budget 32 (+10.1 percent steps). The 1,442,550 boundary walks at 16 steps saw a best compare below 32 B on 98.4 percent, below 16 B on 89.5 percent and below 24 B on 96.3 percent; pending-candidate ages sit mostly in 2^18..2^22. The selective frontier is in the negative record: the only rule that retained the budget-32 byte gain (extend while best compare < 32 B, 9,347,649 B) extends 98.4 percent of the boundary walks and saves no steps, and every other key either loses bytes or raises total steps above the full budget-32 tree (age keys 129.3 to 133.0M steps, child-validity 126.0M, early-stop on long compares 43.6 to 113.0M steps at 10.14 to 9.42 MB).

**Clean insert variants (`prof enc 17 1`, pinned core, locked alternating, 6 pairs).** Candidate over base medians: `bcd18` (child-prefetch + hoisted origin bias + OPT16/17 fill budget 18) reads `textreal` 1.0154 (range 1.0093..1.0255) and `jsonreal` 1.0095 (0.9991..1.0265) at 9,388,085 / 2,809,606 B; `cand18` adds the same-direction link-store elision and reads 1.0123 / 1.0163 at the same bytes; `cand20` reads 1.0312 / 1.0233 at 9,370,748 / 2,809,228 B; `abd18` drops the prefetch and reads 1.0286 / 1.0232; `p0` (prefetch + store-skip at stock budget, byte-identical) reads 1.0045 / 0.9982 and `json.l17` 0.9863 over 4 pairs. `cand18`'s byte-identical controls read `textreal.l19` 0.9854, `jsonreal.l19` 0.9893, `textreal.l13` 0.9979, `jsonreal.l13` 1.0070 and `text.l1` 1.0000 over 4 pairs, while the moved `json.l17` cell reads 1.0337 over 4 pairs and 1.0218 over 6 (range 1.0094..1.0380) and `text.l17` 1.0159. One-pass instructions: base `textreal` 38.451G and `jsonreal` 13.864G; `bcd18` 39.498G (+2.72 percent) and 14.509G (+4.65); `cand18` 39.939G textreal; `abd18` 39.209G textreal; `abcd18` 39.911G / 14.708G; the store-skip adds 413M textreal and 199M jsonreal instructions; dropping the carried common-prefix bound (`nc18`, byte-identical bytes) reads 38.356G textreal (-0.25 percent against base) but 14.940G jsonreal (+7.75), and conditional carry reads 41.738G / 15.540G.

**Interior recovery after lane K (`jsonreal.l17`, probe).** Tail-window anchors (last W bytes, stride 1, budget 16) read 2,797,970 at W=32 down to 2,763,328 at W=2048 B; head-window anchors read 2,805,650 at W=1, 2,800,895 at W=8, 2,773,838 at W=128 and 2,767,525 at W=512; sparse head grids read 2,787,563 at W=64/S=4 and 2,783,694 at W=128/S=4. Same-probe-binary 3-pair wall deltas run +4.8 percent at head W=8 and +12.9 to +48.2 percent across the wider anchors because recovered near candidates raise the parse's fill volume: `jsonreal` fill walks and steps read 7,510,033 / 54,723,820 stock, 8,294,321 / 61,367,619 at head W=8, 9,008,268 / 65,476,644 at head W=64/S=4 and 10,735,252 / 81,907,050 at head W=32, with one-pass instructions 14.887G to 16.298G at head W=64/S=4. Head-only writes without ring slots fail the in-process roundtrip; shallow insert budgets, head+ring-EMPTY and tail/head windows are tabulated in the negative record.

Reproduction. Artifacts under `/root/programs/fork/zstdx-targets/r156-f/`: `zstdx-bench-base`, probe diff `probe-fill-interior.patch`, WIP diff `r156f-wip-opt.patch`, binaries `zstdx-bench-{p0,cand18,cand20,abd18,abcd18,nc18,cc16,bcd18}` and `ab2.py`. Timing cells ran `taskset -c 8 <binary> prof enc 17 1 bench/corpus/<shape>.raw` under `flock -x /tmp/myflock.lock` with alternating base and candidate order; deterministic frames ran `emitframe --level 17 --workers 1`.

## The DUBT ring's 6-byte pair (R156 lane H)

Recorded 2026-12-18 (R156 lane H). Base `ae9eb86a`. The byte-identical 6-byte DUBT ring pair stores two 24-bit position codes per ring position: `(abs & 0x7f_ffff) + 1`, zero null, slot 1's `0xff_ffff` unsorted mark. The +1 rotates the ring mapping so a code's ring base is one mask (`code & bt_mask`), and admission runs on 23-bit distances with `d.wrapping_sub(1) < lim`. The ring shrinks from 16 to 12 MiB on DenseCompare and from 32 to 24 MiB on Dense at an identical candidate set, and the arithmetic cost outweighs the footprint cut.

Perf stat read level-13 whole-encode instructions at `textreal` bulk-st 11.42G to 15.32G (+34.1 percent), `dll100` bulk-st 14.64G to 18.44G (+26.0 percent), `dll32` bulk-st 2.831G to 3.528G (+24.6 percent) and `dll100` stream-mt8 16.87G to 20.83G (+23.5 percent). The L2 miss and CCX fill counters stay flat to +4 percent: the 6-byte stride loses x86 power-of-two scaled addressing and the unaligned pair read splits one in eleven cache-line phases. Six-pair locked position-balanced walls moved `textreal` bulk-st +0.4 percent, `dll100` bulk-st +4.3 percent, `dll32` bulk-st flat and `dll100` stream-mt8 -0.8 percent. The refusal and reopen condition are in [negative matchers](../negative/matchers.md#r156-lane-h-the-6-byte-dubt-link-pair-ring-refused-on-its-arithmetic-cost); artifacts sit under `/root/programs/fork/zstdx-targets/r156-h/`.

## The balanced prose row's full-reach phase-1 form and covered-fill prefetch (R156 lane P)

Recorded 2026-12-18 (R156 lane P). Base `3b213f4b`. The lane attacked `textreal.balanced.bulk-st`, the last prose single-thread wall above parity after the R155 census: the level-9 row twin emits 10,388,175 B against libzstd's 10,442,826 B (-0.523%) at 70 against 74 MiB/s (x1.062 in a quiet session), while `textreal.balanced.stream-st` reads x0.916 (71 against 65 MiB/s). The controls read `jsonreal.balanced` 240 against 220 MiB/s x0.922, `text.balanced` x0.760, `json.balanced` x0.607, `skewed.balanced` x0.038, `dll32.balanced` x0.788 and `dll100.balanced` x0.805. On the same 32 MiB slice the chain twin (the `ZSTDX_CFG_DUMP_ST_CHAIN` latch on a `cfg_dump` build) emits 10,687,820 B (+2.89%) at 55 against 71 MiB/s, so the row twin is both denser and faster on this shape and the frame stays on its storage verdict.

**Probe on the level-9 row twin.** Whole-program callgrind of `prof enc 9 1 bench/corpus/textreal.raw` reads 6,512.5M Ir, of which `start_matching_row_impl::<21, 5, 4, false, false>` is 6,188.6M (95.0%) and the entropy writer is 2.4% (`encode_sequences_bmi2` 204.1M, `choose_tables_fast` 8.2M). The `scan_census` build reads 11,009,095 row searches at 10.05 collected candidates, 1.367 beat-check gates and 1.364 improving candidates per search, 3,930,753 scan inserts, 31,530,105 covered-fill inserts (fill/scan 8.02), 3,930,753 scan steps with lazy 0.759 and ramp-emit 0.424, and 9,575,457 `price_of` calls over 2,886,696 offset-gate evaluations. `perf record -F 4000 -e cycles:u` over `prof enc 9 3` puts the largest line shares in the phase-1 candidate store (`maybe_uninit.rs:575` 12.5%), the phase-2 beat-check load (`parse_row.rs:460` 7.2%), the covered-fill loop (`parse_row.rs:667` 5.2%), the row insert head read and slot (`parse_row.rs:508` 4.7%), the phase-1 slot mask (`parse_row.rs:380` 4.2%), the beat-check branch (`parse_row.rs:461` 3.75%), the lazy-walk loop exit (`parse_row.rs:1334` 2.9%), the extend compares (`hash.rs:267/273/298/300` 8.6%), the mask rotate (`parse_row.rs:345` 1.5%) and the phase-2 branch-miss recovery points around the candidate loop.

Per-encode hardware counters (`perf stat`, 32 MiB, pinned core) read 2.36-2.41G cycles, 6.51G instructions, 929.3M branches and 26.0M branch misses at IPC 2.76; L1 data loads are 1.969G with 139.1M misses, and the fills split 51.9M demand fills (36.9M local L2, 14.8M local CCX, 0.09M DRAM) against 73.3M software-prefetch fills and 13.1M hardware-prefetch fills (138.6M total). The system libzstd 1.5.7 `-9 -T1` CLI on the same payload reads 2.27G cycles, 7.30G instructions (CLI and checksum included), 1.004G branches and 29.2M branch misses, with 11.5M demand fills and 120.7M software-prefetch fills (150.6M total fills). The reference's default level-9 window is W22 (4 MiB), while the twin searches a 16 MiB reach over this ladder's 32 MiB W26 window, which is the source of both the density lead and the extra L3 locality cost. The reach axis is an operator ratio trade already refused in the R146 `l6reach` record, so no reach cut is in scope for this lane.

**Form one: block-dispatched full-reach phase 1.** The 24-bit packed entry makes the distance `t` live in `[0, 2^24)`, so a search whose reach reaches 16 MiB admits every tag match and the `t >= reach` test is dead. `start_matching_row` now resolves the L9 stock profile per block: a block whose start sits at or past `win_base + 16 MiB` runs a const `FULL_REACH` instantiation of `start_matching_row_impl`, and every other block and profile keeps the original body. The full-reach collection drops the reach test and, because the L9 stock profile's width-minus-one budget binds only when all 16 row slots match with a nonzero tag, clears the oldest bit up front and runs a no-budget loop with `matches &= matches - 1` and an unchecked buffer write. Straddling blocks and frames at or below 16 MiB compile to the base body, and the non-L9 profile symbols keep their base sizes exactly. Output is byte-identical by construction, and `emitframe` frames on textreal, jsonreal, text, json, dll32 and dll100 (bulk and stream) match the base binary byte for byte; the new unit test `row_search_full_reach_drops_the_oldest_slot_at_the_attempt_cap` pins the budget prefix and the 16-attempt fallback.

The form cuts the target encode's instructions 6,511.99M to 6,376.39M (-2.08%) and its branches 929.34M to 822.57M (-11.49%) at unchanged output bytes; the 16 MiB prefix is identical to the base encode (3,251.43M instructions and 462.65M branches on both). The cuts do not convert to wall: locked position-balanced `prof enc 9 2` on one pinned core over eight pairs reads `textreal.bulk` base 0.8985 s against candidate 0.8985 s (cand/base mean 1.0022, median 1.0000, range 0.9945 to 1.0156) and `textreal.stream` base 1.7800 s against candidate 1.7800 s (mean 0.9958, median 1.0005, range 0.9653 to 1.0063). Hardware counters in the same session read cycles flat (2.360G against 2.359G), branch misses flat (26.0M against 26.0M), L1 load misses 139.1M against 138.5M, demand fills 51.9M against 50.4M and software-prefetch fills 73.3M against 73.3M. The removed instructions and predictable terms sit in the shadow of the long-latency candidate and store traffic, the same non-converting class R151 F recorded for the level-6 row body.

**Form two: eight-position covered-fill prefetch ring.** The fill store misses account for the demand-fill gap to libzstd, so a second probe copied the reference's hash-cache idea into `RowEmit::emit`'s dense loop: an eight-slot local hash ring primes the first eight positions, each insert queues the hash eight positions ahead and prefetches its row line, and the last eight positions run from the ring with no further prefetch. It is byte-identical. Demand fills fall 50.64M to 34.33M and software-prefetch fills rise 73.29M to 89.61M, so 16.3M store-driven demand fills become prefetch fills, while total fills stay 138.62M against 138.94M, cycles stay 2.384G against 2.387G and instructions rise 6.376G to 6.814G (+437M, +6.4%). The fill stores were queued and hidden, and the prefetch only relabels their fills while adding hash-ring work. This reproduces the R151 AI block-prefetch and R154 E one-ahead refusals with a longer lead, and matches the libzstd counter split where its hash-cache prefetches account for its extra 47M software-prefetch fills at flat total fills. A dependent 48-add delay probe between phase 1 and phase 2 added 95M cycles while moving demand fills only 51.9M to 50.2M, so prefetch lead time is not the remaining limiter either.

**Verdict: refused, no encoder code lands.** Neither the full-reach phase-1 specialization nor the covered-fill prefetch clears the 2 percent wall bar on `textreal.balanced.bulk-st` or `textreal.balanced.stream-st`. The form, its unit test and the measured binaries are archived under `/root/programs/fork/zstdx-targets/r156-p/`: `r156p-fullreach-block.patch`, `zstdx-bench-fullreach` (`zstdx-bench-cand8`), the prefetch probe `zstdx-bench-cand9`, the delay probes `zstdx-bench-delay16` and `zstdx-bench-delay64`, the `cfg_dump` chain comparator `zstdx-bench-cfgdump` and the base binary `zstdx-bench-base`. The refusal and reopen condition are in [negative matchers](../negative/matchers.md#r156-lane-p-the-balanced-prose-rows-full-reach-phase-1-specialization-and-covered-fill-prefetch-refused).

Reproduction. Build the base and candidate binaries with `cargo build --release -p zstdx-bench` (the candidate applies `r156p-fullreach-block.patch`); the `cfg_dump` comparator with `cargo build --release -p zstdx-bench --features cfg_dump`. Counters use `perf stat -x, -e cycles:u,instructions:u,branches:u,branch-misses:u,l1-dcache-loads:u,l1-dcache-load-misses:u,ls_dmnd_fills_from_sys.all:u,ls_sw_pf_dc_fills.all:u,ls_any_fills_from_sys.all:u` over `prof enc 9 1 bench/corpus/textreal.raw`, and the census uses `--features scan_census` over the same command. Wall uses `ab_cells.py`'s position-balanced `prof enc 9 2` pairs under `flock -x /tmp/myflock.lock` on pinned core 20. Corpus fingerprints: `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`, `json.raw` 33,554,523 B `7630a167b1692a09`, `dll100.raw` 104,857,600 B `5ef484e5138aa800`.

## The structured JSON Fastest row probe (R156 lane U)

Recorded 2026-12-18 (R156 lane U). Base `b7dde4cb`. This lane re-derived the structured-JSON Fastest row on the 32 MiB `jsonreal` and `json` payloads at level 1 bulk single-thread. The probe used whole-program callgrind (`--dump-instr=yes --branch-sim=yes`), `perf stat`, the `scan_census` build, cachegrind with this box's D1 and a 32 MiB last level, and `seqstats`. The reference is libzstd built from `/root/programs/fork/zstd` `d9c0c7e2` at `-O2 -g` behind a one-shot `ZSTD_compressCCtx` harness. No encoder code lands; the refusal and form records are in [negative matchers](../negative/matchers.md#r156-lane-u-the-structured-json-fastest-row-probe-and-forms-refused).

**Cell readings.** Locked `matrix --mode enc-st --shape jsonreal,json --level fastest --parallel 1 --budget-ms 300` on this base reads `json.fastest` 713 against 822 MiB/s at x1.153 [1.150..1.154] n=7 and 5,232,221 against 5,495,185 B (-4.785%), and `jsonreal.fastest` 953 against 1,117 MiB/s at x1.173 [1.165..1.202] n=9 and 4,224,162 against 4,253,671 B (-0.694%). The streaming ST pass (`matrix --mode enc-stream --shape jsonreal,json --level fastest --parallel 1 --budget-ms 300 --no-mt`) reads `json.fastest.stream` 699 against 753 MiB/s at x1.080 [1.071..1.110] n=7 and 5,232,182 against 5,495,184 B, and `jsonreal.fastest.stream` 932 against 1,028 MiB/s at x1.103 [1.091..1.164] n=9 and 4,303,648 against 4,254,361 B (+1.158%).

**Events per encode (32 MiB level 1, `scan_census`).** `jsonreal` runs the plain body over 256 blocks, 1,453,764 pairs, 901,183 sequences at mean ML 34.25 and mean LL 2.98. Per pair it fires the rep fold 0.046, rep hit 0.037, hash probe and emit 0.441 at p0 and 0.094 at p1, extends 0.478 with mean 33.25 and 0.097 with mean 30.47, backward extension 0.168 bytes, and 0.425 miss pairs at step 1.89. The covered fill inserts 6.17 positions per sequence at 34.25 covered bytes and 0.470 long matches. `json` runs the dense const-log body over 257 blocks, 2,436,791 pairs, 1,652,431 sequences at mean ML 17.28 and mean LL 3.03. Per pair it fires the rep fold 0.198, rep hit 0.192, hash probe 0.332 at p0 and 0.102 at p1, extends 0.524 with mean 16.26 and 0.102 with mean 20.53, backward extension 0.221 bytes, 0.375 miss pairs at step 2.03 and 0.212 doubled miss steps. The covered fill inserts 9.89 positions per sequence at 17.28 covered bytes and 0.365 long matches. The dense bar prices 206,930 far matches and rejects 2,257.

**Whole-program split (callgrind).** Reference scan rows are `ZSTD_compressBlock_fast` plus its inlined hash, count and store helpers; ours groups the inlined `start_matching_fast::<false, false, 0, false, false, false>` and `insert_covered_fast` symbols.

| cell, M Ir | ours scan | ours fill | ours entropy and driver | ours total | libzstd scan | libzstd entropy and other | libzstd total |
|---|---:|---:|---:|---:|---:|---:|---:|
| `jsonreal` | 275.61 (56.0%) | 72.35 (14.7%) | 144.54 (29.3%) | 492.49 | 217.42 | 191.17 | 408.59 |
| `json` | 453.58 (52.2%) | 183.65 (21.1%) | 231.32 (26.6%) | 868.55 | 337.39 | 309.99 | 647.38 |

Branches and simulated mispredicts per encode: `jsonreal` ours 40,605,386 / 2,773,699 against ref 47,279,164 / 2,155,237, and `json` ours 71,342,275 / 4,886,799 against ref 63,772,316 / 2,866,232. The entropy side wins about 24 percent per cell while the matcher carries the deficit.

Top self costs behind the scan and fill (M Ir, callgrind line attribution):

| site | `jsonreal` | `json` |
|---|---:|---:|
| resolve `entry.wrapping_sub(lo) <= idx && entry + max_window > pos` | 19.60 | 27.57 |
| fold `m0` and `m1` lines | 7.00, 8.40 | 12.00, 14.00 |
| rep prefilter `pidx`, `pos == anchor`, fold, `read4(idx1 - r) ^ v1` | 7.27, 7.27, 13.03, 2.91 | 7.35, 12.18, 21.00, 4.87 |
| hash5 multiply and shift across scan and fill | 20.52 | 52.29 |
| `insert_covered_fast` dense pair loop; head-table `put` stores (scan and fill) | 11.01 loop, 8.42 stores | 34.48 loop, 21.22 stores |
| `insert_covered_fast` `if match_len <= 16` | 1.80 Ir, 193k mispredicts | 3.30 Ir, 616k mispredicts |
| `push_seq_packed` `ll == 0` | 1.67 Ir, 150k mispredicts | 3.05 Ir, 260k mispredicts |
| `push_seq_packed` `lits.len() <= 8` | 0.73 Ir, 80k mispredicts | 2.81 Ir, 160k mispredicts |
| `pays_for_offset_lit` | 0 (plain body) | 8.33 Ir, 213k mispredicts on `ml >= price` |
| `pack_seq` | 16.89 | 31.72 |

**Memory and hardware split.** Cachegrind D1 read plus write misses are 7,617,340 (4,858,837 read, 2,758,503 write) on `jsonreal` and 6,810,718 (4,797,581 read, 2,013,137 write) on `json`, both at about 0.6M last-level misses, essentially the 0.52M first-touch lines of the 32 MiB payload. Inside the D1 misses, `insert_covered_fast` owns 82.6 percent of `jsonreal`'s and 66.5 percent of `json`'s write misses, at 2.28M and 1.34M, because a fill store targets a slot no earlier load fetched. The scan's head-table reads carry 1.83M read misses on `jsonreal` and 1.09M on `json`. The candidate word loads carry 0.78M and 0.65M on `jsonreal` and 1.01M and 0.89M on `json`, all L2 hits. The hash and extend reads carry 0.73M and 0.48M D1 misses with 0.41M and 0.35M last-level reads.

Hardware counters over five encodes (`perf stat`, per encode): `jsonreal` 169.4M cycles, 491.25M instructions, 46.15M branches and 1.70M branch misses against the reference 160.3M, 411.77M, 46.45M and 2.02M; `json` 225.6M cycles, 860.61M instructions, 79.62M branches and 1.29M branch misses against the reference 215.3M, 651.59M, 67.22M and 1.63M. Demand fills per encode read `jsonreal` ours 7.23M (6.69M local L2, 0.29M local CCX, 0.25M DRAM) against 7.83M (7.61M, 0.05M, 0.18M), and `json` ours 6.20M (5.86M, 0.11M, 0.23M) against 10.91M (10.66M, 0.09M, 0.17M). `jsonreal` runs at the reference IPC of 2.57, so its wall ratio tracks its instruction ratio. `json` runs at IPC 3.38 against the reference 3.03, with 35 percent more instructions and 20 percent more cycles.

Cycle samples (`perf record -e cycles:u`, debug-info build) put 56.3 percent of `jsonreal` cycles in `start_matching_fast`, 18.8 percent in `insert_covered_fast`, 9.9 percent in `encode_sequences_bmi2`, and 2.3, 2.1, 1.9, 1.5 and 1.4 percent in Huffman build, packed bit writer, `memmove`, table choice and literal histogram. On `json` the split reads 49.5 percent scan, 26.1 percent fill, 12.3 percent `encode_sequences_bmi2`, 4.2 percent bit writer, 2.4 percent table choice and 1.4 percent literal histogram. Inside the scan the first candidate fold consumes 11.3 percent (`jsonreal`) and 6.9 percent (`json`) of scan samples at the `shl $0x10` that waits on the loaded candidate word, the second candidate chain adds 6.5 and 4.9 percent, and the pair head's table loads add about 7.7 and 5.7 percent. Inside the fill, samples sit on the instructions directly after the two table stores, 43.6 percent of fill samples on `jsonreal` and 42.8 percent on `json`.

**Length histograms (`seqstats`).** `jsonreal` has 73 percent zero-literal sequences, 91 percent at 8 literals or fewer, and 23 percent of matches at 35 bytes or more, which puts 23 percent of its sequences on `pack_seq`'s slow arm and explains its 216k simulated mispredicts on `if ll < 16 && ml < 35`. `json` has 50 percent zero-literal sequences, 87 percent at 8 literals or fewer, and under 1 percent of matches at 35 bytes or more, so its `pack_seq` branch and the rep fold are the distribution sides swapped.

**Forms measured and refused.** Every form is byte-identical on the four-shape plain/dense level-1 xors unless stated, and none clears the wall bar. The full counters and mechanism per form are in [negative matchers](../negative/matchers.md#r156-lane-u-the-structured-json-fastest-row-probe-and-forms-refused).

| form | `jsonreal` | `json` | `textreal` | verdict |
|---|---|---|---|---|
| rep prefilter single 8-byte load, branchy select | Ir +1.34%, branches +8.17% | Ir +1.57%, branches +5.70% | not run | refused |
| rep prefilter single load, arithmetic select | Ir +3.15%, branches +4.17% | Ir +5.47%, branches +1.46% | Ir +3.64%, branches +6.59% | refused |
| next-pair head-table prefetch after emits | Ir +3.82%, branches +5.83%, cycles x1.007 | Ir +4.63%, branches +2.79%, cycles x1.038 | not run | refused |
| fill store prefetch from the current window word | Ir +2.42%, branches -0.94%, cycles x1.027 | Ir +8.71%, branches -1.20%, cycles x1.124 | not run | refused |
| `rep1_chain` window-index form | Ir -2.58%, branches -0.94%, cycles x1.004, wall median x1.003 | Ir -0.68%, wall median x1.0045 | Ir -2.51% | refused on wall |
| `pack_seq` mid-length packed LUT, `ml < 131` | Ir +0.17%, branches -2.20%, bmiss -0.74%, cycles x1.003 | Ir +2.41%, branches +1.90%, cycles x1.035 | Ir +0.68%, cycles x1.011 | refused |
| covered-fill pre-stored prefix skip, Dense policy | Ir +0.68%, branches +3.44%, bmiss +1.70%, cycles x1.014 | Ir +5.21%, branches +7.21%, bmiss +1.86%, cycles x1.016 | Ir +1.42%, branches +5.26%, bmiss +6.58%, cycles x1.026 | refused |

The `rep1_chain` form is the one candidate with an instruction cut of size on both shapes. Locked position-balanced `prof enc 1 10` over eight pairs reads `jsonreal` base 0.3320 s against candidate 0.3330 s (cand/base mean 1.0030, median 1.0030, range 0.9970..1.0122) and `json` base 0.4440 s against 0.4460 s (mean 1.0041, median 1.0045, range 0.9716..1.0227). The removed checks sit behind the emission's covered fill and the next pair's load chain, so the loop's cycles do not follow its instruction count.

The covered-fill prefix skip exposed one byte-identity constraint for this class. The strided fill grid's insertion parity moves when the span start shifts by one, so the restricted Dense-only form keeps the plain and dense cells byte-identical on the corpus xors while the ungated strided variant changed `jsonreal` 4,224,162 to 4,224,175 B and `textreal` 13,561,072 to 13,551,681 B.

**Verdict: refused, no encoder code lands; the tree returns to `b7dde4cb`.** Both JSON cells keep their R155 census deficits. On `jsonreal` the wall follows the scan's candidate and head-table L2 loads and the fill's write-allocate stores, and instruction cuts in the shadow of those loads do not convert. On `json` the dense body's excess is spread across the rep prefilter, resolve and fold arithmetic and a fill whose store allocation and branch mispredicts dominate its cycles, while every added live value re-rolls the loop's register allocation. The reopen condition is a byte-identical form that shortens the pair's candidate or head-table load latency, or removes fill store allocation without recomputing hashes, at zero added loop live state and at least 2 percent wall on `jsonreal.fastest` or `json.fastest` over eight position-balanced pairs with the l3/l9/l13 controls inside the spread.

Reproduction. Artifacts and logs sit under `/root/programs/fork/zstdx-targets/r156-u/`: base binary `zstdx-bench-base`, refused-form binaries `zstdx-bench-repchain` and `zstdx-bench-fillskip`, the `r156u-repchain.patch` diff, scripts `ab.py` and `cycstat.py`, and `logs/`, `census/`, `dbg/` and `zref/`. The reference harness is `zref/zref <file> 1 <iters>`; callgrind uses `prof enc 1 1`, cachegrind adds `--D1=32768,8,64 --LL=33554432,16,64`, counters use `perf stat -x -e instructions:u,branches:u,branch-misses:u` over `prof enc 1 5`, and the census uses `cargo build --release -p zstdx-bench --features scan_census`. Corpus fingerprints: `jsonreal.raw` 33,554,432 B `bd4618ad550291b3`, `json.raw` 33,554,523 B `7630a167b1692a09`, `textreal.raw` 33,554,432 B `7b761c83755b8efb`, `text.raw` 33,554,432 B `f6d7f4f79cb4c8ac`.

## The dfast probe schedule and known-prefix extend (R156 lane S)

Recorded 2026-12-18 (R156 lane S). Base `2b5256b0`. The R152 long-probe `selectAddr` admission had landed as a branchless pointer select, and the later hit-path hardening in `368c653c` wrote the bound as `idx < ip_idx` directly. LLVM then folded that admission test ahead of the `word == v0` byte compare again. On the 1 MiB `jsonreal` callgrind cell the scan (`start_matching_dfast::<false,false,17,16,false,false>`) read 10,146,472 Ir, 1,242,874 branches and 133,644 simulated mispredicts. The hoisted long-probe admission branch executed 98,245 times with 32,730 mispredicts, and the short probe's strict `idx < ip` branch executed 79,030 times with 29,173.

This lane replaces both admission expressions with one exact wrapping u64 distance predicate. `candidate_in_window` evaluates `(ip as u64).wrapping_sub(idx as u64).wrapping_sub(1) < max_window`, which equals `idx < ip && idx + max_window >= ip` under the scan's `ip + max_window < 2^32` bound. The predicate stays in the hit path after the byte-compare branch, so the long and short probes each carry one hot compare branch. The short probe also takes the `selectAddr` candidate pointer that the long probe already used. The upgrade probe keeps the strict bounds because it sits on the short-hit path where the select raised textreal cycles. The predicate takes the `usize` window index directly. Casting it to `u32` before the widening changed the scan roll by one byte and cost textreal 3 to 7 percent wall in the helper spellings, so the exact `let dist` codegen stays in the shipped form.

The forward extend now starts after the 8 bytes that the long and upgrade probes already verified. `extend_match_after8` returns `8 + extend_match(win, i + 8, j + 8)` and `extend_match_gap_after8` clamps the remaining cap. The first SSE2 chunk covers bytes 8 through 24 instead of bytes 0 through 16, which moves the chunk boundary from 16 to 24 while the returned length stays the full common prefix. The known-4 form was priced and refused in [negative matchers](../negative/matchers.md#r156-lane-s-dfast-probe-and-extend-forms-refused).

**Decomposition.** Final 1 MiB `jsonreal` callgrind reads 15,534,838 Ir, 1,791,692 branches and 88,558 mispredicts against the base 15,687,996 Ir, 1,924,161 branches and 156,477 mispredicts. The scan reads 10,072,111 Ir (-0.73 percent), 1,158,573 branches (-6.8) and 68,149 mispredicts (-49.0), split across parse_dfast 32,926, tables 5,522 and hash extends 19,787. One alternating `perf stat -e instructions,branches,branch-misses,cycles -- <bench> prof enc 3 2` pair reads `jsonreal` base 896.2M instructions, 112.7M branches, 7.18M branch misses and 559.1M cycles against candidate 877.2M, 105.6M, 4.56M and 475.8M, down 2.1, 6.3, 36.5 and 14.9 percent. The same pair reads `textreal` base 2,733.4M instructions, 330.9M branches, 12.61M misses and 1,379.2M cycles against candidate 2,667.1M, 313.2M, 11.56M and 1,363.3M, down 2.4, 5.4, 8.3 and 1.2 percent.

**Wall.** Locked position-balanced interleaved A/B of the base and candidate release binaries, six pairs per side, `flock -x /tmp/myflock.lock` re-acquired per invocation with `taskset -c 23`, raw logs under `/root/programs/fork/zstdx-targets/r156-s/ab-*.log`. Bulk `matrix --mode enc-st --parallel 1 --shape jsonreal,textreal,json --file bench/big/dll100.raw --level fast --budget-ms 200`, zstdx MiB/s base then candidate by pair: `jsonreal.fast` base 765, 754, 746, 770, 750, 752 and candidate 883, 898, 869, 848, 866, 893, pair ratios 1.1542, 1.1910, 1.1649, 1.1013, 1.1547, 1.1875, median +15.98 percent, x 1.1305 to 0.9780; `textreal.fast` median +0.95 percent over ratios 1.0114, 1.0076, 1.0000, 1.0000, 1.0233, 1.0191, x 0.9990 to 0.9870; `json.fast` median +7.84 percent over ratios 1.0501, 1.0909, 1.0727, 1.0453, 1.0841, 1.1236, x 1.0175 to 0.9480; `dll100.fast` median +3.15 percent over ratios 1.0474, 1.0081, 0.9840, 1.0410, 1.0422, 1.0220, x 0.8495 to 0.8270. The level-3 `jsonreal` cell is the same cell as `jsonreal.fast` and `jsonreal.l3`.

Stream ST `matrix --mode enc-stream --no-mt --parallel 1 --shape jsonreal,textreal,json --file bench/big/dll100.raw --level fast --budget-ms 200`, six pairs per side: `jsonreal.fast.stream` median +13.66 percent over ratios 1.1343, 1.1195, 1.1372, 1.1421, 1.1361, 1.1384, x 0.9705 to 0.8620; `textreal.fast.stream` median +1.30 percent over ratios 1.0112, 0.9963, 1.0302, 1.0418, 0.9926, 1.0149, x 0.9430 to 0.9295; `json.fast.stream` median +2.65 percent over ratios 1.0393, 1.0184, 1.0454, 1.0327, 1.0102, 1.0204, x 0.8945 to 0.8710; `dll100.fast.stream` read median +0.40 percent in the first six pairs with two noisy pairs and +2.24 percent over ratios 1.0605, 0.9835, 0.9816, 1.0270, 1.1743, 1.0179 in a second six-pair session at `--budget-ms 300`, x 0.7985 to 0.7815.

**Byte identity and gates.** The 98-frame bulk dump and 392-frame stream dump diff empty against the base binary, and the 120-cell ratio sweep reports identical sizes. `mtcheck --workers 2,8` passes on `bench/corpus` and `bench/big`. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets`, `cargo test -p zstdx` debug, release, no-default-features and `--profile paranoid` are green. New tests are `candidate_window_matches_strict_bounds` and `extend_match_after8_matches_full_lcp`. Artifacts and probe binaries live under `/root/programs/fork/zstdx-targets/r156-s/`.

## The row band's AVX-512 phase-1 collect (R156 lane T)

Recorded 2026-12-18 (R156 lane T). Base `fc0e4ca7`. The lane attacked the remaining prose row-band walls `textreal.l9` (`textreal.balanced`, x1.056 to x1.062 bulk-st and behind on stream-st), `textreal.l6` x1.043 and `text.l6` x1.023 at byte-identical frames. The stock level-9 encode reads 6,512.32M instructions, 2,367.53M cycles, 929.57M branches and 25.97M branch misses on 32 MiB `textreal.raw`, with `start_matching_row_impl::<21, 5, 4, false, false>` at 95.0 percent of instructions. Its scalar phase-1 collection runs about 19 instructions per candidate over 10.05 candidates per search (tag mask, 24-bit distance subtract and mask, reach compare, zero-sentinel test, candidate rebuild, buffer store, prefetch and loop control), and the loop head and exits are the largest branch-miss site. Level 8 reads 6,304.52M instructions, 2,304.20M cycles, 879.80M branches and 29.33M misses. Level 7 reads 5,073.09M instructions, 1,747.00M cycles, 669.96M branches and 20.73M misses. Level 6 reads 4,283.47M instructions, 1,520.98M cycles, 465.65M branches and 16.60M misses, with its eight-attempt scalar loop fully unrolled into fixed buffer slots.

**Landed form.** `row_collect_avx512` collects a 16-entry `ROW_LOG` 4 row in one AVX-512 pass: one 64-byte load covers the whole row line, `vpsrld` and `vpcmpeqd` form the tag mask, `vpsubd` and `vpandd` form the 24-bit distance, `vpcmpud` checks the reach bound, `vptestmd` drops the zero sentinel, `ror` rotates the mask to head order, `pdep` keeps the lowest `attempts` set bits, `vpsubd` rebuilds the candidates in slot order, `vpermd` moves them to age order, `vpcompressd` packs them into the 16-slot candidate buffer and `popcnt` returns the count. The helper prefetches the 16 compressed lanes with `prefetcht0`, so zero lanes prefetch the window base. The carried-probe phase-2 verify mirrors the scalar `row_search_cap` loop and is kept in its own `row_search_cap4_avx` so the scalar profile bodies keep their compiled shape. `start_matching_row` selects the AVX body only for the `L7`, `L8` and `L9` stock profiles on processors that pass the `SimdTier::Avx512` clamp plus `avx512f`, `bmi2` and `popcnt`, resolved once per block. The scalar `L5`, `L6` and `L9_LIGHT` bodies, `LDM` rows and non-x86 or no-std builds keep the original search. The level-6 profile symbol stays at its base size `0x61e6` with identical instruction bytes.

The form is byte-identical by construction: the tag mask, unsigned distance bound, zero sentinel, head rotation, attempt cap, age order and candidate values are the scalar loop's expressions, and the output was checked by the full dump and ratio gates below. The unit test `avx512_row_collect_matches_scalar` compares the AVX path against the scalar `row_search` over two tags including tag 0, the zero sentinel, four head values, attempt caps 1/8/15/16, two reach bounds, the 16 MiB position wrap and a rotated-head sweep.

**Hardware counters (`perf stat`, one `prof enc <level> 1` encode on 32 MiB `textreal.raw`, median of three interleaved pairs).**

<!-- prettier-ignore -->
| cell | base Ir | final Ir | delta | base cycles | final cycles | delta | branches | delta | branch misses | delta |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `textreal.l6` | 4,283.47M | 4,283.47M | 0.00% | 1,520.98M | 1,530.81M | +0.65% | 465.65M | 0.00% | 16.60M | +0.29% |
| `textreal.l7` | 5,073.09M | 4,156.14M | -18.07% | 1,747.00M | 1,722.55M | -1.40% | 669.96M | -35.17% | 20.73M | -13.52% |
| `textreal.l8` | 6,304.52M | 4,843.24M | -23.18% | 2,304.20M | 2,136.28M | -7.29% | 879.80M | -34.91% | 29.33M | -15.24% |
| `textreal.l9` | 6,512.32M | 4,835.59M | -25.75% | 2,367.53M | 2,176.30M | -8.08% | 929.57M | -36.24% | 25.97M | -7.37% |

The level-6 instruction, branch and miss counts are identical to the base because the scalar body is unchanged. Its cycle reading sits inside the paired noise.

**Locked position-balanced wall (`prof enc`, 6 pairs per cell, candidate/base per-pair medians and ranges).**

<!-- prettier-ignore -->
| cell | base s | final s | median ratio | speedup | range |
|---|---:|---:|---:|---:|---|
| `textreal.l9` | 0.9020 | 0.8315 | 0.9233 | +8.30% | 0.9181..0.9308 |
| `textreal.l8` | 0.8820 | 0.8090 | 0.9171 | +9.04% | 0.9134..0.9225 |
| `textreal.l7` | 0.6695 | 0.6565 | 0.9821 | +1.83% | 0.9762..0.9865 |
| `textreal.stream9` | 1.7798 | 1.6274 | 0.9115 | +9.71% | 0.9008..0.9209 |
| `text.l9` | 0.2575 | 0.2395 | 0.9262 | +7.96% | 0.9225..0.9414 |
| `jsonreal.l9` | 0.2585 | 0.2450 | 0.9440 | +5.93% | 0.9344..0.9611 |
| `dll100.l9` | 1.0945 | 1.1035 | 0.9996 | +0.04% | 0.9651..1.0156 |
| `textreal.l6` (control) | 0.5840 | 0.5870 | 1.0069 | -0.68% | 1.0000..1.0173 |
| `text.l6` (control) | 1.8570 | 1.8695 | 1.0059 | -0.59% | 0.9989..1.0173 |
| `jsonreal.l6` (control) | 0.2070 | 0.2090 | 1.0097 | -0.96% | 1.0096..1.0195 |

`textreal.stream9` is `prof enc-stream-read 9 4 bench/corpus/textreal.raw 1`. The three level-6 controls execute identical instruction bytes and sit within one percent of base. Level 6 was probed with the same AVX collect and measures +4.6 percent cycles there: its eight-attempt scalar loop is already unrolled and short enough that the outlined helper's call, return and `vzeroupper` cost more than the collect saves. The level-7 cell gains 1.83 percent wall despite an 18 percent instruction cut, while levels 8 and 9 convert the larger search share.

Refused forms on the way to this landing: a padded fixed-trip phase-2 verify unrolled 8/16 slots with the last collected candidate repeated as padding. It cut level-9 instructions 3.67 percent and branch misses 6.19 percent, but grew the two row bodies from 25.1 KB to 35.0 KB and 21.1 KB to 40.7 KB and read +1.36 percent cycles there, and it is recorded in [negative matchers](../negative/matchers.md#r156-lane-t-the-padded-fixed-trip-verify-and-the-avx-512-gather-filter-refused). An AVX-512 gather at probe zero that loaded and filtered the candidate words was byte-identical but regressed wall 20 to 30 percent through gather serialization, and prefetching before the compress or permuting the row entries before the tag compare moved dependent latency onto the collect's critical path. Both are recorded in the same negative section.

**Gates.** Bulk `dump --all-levels` 98 of 98 frames `diff -r` empty against `zstdx-bench-base` (levels 1,3,9,10,11,12 then 13,16,17 then 18,19 then 20,21,22, parallel 4). Streaming `dump --stream --all-levels --workers 4` 392 of 392 frames `diff -r` empty per level, parallel 4. `ratio --no-ref --parallel 8` over the 120-cell tier sweep compares identical cell sizes. `mtcheck --workers 2,8` reads ALL OK on `bench/corpus` and `bench/big`. `cargo test -p zstdx --lib` debug reads 702 passed. `cargo test -p zstdx --release` reads 697 lib plus 2 `decoder_alloc`, 14 `mt_piece_decode` and 25 doctests. `cargo test -p zstdx --no-default-features` reads 359 lib plus 2 and 23 doctests. `cargo test --profile paranoid -p zstdx` reads 702 lib plus 2, 14 and 25 doctests. `cargo fmt --all -- --check` is clean, `cargo check -p zstdx --no-default-features` exits 0, and `cargo clippy -p zstdx --all-targets` exits 0 with the tree's existing warnings.

Reproduction. Base binary `zstdx-bench-base` and landed binary `zstdx-bench-final` sit under `/root/programs/fork/zstdx-targets/r156-t/`, with `ab.py`, `ab-final/`, `perf-final.txt`, `ratio-{base,cand}.txt`, `dump-*.log`, `test-*.log`, `clippy2.log` and the WIP diff. Counters ran `taskset -c 20 perf stat -x, -e cycles:u,instructions:u,branches:u,branch-misses:u <bin> prof enc <level> 1 bench/corpus/textreal.raw` under the exclusive lock. Wall ran `ab.py` with `taskset -c 20 <bin> prof enc <level> <iters> bench/corpus/<shape>.raw` over six position-balanced pairs per cell under the exclusive lock.

## The level-6 row band's hosted AVX-512 collect (R156 lane Z)

Recorded 2026-12-18 (R156 lane Z). Base `b49cb408` (main after R156 lane T's AVX-512 collect landed on `L7`/`L8`/`L9`). The lane closed lane T's level-6 reopen: `textreal.l6` x1.043 and `text.l6` x1.023 against libzstd sat on the scalar unrolled eight-attempt loop while the outlined collect measured slower there. Base 32 MiB `textreal.l6` reads 4,283.47M instructions, 1,518.44M cycles, 465.65M branches and 16.54M branch misses; its scalar row body is `0x61e6` bytes. The generic outlined `row_collect_avx512` is `0x151` bytes and its per-search call, argument pushes, `return` and `vzeroupper`, together with the 16-lane extraction group, cost more than the unrolled scalar loop saves at eight attempts: a re-probe with the helper selected for L6 read 3,957.26M instructions (-7.64%) and +2.39% cycles over two encodes of `textreal.raw` (three readings; the earlier lane T probe read +4.6%). The L6 row has at most eight collected candidates, so lanes 8 through 15 stay zero and their prefetch group only prefetches the window base.

**Landed form.** The scan body moved verbatim to `row_scan_body.incl`, a source fragment included by two wrappers: the existing `start_matching_row_impl` and the new `start_matching_row_impl_avx512` compiled with `#[target_feature(enable = "avx512f,bmi2,popcnt")]`. Both wrappers expand the same tokens at their own function boundary, so the thirty-three pre-existing `start_matching_row_impl` symbols keep their base sizes (`L6` scalar `0x61e6`, `L5` `0x45ea`, `L9_LIGHT` `0x6479`, runtime `0x5342` at `ROW_LOG` 4, `L10`-`L12` `0x5455`/`0x590a`). `LANES8` on `row_search_avx` and `row_search_cap4_avx` selects the hosted L6 path on `!LDM && row_avx512_ok()`, where `row_collect_avx512::<true>` inlines at the restart-phase search sites; the hosted L6 body is `0x504e` bytes. The `L7`/`L8`/`L9` profiles keep their outlined call to `row_collect_avx512::<false>`, which grows from `0x151` to `0x16c` with the shared mask changes below. The include fragment is not a Rust module, so `cargo fmt` leaves it; its formatting mirrors `parse_row.rs` and `cargo fmt --all -- --check` stays clean.

`row_collect_avx512` keeps the row, mask and age-order semantics of lane T's helper with four changes. The `tag == 0` sentinel test branches out of the common tag path because a zero entry carries tag 0 and `tmask` already drops it for every other tag. The two mask registers reach GP independently and combine with one `and` in inline asm, keeping the tag compare off the distance chain; the source form without that barrier folds the compares into one serial `k`-merge chain. The full rotated mask compresses in age order and the returned count is capped at `attempts`; the first `attempts` packed lanes equal the `pdep`-selected first `attempts` set bits, so the attempt-mask step is redundant. The distance is permuted to age order before the candidate subtraction (one `vpermd`). The `LANES8` branch stores the eight compressed lanes as eight four-byte volatile stores with eight `prefetcht0` prefetches, so the narrow phase-2 loads forward and zero upper lanes are not prefetched; the wide rows keep the 16-lane store and prefetch groups. The `L6` hosted body inlines the collect without the per-search call, return and `vzeroupper`; the `L7`/`L8`/`L9` profiles keep the outlined helper and their base phase-2 bodies.

The form is byte-identical by construction: the accepted candidate set, unsigned 24-bit distance, reach bound, sentinel, head rotation, attempt cap and age order match the scalar expressions. The unit test `avx512_row_collect_matches_scalar` exercises both the sixteen-lane geometry and the `LANES8` eight-attempt geometry, including the count cap for attempts above eight, tag 0, sentinel slots, head rotation, reach rejects and the 16 MiB position wrap.

**Hardware counters (`perf stat`, one `prof enc 6 1` encode on 32 MiB `textreal.raw`, median of three interleaved pairs).**

<!-- prettier-ignore -->
| cell | base Ir | final Ir | delta | base cycles | final cycles | delta | branches | delta | branch misses | delta |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `textreal.l6` | 4,283.47M | 3,778.26M | -11.79% | 1,518.44M | 1,465.95M | -3.46% | 465.65M | -17.44% | 16.54M | -5.69% |

**Locked position-balanced wall (final binary, 6 pairs per cell, candidate/base per-pair medians and ranges).**

<!-- prettier-ignore -->
| cell | base s | final s | median ratio | speedup | range |
|---|---:|---:|---:|---:|---|
| `textreal.l6` | 0.5870 | 0.5615 | 0.9566 | +4.54% | 0.9489..0.9608 |
| `text.l6` | 1.8725 | 1.7735 | 0.9482 | +5.46% | 0.9369..0.9517 |
| `jsonreal.l6` | 0.2095 | 0.2020 | 0.9688 | +3.22% | 0.9476..0.9903 |
| `textreal.l7` (control) | 0.6550 | 0.6285 | 0.9617 | +3.98% | 0.9234..0.9723 |
| `textreal.l8` (control) | 0.8095 | 0.7775 | 0.9617 | +3.99% | 0.9474..0.9655 |
| `textreal.l9` (control) | 0.8370 | 0.8145 | 0.9707 | +3.01% | 0.9529..0.9854 |
| `jsonreal.l9` (control) | 0.2505 | 0.2420 | 0.9699 | +3.11% | 0.9336..1.0360 |

The wall cells ran `prof enc <level> 2` on `textreal.raw` and `jsonreal.raw`, and `prof enc 6 8` and `prof enc 9 8` on `text.raw`. `jsonreal.l6` moves with the L6 profile; the level 7, 8 and 9 controls move with the shared helper's mask changes and all read faster, with no control regression.

Refused forms on the way to this landing: the outlined helper at L6 (+2.39% cycles at -7.64% instructions), the hosted inline collect with the 64-byte candidate store, 16-lane prefetch and `pdep` (+0.80% cycles at -13.77% instructions), the row-entry permutation to age order before the tag compare (+0.86% cycles against the distance-permute form), and branchless mask merges where LLVM serialized the tag, reach and sentinel compares (+1.61% cycles). They are recorded in [negative matchers](../negative/matchers.md#r156-lane-z-the-level-6-collect-forms-refused-before-the-hosted-inline).

**Gates.** Bulk `dump --all-levels` 98 of 98 frames `diff -r` empty against `zstdx-bench-base` (levels 1,3,9,10,11,12 then 13,16,17 then 18,19 then 20,21,22, parallel 4). Streaming `dump --stream --all-levels --workers 4` 392 of 392 frames `diff -r` empty (levels 1,3,9 then 10,11,12 then 13,16,17 then 18,19 then 20,21,22, parallel 4). `ratio --no-ref --parallel 8` over the 120-cell tier sweep compares identical cell sizes. `mtcheck --workers 2,8` reads ALL OK on `bench/corpus` and `bench/big`. `cargo test -p zstdx` debug reads 704 lib, 2 `decoder_alloc`, 14 `mt_piece_decode` and 25 doctests. `cargo test -p zstdx --release` reads 699 lib plus 2, 14 and 25. `cargo test -p zstdx --no-default-features` reads 361 lib plus 2 and 23 doctests. `cargo test --profile paranoid -p zstdx` reads 704 lib plus 2, 14 and 25 doctests. `cargo fmt --all -- --check` is clean, `cargo check -p zstdx --no-default-features` exits 0, and `cargo clippy -p zstdx --all-targets` exits 0 with the tree's existing warnings.

Reproduction. Base binary `zstdx-bench-base` and landed binary `zstdx-bench-final` sit under `/root/programs/fork/zstdx-targets/r156-z/`, with `ab_final.py`, `ab-final-z/`, `perf-l6-final-z.txt`, `perf-final-z.txt`, `ratio-{base,cand}.txt`, `dump-bulk-*`, `dump-stream-*`, `test-*.log`, `clippy.log` and `check-nodefault.log`. Counters ran `taskset -c 20 perf stat -x, -e cycles:u,instructions:u,branches:u,branch-misses:u <bin> prof enc 6 1 bench/corpus/textreal.raw` under the exclusive lock over three position-balanced pairs. Wall ran `ab_final.py` with `taskset -c 20 <bin> prof enc <level> <iters> bench/corpus/<shape>.raw` over six position-balanced pairs per cell, each invocation taking a `flock -x -w 60 /tmp/myflock.lock` window with `timeout` inside.

**Post-landing level-6 matrix census.** `matrix --mode enc-st --parallel 1 --shape json,text,skewed,jsonreal,textreal --file bench/big/dll32.raw --file bench/big/dll100.raw --full-ladder --level 6 --budget-ms 200` on the merged tree reads every level-6 cell at parity or ahead of libzstd-6: `json.l6` x0.933 [0.922..0.937] n=3 at 5,033,697 against 5,829,475 B, `text.l6` x0.957 [0.956..0.959] at 7,458,974 against 7,433,598 B, `skewed.l6` x0.040 [0.038..0.041] at 16,782,178 against 18,045,761 B, `jsonreal.l6` x0.934 [0.933..0.937] at 3,348,276 against 3,393,824 B, `textreal.l6` x0.991 [0.990..0.994] at 11,001,814 against 10,952,448 B, `dll32.l6` x0.953 [0.945..0.954] at 6,354,106 against 6,226,921 B and `dll100.l6` x0.954 [0.954..0.955] at 28,324,150 against 27,788,011 B. The R146 level-6 row-band deficit is closed. Raw log `/root/programs/fork/zstdx-targets/r156-z/level6-matrix.log`.

## The opt rows' distance-domain tree walks and fill budget 20 (R156 lane AD)

Recorded 2026-12-18 (R156 lane AD). Base `836a76b7`. This lane resolved the R156 lane F reopen on the level-17 opt row: `jsonreal.opt` bulk-ST stood at 2,811,332 B against zstd-17 2,751,723 B and `textreal.opt` at 9,414,625 B against 9,341,776 B at the base.

**Landed form.** The level-16/17 opt tree walks (`insert_bt1_opt` and the opt branch of `get_all_matches` in `crates/zstdx/src/encoding/opt.rs`) run in stored-entry distance space. A candidate carries its distance `d = pack(pos) - entry`. The window pointer is `cur - d`, the ring slot is the stored entry masked to the ring, and the shared-prefix carry, candidate order, `OPT_NUM` length cap, ring-floor stop and insertion return skip match the stock walks. The opt tree keys its ring by the stored entry's low bits. Within an origin epoch that key is the absolute position's ring key shifted by a constant, so collision classes match and entries from an earlier origin stay invalid. Both walks keep the carried prefix, use a pointer compare returning the order bit directly, and reload the selected child after hinting both children's ring lines and window lines (`prefetch_child_nodes_entry` and `prefetch_child_windows` through `idx_q = idx - pack(pos)`). `OPT17_FILL_BUDGET = 20` applies to the level-17 opt profile only. Level 16 keeps budget 16 because budget 20 moved the level-16 `json` frame by +87,986 B in the dump probe. At budget 16 the walks stay byte-identical: the level-16 bulk dump diffs empty and `opt_distance_tree_matches_runtime` pins the tree, shifted ring, cursor and match list against the runtime profile. New tests: `compare_from_opt_matches_reference` and `opt_distance_tree_matches_runtime`.

**Instructions (`perf stat -e instructions:u`, one `prof enc 17 1` pass per cell).**

| cell | base Ir | final Ir | delta |
|---|---:|---:|---:|
| `jsonreal.l17` | 13,854,104,359 | 13,440,143,878 | -2.99% |
| `textreal.l17` | 38,484,508,791 | 37,285,265,658 | -3.12% |
| `json.l17` | 41,092,431,058 | 42,166,515,313 | +2.61% |

The `json` instruction rise is the budget-20 parse feedback. The child window-line hints keep its locked wall inside the 2 percent bar.

**Locked position-balanced wall (`prof enc 17 1`, six pairs per side, candidate over base).**

| cell | base median s | final median s | ratio median | mean | range |
|---|---:|---:|---:|---:|---|
| `jsonreal.l17` | 1.1010 | 1.0770 | 0.9809 | 0.9836 | 0.9598..1.0136 |
| `textreal.l17` | 4.5170 | 4.4305 | 0.9765 | 0.9776 | 0.9686..0.9862 |
| `json.l17` | 3.4925 | 3.5115 | 1.0066 | 1.0114 | 0.9815..1.0615 |

Four-pair controls read median ratios `jsonreal.l13` 0.9932, `jsonreal.l19` 0.9978, `textreal.l13` 1.0010, `textreal.l19` 1.0032, `json.l13` 0.9943 and `json.l19` 1.0047, all inside 1.1 percent of base.

**Byte ledger (dump frames).** Bulk l17 moves four frames, all denser: `json` 4,487,005 to 4,480,311 B (-6,694), `jsonreal` 2,811,332 to 2,809,228 B (-2,104), `text` 577,684 to 575,346 B (-2,338) and `textreal` 9,414,625 to 9,370,748 B (-43,877). Stream l17 moves sixteen frames: the `st` and `st-pledged` frames carry the same four deltas, and the `mt4` and `mt4-pledged` frames move `json` 4,482,334 to 4,479,955 B (-2,379), `jsonreal` 2,797,214 to 2,796,758 B (-456), `text` 577,767 to 575,429 B (-2,338) and `textreal` 9,432,641 to 9,423,761 B (-8,880). `skewed`, `random` and `zeros` stay identical at l17, and every other level is identical in both ladders.

**Ratio sweep (168 cells, `--parallel 4 --mt-workers 4`).** Sixteen cells move, the four shapes' `opt` cells across `bulk-st`, `bulk-mt`, `stream-st` and `stream-mt`, with the dump frame deltas. The 168-cell geo-mean moves +3.27% to +3.29%, and the worst cell `jsonreal.opt.bulk-st` moves -2.12% to -2.05% against zstd-17. The MT-minus-ST residue grows on `textreal.opt` from 18,021 to 53,018 B (`bulk-mt` minus `bulk-st`) and on `jsonreal.opt` from -14,113 to -12,465 B. Record the MT job-head residue change in `opt-row-job-head-residue`.

**Gates.** Bulk `dump --all-levels` (98 frames, per level, parallel 4): levels 1,3,9,10,11,12,13,16,18,19,20,21,22 diff empty, level 17 moves the four frames above. Stream `dump --stream --all-levels --workers 4` (392 frames, per level, parallel 6): levels 1,3,9,10,11,12,13,16,18,19,20,21,22 diff empty, level 17 moves the sixteen frames above. All 20 moved frames decode byte-exact through the zstd 1.5.7 CLI. `mtcheck --workers 2,8` reads ALL OK on `bench/corpus` and `bench/big`. Suites: debug 707 lib + 2 + 14 + 25 doctests, release 702 lib + 2 + 14 + 25, no-default-features 363 lib + 2 + 23, paranoid 707 lib + 2 + 14 + 25, all green. `cargo fmt --all -- --check` is clean and `cargo clippy --workspace --all-targets` exits 0 with no `opt.rs` warnings.

Reproduction. Artifacts under `/root/programs/fork/zstdx-targets/r156-ad/`: base binary `zstdx-bench-base`, candidate `zstdx-bench-K20` (`.text` byte-identical to `zstdx-bench-final3`), driver `ab.py`, wall logs `ab-Kfinal-*-p6.log` and `ab-Kctl-*-p4.log`, counter logs `perfstat-base-*.log`, `perfstat-K-*.log` and `perfstat-final3-*.log`, dump trees `dumps/{b,c,sb,sc}*` with `dump-moved-ledger.txt`, ratio logs `ratio-base-full.log`, `ratio-K20-full.log` and `ratio-moved-ledger.txt`, CLI log `cli-roundtrip.log`, `mtcheck-*.log`, suite logs `test-*.log` and clippy logs `clippy5.log`.

## The Fastest row's fill prefix and strided pair probes (R157 lane B)

Recorded 2026-12-19 (R157). Base `30f50eae`. This lane tested two byte-identical forms on the Fastest row's single-thread prose cells at level 1 (`textreal`, `text` bulk-st and read-stream-st, with `jsonreal` and `json` controls). No encoder code lands; the refusal is in [negative matchers](../negative/matchers.md#r157-lane-b-the-fastest-rows-pair-prefix-fill-skip-and-strided-pair-load-refused).

The pair-prefix skip exploits the duplicate indexing between the scan head and the covered fill. The scan stores `p0` and `p1` at the pair head before probing; a short emission (`match_len <= 16`) starting at the probe position makes the covered fill write the same slots in the same ascending order. The skip count is carried in the fast row's unused `TableEmit::origin` field (`back == 0` gives 2 positions for a p0 probe; a p1 probe gives 1 at `back == 0` and 2 at `back == 1`), set at the four steady emit sites and cleared in `TableEmit::emit` after the fill so `rep1_chain` emissions stay unaffected. The strided grid must not skip: its every-second parity leaves a collided head slot on the head value instead of the dense sequence's second slot, and the ungated build changed `textreal.l1` from 13,561,072 to 13,561,119 B. The dense-only build is byte-identical on all seven corpus shapes at level 1.

Counters (`perf stat -x, -e cycles,instructions,branches,branch-misses`, two interleaved pairs over `prof enc 1 4`, four encodes per invocation):

<!-- prettier-ignore -->
| cell | cycles base | cycles cand | delta | instructions base | instructions cand | delta | branches delta | misses delta |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `textreal` | 2,214.99M | 2,240.73M | +1.16% | 6,013.77M | 6,036.61M | +0.38% | +0.54% | +0.33% |
| `text` | 1,922.96M | 1,951.81M | +1.50% | 5,042.93M | 4,985.76M | -1.13% | -1.74% | +0.75% |
| `jsonreal` | 804.31M | 807.88M | +0.44% | 2,037.86M | 2,021.98M | -0.78% | -1.54% | +0.65% |
| `json` | 1,022.96M | 1,036.83M | +1.36% | 3,517.49M | 3,587.95M | +2.00% | +0.02% | +1.34% |

The fill skip cuts `text` instructions and branches because its blocks are dense, but the scan-side carrier stores and code-shape roll raise cycles on every cell; `textreal` is mostly strided and pays only the carrier cost, while `json` pays the emit fraction plus its long-match bypass.

The strided pair-load form replaces the second 8-byte load of each stride-2 pair with `v >> 16` from the first load, and removes the always-true long-match `hi > lo` inner branch. Its level-1 corpus xors match base. The outlined fill body keeps `0x1a8` bytes and its strided loop still reads 18 instructions per two inserts: the lift removes one load and adds a copy and a shift, leaving the instruction ledger unchanged. Two interleaved `perf stat` pairs over `prof enc 1 4` read instruction ratios 0.998/1.001 on textreal, 1.000/1.000 on text, 0.990/0.999 on jsonreal and 0.990/0.999 on json, with cycle ratios 0.981/0.993, 0.989/0.998, 0.971/0.990 and 0.973/0.984; the first base pair in each cell carries a cold-process count bump and no wall A/B was spent on the form.

Artifacts: `/root/programs/fork/zstdx-targets/r157-b/` holds `zstdx-bench-base`, `zstdx-bench-cand2`, `zstdx-bench-cand3`, `lanes-base`, `lanes-cand2`, `bytes-prof-cand2.log`, `bytes-prof-cand3.log`, `perf-cand2.log`, `fill-base-cli.asm`, `fill-cand3-cli.asm`, `scan-base.asm`, `scan-cand2.asm` and `base-src/`. Reproduction: `taskset -c 20 perf stat -x, -e cycles,instructions,branches,branch-misses <bin> prof enc 1 4 bench/corpus/<shape>.raw`, under the machine lock.
## The row band's pair-unrolled phase-2 verify (R157 lane F)

Recorded 2026-12-19 (R157). Base `16a4e176` (code `30f50eae`). The lane targeted the balanced prose row cell and the row family's prose cells after the R156 AVX-512 collect landings, using tourbillon `lanes` replay comparison at unchanged frame bytes. The base binaries are `zstdx-bench-base` for counters and `lanes-base` for the lane cells; the candidate is `zstdx-bench-candB` and the `lanes` build of the same source.

**Landed form.** `row_search_cap4_avx` consumes the collected candidates in pairs instead of one at a time. The candidate buffer carries a seventeenth slot; an odd collected count copies the last candidate into slot `n`, so the pair read always sees initialized memory. When the first candidate hits, the cursor advances by one and the second by two, so the carried-probe update and every verify stay in age order. The duplicate never passes the beat check its source failed, so the accepted candidate set and output bytes are unchanged.

**Counters (release `perf stat`, 32 MiB `textreal.raw`, level 9, two interleaved base/candidate pairs, one encode per sample).**

<!-- prettier-ignore -->
| build | instructions | branches | branch misses | cycles | L1 load misses |
|---|---:|---:|---:|---:|---:|
| base | 4,857.52M | 614.71M | 24.03M | 2,111.2M | 140.6M |
| candidate | 4,808.68M (-1.01%) | 589.73M (-4.06%) | 23.57M (-1.89%) | 2,077.0M (-1.62%) | 139.1M |

**Locked tourbillon `lanes` replay compare** (`--max-time 45s --min-samples 8 --compare-bin lanes-base`, base recorded under the same knobs). `pairs` is the kept pair count; the delta is the candidate time over the base time.

<!-- prettier-ignore -->
| cell | pairs | delta | interval | verdict |
|---|---:|---:|---:|---|
| `bulk/textreal/l9` | 16 | -2.21% | ±0.891% | improved |
| `stream/read/st/open/textreal/l9` | 8 | -2.50% | ±0.863% | improved |

**Controls (same knobs, base recorded for each cell).** `bulk/textreal/l8` -3.27% [8 pairs, ±0.69%, improved], `bulk/textreal/l7` -3.89% [8 pairs, ±0.626%, improved], `bulk/textreal/l6` -1.49% [32 pairs, ±0.198%, improved], `bulk/text/l9` -3.57% [32 pairs, ±1.82%, inconclusive: unconfirmed], `bulk/jsonreal/l9` -0.76% [188 pairs, ±0.474%, inconclusive: cap], `bulk/json/l9` +0.68% [136 pairs, ±0.594%, inconclusive: cap], `bulk/jsonreal/l6` +0.13% [64 pairs, ±0.659%, unchanged], `bulk/text/l6` -0.29% [16 pairs, ±0.541%, unchanged], `stream/text/l9` -1.95% [32 pairs, ±0.431%, improved], `stream/json/l9` -4.94% [8 pairs, ±2.05%, improved] and `stream/jsonreal/l9` -3.75% [8 pairs, ±1.29%, inconclusive: unconfirmed]. Every control is flat or faster; the two positive cells sit inside their `cap` intervals and inside the cell spreads. The `lanes` suite has no bulk `l5` or single-threaded bulk `dll`/`skewed` cells; `L5`, `L9_LIGHT` and the LDM row bodies are unchanged code, and `dll100` level-9 bulk `emitframe` output is byte-identical.

**Verdict: landed.** Gates: `dump --levels 5,6,7,8,9 --parallel 2` (35 bulk frames) `diff -r` empty against the base binary; `dump --stream --levels 6,7,8,9 --workers 4 --parallel 2` (112 stream frames) `diff -r` empty; `cargo test -p zstdx` debug passes 708 lib tests plus the integration and doctest suites; `cargo check -p zstdx --no-default-features` exits 0; `cargo fmt --all -- --check` is clean. The parity unit test `avx512_row_collect_matches_scalar` now sweeps attempt caps 0 through 16 and adds a sixteen-candidate case that exercises the padded trailing slot.

**Refused forms and reproduction.** Hosted L7/L8/L9 bodies, the hosted and outlined 16-byte candidate stores, the quad-unrolled phase 2 and the packed six-register helper arguments are recorded in [negative matchers](../negative/matchers.md#r157-lane-f-the-row-bands-hosted-collect-store-quad-unroll-and-packed-argument-forms-refused). Artifacts under `/root/programs/fork/zstdx-targets/r157-f/`: `zstdx-bench-base`, `lanes-base`, `zstdx-bench-candB`, `candB-unroll2.patch`, `compare-candB-targets/`, `compare-candB-controls/`, `base-record/`, `base-record-controls/`, `dumps/`, `test-debug-final.log`, `check-nodef-final.log` and `fmt-check-final.log`.
