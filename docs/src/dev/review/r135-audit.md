# R135 audit: the round's perf landings against the invariants

Scope: the round's six landings on branch `r135-j2` at `e7dc10db` — the fastest row's hash accept bar folded into the probe (`fac0f065`), the opt rows' MT strip fill bound (`9d5858e0`), the LDM fill's lane key (`58ca6bcd`), the Best rows' far tree domain (`e3ea4662`), the narrow-alphabet deep verdict (`e695da63`) and the ultra seed parse's literal reserve (`f898ea64`) — read against [`zstdx-encoder-invariants`](../../../../.agents/skills/zstdx-encoder-invariants/SKILL.md) and the pitfall record. Every landing was byte-gated and suite-green **alone**; this pass asks whether each new proof holds under the invariants and whether the six hold **together**. One landing is holed, the LDM lane key, and is fixed here with its regression test; the other five hold. Two verified properties gain a pin, and one gate-shape gap is filed as `dump-ladder-deep-rows`.

## Verdicts

| landing | subject | verdict |
|---|---|---|
| `fac0f065` | the fastest row's accept bar folded into the probe fold | clean: the admission set is the bar's set, the reads and the gap clamp keep the bar reachable |
| `9d5858e0` | the opt rows' MT strip fill bound at one tree ring | clean: the bound is inside the job view for every strip length |
| `58ca6bcd` | the LDM fill's lane count keyed on its own concurrency | **holed, fixed**: the registration ended with the lane decision, so the serial arm under-counted |
| `e3ea4662` | the Best rows' far repeat class at the 8 MiB knee | clean: the ring and the reach halve together, the sentinels do not move |
| `e695da63` | the narrow-alphabet deep verdict | clean: the verdict is per-frame state, the MT residue is ratio-only and already filed |
| `f898ea64` | the ultra seed parse's literal reserve | clean: one seed site, and the stream's short strip reserves its own span |

## Contract audit

| contract | location | verdict |
|---|---|---|
| a search's admission set is its emission set | `parse_fast.rs:512-519` | honored, proof below: the fold tests exactly the bar's bytes |
| every read stays inside the window's owned bytes | `parse_fast.rs:516`, `:519` | honored: the candidate read is bounded by the position's own read |
| a bound derived from a span floors instead of wrapping | `mod.rs:2472` | honored: `saturating_sub` keeps it in `[base, base + len]` |
| a fill's in-flight registration spans the fill | `ldm.rs:842-858` | **violated, fixed**: it spans the dispatch now, and the arms assert it |
| a tree's ring budget equals its admission window | `params.rs:1384-1398`, `dubt.rs:537` | honored in all three domain classes after the halving |
| the null link is dead by stored form, not by distance | `dubt.rs:187` | honored, unchanged by the smaller ring |
| a per-frame verdict is cleared before the level re-applies | `mod.rs:4074-4082`, `:1872-1882` | honored: `reset` clears, the verdict's own re-apply cannot re-arm |
| a shared staging buffer's reserve is a per-parse contract | `opt.rs:1768` | honored: one seed site, its span, before its stores |
| a debug wall states the proof at the site that holds it | `ldm.rs:859`, `:896` | added with the fix: a gated fill asserts its registration |

## `fac0f065`: the fastest row's hash accept bar

### The admission set is the old `ml >= MIN_ML` set

The deleted sites emitted when `read4` matched and the extend reported `ml >= MIN_ML`; `extend_match` counts the run from byte 0, so `ml >= MIN_ML` is exactly "bytes `0..MIN_ML-1` agree" (`MIN_ML` is 4 on the small-wide instantiation, 6 on the stock scan). The fold tests `((read8(win, cand) ^ v) << (64 - 8 * MIN_ML)) == 0`, which is exactly "the low `8 * MIN_ML` bits of the xor are zero", and `read8` is the little-endian word, so those bits are window bytes `0..MIN_ML-1`. The test therefore implies the 4-byte compare the old gate ran first, and both bodies admit `cand != pos && bytes 0..MIN_ML-1 agree`; the emitted set of a probe site is unchanged, and the deleted `decompress`-side evidence is the byte differential the landing recorded (42 bulk, 42 bulk-mt4 and 168 stream cells).

The dense 6th-byte pre-validation is the same test one byte narrower: it rejected `win[cand + 5] != win[idx + 5]`, the ml-5 band, which the fold's `MIN_ML == 6` rejects outright. The deleted `debug_assert!(!DENSE || MIN_ML == 6)` was its only statement, and the pairing is structural at the dispatch: both dense arms pass `SMALL_WIDE = false` (`mod.rs:4718`, `:4729`), so the dense body is always the `MIN_ML == 6` instantiation.

### The reads stay inside the window

`read8(win, idx)` contracts `idx + 8 <= win.len()`. The scan's own two reads are bounded by the loop gate `end.saturating_sub(pos) >= hash_read` with `block_end` inside the committed window (`idx0 + 8 <= win.len()`), and by the pair arm's `end - pos > hash_read` for `idx1 = idx0 + 1`. The fold's candidate reads need their own bound, and `resolve` supplies it: the taken path returns `(entry - lo)` only under `entry.wrapping_sub(lo) <= idx`, and the fallback returns `ip = idx`, so `cand0 <= idx0` and `cand1 <= idx1` in every arm; a read at the candidate therefore reaches no further than the read at the position that already succeeded. The tail pair (`pair_len == 1`) aliases `idx1 = idx0`, `v1 = v0`, so its second read is the first one's. The change adds no exposure past the committed bytes.

### The gap clamp cannot cap an admitted run below the bar

An admitted candidate carries its first `MIN_ML` bytes, so its true run is at least `MIN_ML`, and the two extend forms cap at `(end - pos)` (`LDM`) and `win.len() - idx0` (the plain extend). The loop gate gives `end - pos >= 8` at the first position; the pair arm gives `end - pos >= 9`, hence `end - pos1 >= 8` at the second, and the tail pair's `pos1 == pos`. The plain extend's own limit `win.len() - idx0` is `>= 8` from the same gate. Since `MIN_ML <= 6`, no admitted run can be clamped below the bar at either position, and the two added `debug_assert!(ml >= MIN_ML as usize)` statements hold on every admitted candidate. The pre-existing one-byte asymmetry between the positions sits inside the span, not at the bar.

### `FOLD_SHIFT` is well defined on both instantiations

`64 - 8 * MIN_ML` is 32 (`SMALL_WIDE`) and 16 (stock). Both are const-evaluated, so the shift count cannot reach 64, and a future `MIN_ML > 8` fails the build in constant evaluation instead of shifting out of range. That ceiling is also the bar's precondition above, which is why the fold's proof needs no further pin.

## `9d5858e0`: the opt rows' MT strip fill bound

`opt_tree_strip` (`mod.rs:930`) is `reach.min(1 << bt_log)` and has exactly one consumer, `prefill_job_strip`, as `bound = base + (data.len() as u64).saturating_sub(tree_back)` and `next_update = self.next_update.max(bound)`. `saturating_sub` floors the offset at zero, so `bound` is in `[base, base + len]` for **every** strip length, and `fill_window_grid`'s Opt arm has already min'd the pooled cursor to `base` (`Strategy::Opt(_) => self.next_update.min(base)`), so the assignment lands on `bound` rather than above it. A tail job whose strip is shorter than a ring therefore resolves `bound == base` and fills its whole strip from there.

The fill's extent follows from that cursor: `fill_sweep` runs `[next_update, target)` where `target` is a search position inside the block and asserts `target_idx + HASH_READ <= block_end_idx` itself, and `block_end` is inside the job's committed window. The two strip fields (`opt_strip_base = next_update`, `opt_strip_top = base + len`) feed `admit_floor` alone, a density tier, so a short strip moves the whole fill onto the dense (`STRIP_ADMIT_STRIDE`) tier and nothing reads below `base`.

Evidence: the row's geometry (`l16` reach 2^22 against a 2^22 ring, `l17-19` 2^23 against 2^23, `l20-22` 2^24-2^26 against 2^23/2^24 rings, so only `l16` changed its filled fraction) and a segmented probe on `text.raw` truncations whose last job owns 103,739 B and 262,685 B of strip, both far below the row's ring: the frames encode, pass `emitframe`'s roundtrip gate and are byte-identical at 2, 4 and 8 workers. The corpus cells reproduce the landing's own numbers on the combined tree: `text.raw` l16 mt4 **576,716 B**, l17 575,769 B, and `json.raw` l16 mt4 4,585,833 B.

Left to the next round: the dump ladder is `{1, 3, 9, 13, 17, 19}`, so row 16 — the only row whose filled fraction this landing changed — is outside `dump --all-levels`, `--workers 4` and `--stream --all-levels`, and its gates are `emitframe` and `ratio` alone. Filed as `dump-ladder-deep-rows`.

## `58ca6bcd`: the LDM fill's lane key (holed, fixed)

The landed dispatch resolved the lanes inside the gate block and released the registration at that block's closing brace:

```rust
if end - base >= PARALLEL_FILL_MIN {
    let _inflight = FillInFlight::new();
    let lanes = parallel_fill_lanes();
    if lanes > 1 { self.fill_parallel(..); return; }
}                                                    // registration drops here
self.fill_serial(win, win_base, base, end);          // the scan runs unregistered
```

A fill that resolved the serial arm therefore counted itself across the lane decision alone (tens of nanoseconds) and ran its multi-millisecond scan unregistered, and the serial arm is the one a job-start burst lands most fills on: the first joiner registers, reads 1, resolves `PARALLEL_FILL_LANES` and spawns its helpers, while every later joiner that resolves the serial arm has already released, so the next starter again reads about 1 and the burst re-opens exactly the oversubscription the key exists to hold (16 joiners at two helpers each is 48 scanners on 32 cores). The answer to the question is therefore that `FILLS_IN_FLIGHT` could under-count, and could do so on the branch the streaming steady state spends its time in.

Fixed by dispatching both arms inside the registration (`with_fill_in_flight`), and pinned from both sides: `fill_serial` and `fill_parallel` debug-assert that a fill past the gate holds a registration, so the property is stated where the scan starts rather than only at the caller, and `the_fill_registration_spans_the_scan` fails on the pre-fix shape with "the fill finished without holding its registration".

The other under-count sources the question names, checked:

- **Late registration.** The registration precedes the lane read inside the same closure, so every decision counts the fill it is deciding for, and a fill that starts concurrently is counted by every later decision (the counter is relaxed and publishes no memory; two decisions at the same instant each see the other's increment or not, which bounds the lane count by one fill's worth, and the lane count cannot move a byte).
- **A panicking fill.** `FillInFlight`'s `Drop` is the only release, and the guard is bound across the closure's body, so an unwind through `fill_serial`/`fill_parallel` restores the count. The landing's own lease form had the same property.
- **A nested pool.** The registration is per fill, not per lane: `fill_parallel`'s helper threads scan lanes and never call `fill`, so a lane is never counted as a fill.
- **A small-core box.** `parallel_fill_lanes` returns 1 before it reads the counter when `cores < 6`, so those fills take the serial arm with no registration, and the formula's `saturating_sub(1).clamp(1, PARALLEL_FILL_LANES)` keeps at least one lane for any `inflight` (an `inflight` above the core count still resolves to the serial arm). No fill is ever left without a lane.

Gates: the fix is scheduling-only, so the tables and every frame stay bit-identical; both arms are byte-compared against `fill_serial` by `gated_fill_matches_serial_whatever_the_lane_split`, the debug suite reads green, and the bulk, bulk-mt4 and stream dump ladders were re-emitted on the combined tree (below).

## `e3ea4662`: the Best rows' far repeat class at the 8 MiB knee

**Table reads and writes.** Every ring access masks by `bt_mask = bt.len() / 2 - 1`, so `2 * (v & bt_mask) + 1 <= bt.len() - 1` holds for any `bt_log`; the geometry change cannot push a raw site out of the ring, and the per-site `debug_assert!`s are geometry-free. The head table's log is not part of the change (the row's `hash_log` is untouched, 2^22 buckets).

**The ring budget still equals the admission window.** The descent prunes at `bt_low = pos - bt.len()/2` (`unsort_limit = bt_low.max(floor)`) and the fill floors at `target - max_window`, so the budget only prunes inside the reach when `bt.len()/2 < max_window`. The landing halved both, and `ring_half == max_window` holds in all three domain classes: `Far` 2^23 / 2^23, `Dense` 2^22 / 2^22, `Near` 2^12 / 2^12 (`SHRINK_REACH.trailing_zeros()`). The filled interval `[target - 2^23, target)` holds exactly 2^23 positions, one per ring slot, so two live nodes cannot alias.

**`pos & bt_mask` past 8 MiB.** The ring key is `PackedPos::ring_base(bt_mask)`, a mask over the stored u32 form, so the mapping is invariant under the position's magnitude: a window based at 12 MiB aliases exactly like one based at 4 MiB. Both writers derive the same value — `insert_dubt1` from `win_base + curr_idx`, the descent from `PackedPos::pack(pos)` — because the DUBT carries no origin (`POS_BIAS` 0); the opt tree, which does carry one and keys its ring on the absolute position, is outside this landing.

**The sentinels.** `Admit::admits` rejects the null link by its stored form (`v.0 != 0`), which is independent of the ring size, and `UNSORTED` is a slot-kind marker compared by value and never resolved as a position. The null link's phantom band — a stale slot that admits inside `max_window` below a 4 GiB boundary, `todo:dubt-null-link-phantom-band` — is a property of the 4 GiB entry domain and is neither widened nor narrowed by halving the reach.

Evidence: `bt_row_domain_geometry_pins_the_ring` reads `bt_log 23` under `chain_reach 2^23`; the combined tree's `jsonreal.raw.l13` reads 2,865,178 B bulk and 2,865,181 B stream, the landing's recorded pair; the ratio sweep reproduces its geo-mean and its controls.

## `e695da63`: the narrow-alphabet deep verdict

**The head sample.** 8 KiB from the state's own window head, with the `span > 0` guard and `sampled_distinct` as a pure function of the bytes, i.e. the rows 5-12 discipline. The narrow arm is row 9's row (`Strategy::Chain(20)`, H21, `chain_reach` 2^22, `min_match` 5) at the deep level's window, and every pure `(level, shape)` query keeps the level's row, so headers and the MT strip geometry do not move.

**The dictionary cancel.** `load_dictionary` clears `deep_effort_pending`, and the frame reset that precedes it has already set `deep_effort = Stock`, so a dictionary frame's parse keeps the level's row over its own head (dictionary content, not the frame's).

**The MT per-strip sampling.** A job's verdict resolves at its first matching entry, which is *after* `prefill_job_strip`, so the strip prefill runs the level's row (the `Opt` arm: head table cleared, cursor min'd to the strip base, no grid fill) and the parse then re-applies as `Chain`. A narrow job therefore parses its strip unindexed. That is a ratio residue rather than a correctness one: the head table is cleared per job, so no stale candidate resolves, and the chain origin advance that the chain fill arm owns is only skipped, which keeps the epoch ahead rather than behind. Measured on the corpus, skewed l16 mt4 and mt8 read 16,782,298 B and l17 mt4 16,782,236 B against the single-threaded 16,782,197 B (+101 and +39 B). The class is the landing's own `r135-deep-row-mt-strip-head`, whose next slice is the caller-pinned form.

**The pooled residue.** `deep_effort` is per-frame state: `reset` clears it before `apply_level` computes the row, `apply_level` re-arms the pending only under `Stock` (so the verdict's own re-apply cannot re-arm it), and `same_seeded_state`, `DriverSeedImage` and the `cfg_dump` record carry it. The in-process sequence `deep_effort_pooled_reuse_is_output_neutral` drives a narrow frame, a wide frame, the narrow frame and the wide frame again through one pooled slice path at level 16 and requires each frame's bytes to equal its solo run, which is the dimension a fresh-process dump or artifact replay cannot see.

## `f898ea64`: the ultra seed parse's literal reserve

**One seed site.** `run_block`'s `ZSTD_initStats_ultra` throwaway is the only seed parse (`ULTRA && !dict_prefix && lit_length_sum == 0 && block_len > PREDEF_THRESHOLD`), the file's other `run_once` call is the real block, and the reserve sits immediately before the throwaway parse, so no path reaches the seed's literal stores without it. Both the frame-start arm (the seed is the first block, reserved by `start_matching_codes` anyway) and the job-boundary arm are covered by the one statement.

**The span.** `seed_start = max(block_start - SEED_SPAN, win_base)`, `seed_end = block_start`, so the seeded literal span is at most `SEED_SPAN = MAX_BLOCK_SIZE`; the reserve is `span + 8`, the documented 8-byte store overrun of `push_seq_packed`. The block loop's `literals.clear()` keeps the capacity, so the real block's own — possibly smaller — reserve is a no-op afterwards and `reserve` only ever grows.

**The stream path.** A streamed job's seed is its adopted strip, so a strip shorter than `SEED_SPAN` reserves exactly its own length + 8 and a longer one reserves `SEED_SPAN + 8`; a `SEED_SPAN`-sized tail is covered by construction. Evidence: `ultra_seed_parse_reserves_its_literal_span`, the pitfall's own repro geometry on the combined tree (`emitframe bench/corpus/json.raw --level 19 --workers 8`, four 8 MiB jobs and a 91-byte tail) encoding and roundtripping clean, and the paranoid suite, which is release codegen with the `common/overrun.rs` checkpoint armed.

## Combined-tree gates

Each landing was gated alone; these are the same gates on the combination, run in one lane with `CARGO_BUILD_JOBS=4`, suites at `--test-threads 1`, dumps at `--parallel 2`.

| gate | result |
|---|---|
| `ratio` (120 cells) | geo-mean **+4.03%** against libzstd 1.6.0, worst cell `text.opt.bulk-st` -0.68%, wall 179 s; the landings' chain reads +4.01% to +4.03% with skewed +2.85% |
| `dump --all-levels` (42) | emitted and roundtrip-gated; the named cells reproduce the landings' bytes exactly |
| `dump --all-levels --workers 4` (42) | same, `text.raw.l17` 575,807 B and `skewed.raw.l17`/`.l19` 16,782,236 B |
| `dump --stream --all-levels` (168) | emitted and roundtrip-gated; `jsonreal.raw.stream.l13` 2,865,181 B |
| `parity --cases 2000` | 0 hard divergences, 37 oneshot-asymmetry, 16 block-cap (`PARITY OK`) |
| `mtcheck bench/corpus` | `ALL OK` (32 files, 96 cells) |
| `mtcheck bench/big` | `ALL OK` |
| `tierdiff` | green on the default cell set |
| `corrupt` | `text.zst1` 64/64, `json.zst19` 64/64 and `skewed.zst19` 32/32 rounds clean, 0 panics |
| `cargo test --workspace --exclude zstdx-gungraun` | 623 lib + 2 + 14 + 15 + 52 + 4 + 49 + 14 + 5 + 8 + 11 + 58 + 25 passed, 0 failed |
| `cargo test -p zstdx --no-default-features` | 331 passed, 0 failed |
| `cargo test --release -p zstdx` | 607 passed, 0 failed |
| `cargo test --profile paranoid -p zstdx` | 612 passed, 0 failed |
| `smoke.sh encode 120 8` | exits 0, no new artifacts (this worktree carries no seed corpus, so the artifacts were the seeds) |
| `smoke.sh encode_stream 60 8` | exits 0, no new artifacts |
| `cargo clippy --workspace --exclude zstdx-gungraun --all-targets` and the no-default-features twin | clean; the landed `ultra_seed_parse_reserves_its_literal_span` tripped `reserve_after_initialization` with a `Vec::new()` + `reserve`, fixed here |

The dll100 w3/w6 decode failure is the known separate defect another lane reported on the base build; `mtcheck`'s grid is 2/4/8/16, so the gate routes around it.

## Residuals

1. `dump-ladder-deep-rows`: the ladder omits levels 16, 18 and 20-22, so three of the round's rows are outside every dump gate.
2. `r135-deep-row-mt-strip-head`: a narrow MT job parses its strip unindexed (+39 to +101 B on `skewed`), filed by the landing, not fixed here.
3. `mt-strip-fill-bound-per-frame`: the one-ring fill bound is static, so `json` pays 14 percent wall for the ring `text` needs; the reopen condition is a per-frame head statistic.
4. The deep landing's census quotes `skewed` row 9 at 16,782,193 B, while this tree reads 16,782,197 B for the same cell through both `dump` and `emitframe`, so the record's absolute is 4 B off. Harmless to the verdict, but the census table should be re-read against the checked-out corpus before it is quoted again.
