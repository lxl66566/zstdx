# R132 review: the round's engine landings against the invariants

Scope: the five engine landings since `3467e134` read against `zstdx-encoder-invariants` and the poison-wall protocol — the Balanced row's cold-start head cut (`fdfa959d`, `encoding/match_generator/params.rs`), the shared row strip's adopter phases moved ahead of the build wait (`2a824c43`, `encoding/frame_compressor.rs`, `encoding/match_generator/mod.rs`, `encoding/mt.rs`), the dictionary ST frame's staged checksum (`23e7a589`, `encoding/checksum.rs`, `encoding/frame_compressor.rs`), the tree descent resolved in the entry domain (`ffcf583a`, `encoding/dubt.rs`) and the first lane's page-sized release and DUBT null-link admission (`5add13e9`, `stream/encoder_mt.rs`, `encoding/dubt.rs`). The round was byte-gated and suite-green as landed; this pass asks whether each landing kept the contract it touches and names the input class that would break each new proof. The fixes are one debug assertion restored at the site whose proof it states, two subtraction proofs, one poison-broadcast completion, one page-size reuse in the hugepage advice, and the record corrections those landings left behind.

## Contract audit

| contract | location | verdict |
|---|---|---|
| same-domain cursor differences go through `IdxRange` or carry a one-line proof | `dubt.rs:597` `unsort_limit - win_base`, `dubt.rs:641` `idx - cidx` | violated in form, fixed: the entry-domain rewrite left both naked with their proofs in the caller's construction. Each now carries the one-line proof at the site (finding 1) |
| distance resolves exclude dist 0 through the wrapping-sub form | `dubt.rs:187` `Admit::admits` | honored, mechanism moved: `v.0 != 0 && v - lo < span_m1` accepts exactly the modular distances `[1, span_d - 1]`, and the read position itself (d == 0) lands on `span_m1`. `null_link_is_dead_at_the_4_gib_boundary` pins both ends |
| the distance subtraction wraps instead of overflowing | `dubt.rs:176` `Admit::new`, `dubt.rs:187` | honored: both use `wrapping_sub`; `span_d.saturating_sub(1)` makes span 0 admit nothing (that cell is unreachable, `find_best` runs at `idx >= 1`, and the entry-domain form is the stricter one there) |
| the u32 slot compare stays exact | `dubt.rs:316` `curr_low`, `dubt.rs:537` `pos_low`, `dubt.rs:151` `index` | honored, verified: `curr_low` is `(win_base + curr_idx) mod 2^32`, the same packed form the old `pack(curr).slot()` produced, and an admitted value resolves to the window index `idx - d` in `[1, idx - 1]` because every span is `min(idx, max_window)`. It breaks on `POS_BIAS != 0` or a window at or above 4 GiB; neither is reachable (the armed strips are 16 MiB or less) |
| the 4 GiB boundary keeps the null link dead | `dubt.rs:156` `Admit` doc | honored: the sentinel is rejected by its stored form at every boundary scale, and the phantom class (a stale entry from an earlier period whose low bits land in the window) is unchanged, because both forms resolve in the entry domain |
| `insert_max` is inclusive and a fill stops at `len - HASH_READ` | `dubt.rs:286` `fill_to_inner` | unchanged by the round: the `.max(self.win_base)` guard is the subtraction's proof, and `fill_range` still spans the same `[idx, target)` |
| `tables`/`row_heads` move only through their single entry | `mod.rs:2506` `adopt_row_strip_shared` | honored: the row twin writes the pair in one function, and the pre-wait half reads neither |
| job views anchor at `strip_lo` | `frame_compressor.rs:1137` | honored: both halves derive `ldm_base = job.start - ldm_span` and read `&src[ldm_base..job.start]`, the same anchor the pre-split adoption used. The phase order changed, the view did not |
| the post and gate boundary clamps stay shared | `mt.rs:497` `job_overlap`, `frame_compressor.rs:1102` `strip` | honored, untouched: the Shared arm keeps its own `ldm_span` (the stock 4 MiB strip) while the job's window stays the widened 16 MiB reach, exactly as R125 measured it |
| a poison publish reaches every waiter class | `mt.rs:573` `broadcast_poison`, `frame_compressor.rs:1018` `wait` | violated, fixed: the gate re-checks the poison between waits and was not notified (finding 2) |
| the shared strip's gate has one writer | `mt.rs:818` `*gate.lock() = Some(shared)` | honored: the caller's build is the only store; every adopter only reads through `wait` (an `Arc` clone under the same guard) |
| a consumer of posted spans owns their validity until finish | `checksum.rs:187` `new_staged` | violated (the landing's bug), fixed as landed: the dictionary ST entry stages through the matcher's owned window, which grows and compacts, so it hashes inline now; the slice paths keep the offload because their spans are the caller's immutable source |
| the staged backend cannot pick the offload | `frame_compressor.rs:793` | honored, pinned: `staged_checksum_backend_stays_inline` asserts the selection and `dict_frame_checksum_covers_the_staged_blocks` roundtrips a 640 KiB payload over the 128 KiB window |
| a new search exit restates insert + `next_update` | `dubt.rs:515` rep early exit | honored, untouched: the rewrite moved the bounds and left the exit arm alone |
| `debug_assert` placement: the proof must not live only in the caller | `dubt.rs:312` `insert_dubt1` | violated, fixed: the rewrite deleted `debug_assert!(curr > unsort_limit)` with the distance form and left the index-domain bound to the caller (finding 1) |
| page alignment is the kernel's page size | `encoder_mt.rs:4629` `rounded_span`, `:4612` `page_size` | honored and pinned by `release_spans_round_inward_to_the_page_size`; the advice twin (`:4584`) still rounded with 4 KiB (finding 3) |

## Findings

### 1. Low — the entry-domain descent dropped its window bound (fixed)

`insert_dubt1` carried `debug_assert!(curr > unsort_limit)`, the only statement of the chain's floor. The `ffcf583a` rewrite replaced the node position and the prune bound with window indices and deleted it, so the property that makes `cidx <= unsort_idx` a live prune (`unsort_idx` is a window index below the node) now lives nowhere. The rewrite is equivalent at today's call sites — `find_best` runs at `idx >= 1`, every span is `min(idx, max_window)`, and the chain walk admitted only nodes above `unsort_limit` — but a future call passing an absolute position, a distance, or a `floor` above `win_base` would silently stop nulling the trailing links (or null them early). Pruning decides the tree's link structure, so later descents see a different walk and the frame bytes move with no error. The input class is therefore a future edit; no current input reaches it, and the arithmetic ceiling is a window at or above 4 GiB, which the stored 32-bit form cannot name.

The assert is back on the argument, and the two naked differences carry their proofs: `unsort_limit >= floor >= win_base` (`cand_floor` ends in `.max(self.win_base)`) for the prune index, and the admission window ending at `pos - 1` for `cidx < idx`, so `idx - cidx` is a distance and fits the entry domain.

### 2. Low — the poison publish skipped the shared strip gate (fixed)

`broadcast_poison` enumerates every waiter class that re-checks the poison — the slots, the feed gate, the prefix shares — and the R132 landing promoted the shared row strip's publish to a first-class waiter (`SharedRowStripGate::wait`, which polls the poison between waits) without adding it to the broadcast. The `Monitor` contract is explicit: a publisher changing other state must wake every monitor whose waiters re-check it, or a waiter that checks between notifications sleeps through the change. Input class: a worker that panics (any debug wall, an allocation failure) while another job is parked in the wait. Today the parked job still wakes on the caller's own `gate.notify_all()` publish, which masks the gap; a calling-thread build that panics publishes nothing, and the pool then deadlocks in the scope join where the ordered assembly should drain and resume the panic. The broadcast now notifies the gate.

### 3. Low — the hugepage advice stayed page-size blind (fixed; `hugepage-advice-page-size` closed)

The first landing resolved the kernel page size for the retired generation's release; `advise_hugepages` kept `& !0xfff`. Input class: a 16 or 64 KiB page kernel, where `madvise(MADV_HUGEPAGE)` rejects the unaligned range with `EINVAL`. The advice is advisory, so nothing failed: the accumulate buffer kept paying one 4 KiB fault per page and the THP row's cut would not reproduce there. It now takes the same `page_size()`/`rounded_span` pair, which rounds the low end up and the high end down.

### 4. Low — the RowHead landing's records still described the cold-start head as running (fixed)

`BALANCED_ROW_HEAD_COLD_START = false` keeps the code but not the parse, and three records still claimed the band runs it: the level-9 ladder comment ("the twin keeps this row's window, LDM far domain and cold-start head"), `balanced_store_verdict_separates_head_classes` ("a text-class head takes the row twin plus the DUBT cold head") and `balanced_row_diet_separates_head_classes` ("keeps the stock budget behind its cold-start head"). No input class: a reader re-derives the wrong parse and the next lane keys a policy test on a head that does not run. The `POS_BIAS` note had the same drift in the other direction — it named two sites the bias would have to move, and the entry-domain admission makes the read position the third — and the null-link pitfall still named the deleted `PackedPos::admit`.

## Verified without action

- **The pre-wait split is table-independent.** `prefill_row_strip_shared` runs the LDM `restart`/`fill`, `strip_is_uniform` and `seed_gate_probe`; the last touches only `self.probe`, and `block_size()` is `min(MAX_BLOCK_SIZE, params.window)`. The resets it moved out (`dubt_head`, `bt_step`, `dict_prefix`) are read only by the parse dispatch, which starts after both halves. `shared_row_strip_bulk_mt_is_pooled_deterministic` pins the bytes across pooled repeats.
- **The adopter's view is the pre-split adoption's.** Both halves compute `ldm_base` from the same `ldm_span` payload and pass the same `&src[ldm_base..job.start]`; the caller's union build still anchors at 0 and the replay at `strip_base`. The job whose `start < ldm_span` clamps to 0 on both sides, exactly as before.
- **`Admit` is the old distance test.** With `m = span_d - 1`, `admits(v)` is `v != 0 && (m - d) mod 2^32 < m`, i.e. the modular distance `d` in `[1, m]`; the old form was `d != 0 && d.wrapping_sub(1) < span_d - 1`. Both admit the same stored values; `index` then lands in `[1, idx - 1]`, in the window and wrap-free. The classes that would break it are a nonzero `POS_BIAS`, `idx == 0` (span 0, where the old form admitted every d > 0 — unreachable), and a window at or above 4 GiB.
- **The release still cannot cross a reader.** `rounded_span` rounds inward to the resolved page size, `uncovered_spans` clamps both ends into the generation, and the `madvise` return is asserted at the platform layer; `huge_single_write_bounds_reserve` drives a real lapping stream over it.
- **The gate's single writer.** The caller's build is the only store; the adopters only clone the published `Arc` under the same guard, and the poison is the gate's only other observable.
- **The checksum fix covers exactly the staged class.** `compress_dict_span_blocks` is the one loop that copies a block into the matcher's owned window; its two callers are the dictionary ST slice (`compress_with_state_dictionary`, checksum) and the MT dictionary job zero (checksum off). The plain slice paths adopt the caller's source, so their posted spans stay immutable.
- **The RowHead landing's byte delta is on record.** Three of the 42 bulk frames, six of the 168 stream frames and the same three mt4 frames move by design (`docs/src/dev/perf/matchers.md`); the gate below is against `ffcf583a`, which includes the cut, so this pass adds no byte movement.

## Gates

The fixes are one debug-only assertion, two comments, a poison wakeup, a page-size reuse in an advisory syscall and record edits; no encoder byte changes. The byte gates are still run against the pre-edit binary built from `ffcf583a`:

- `dump --all-levels` over 42 frames, `dump --all-levels --workers 4` over 42 and `dump --stream --all-levels` over 168, `diff -r` empty against the baseline dumped from the pre-edit binary (42/42, 42/42, 168/168).
- `cargo test -p zstdx` with every wall armed, `603` lib passed, plus the workspace's 2 + 14 + 25 auxiliary tests.
- The paranoid profile was not re-run in this lane: no release-code path changed beyond the advisory `madvise` and one condvar notify, the debug suite passed on the edited tree, and the five landings' own paranoid runs are recorded (601, 599, 599, 617 in their records).
- `cargo fmt`.

## Residuals and todos

- `mt-build-panic-park` (closed by `run_caller_builds`): the calling thread's shared prefix and row-strip builds parked no poison, so a panic in `fill_row_strip_shared_build` (or `build_prefix_snapshot`) unwound the scope while the adopters waited on a publish that would never come and the pool deadlocked in the join where the panic should resume. Pre-existing in the R125 shared strip and the prefix fill, and the R132 split moved more workers into the wait. The calling-thread builds now run inside one `catch_unwind` entry that parks the payload in the pool's poison slot, broadcasts to every waiter class and lets the ordered assembly drain before the scope end resumes the unwind; the entry's closure holds both prefix plans and the row-strip build, so a new build site cannot sit beside it. Pin: `caller_build_panic_surfaces_and_pool_recovers`. The byte gates are unchanged, and the mechanism is recorded under the poison wake discipline in [the streaming pitfalls](../pitfalls/encoding/streaming.md).
- `mt-shared-strip-cost` stays open: the pre-wait split closed the adopters' serial chain, and the build's own serialization is the residue no byte-identical form removes.

## Commits

- the review and the four fixes ride one `fix(encode)` commit on `r132-review`.
