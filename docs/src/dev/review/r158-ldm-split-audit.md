# R158 LDM split audit: the shared per-frame split cache

Scope: commit `76cbd500` on `r158-y` (the cherry-pick of `5d634ca6` onto `675a4a90`), covering `crates/zstdx/src/encoding/ldm.rs`, `crates/zstdx/src/encoding/match_generator/mod.rs` and `crates/zstdx/src/stream/encoder_mt.rs`. The audit checked the cached strip fill against the stock fill, the claim and publication protocol, the arming gate and the view coordinate wiring. No production defect was found. The commit carrying this record adds adversarial differential tests for the chunk edges, the full-width bucket mask, large frame offsets, concurrent views, an aborted claim, pooled driver reuse and the arming predicate.

## Verdicts

- `fill_cached` split set and table state: clean. The gear trigger reads the top six bits of the 64-byte rolling state (`GEAR_STOP_MASK`), and the `floor + 64` gate leaves the first legal split at the scan start. A chunk builder starts from rolling zero at the chunk boundary, so its first possible trigger is offset `0` after 64 fed bytes, where the initial state has shifted out completely; every later split sees the same 64-byte window as the continuous stock scan. The split set of a chunk is therefore `[cstart, cstart + CHUNK)`, with the last legal split at `end - 64`, and a split offset never exceeds `CHUNK - 1`, so the packed 16-bit offset cannot wrap. The fingerprint is position-pure (`split_fp`) and both fill paths share the same AVX-512 and scalar dispatch.

  Insert order, table entries and the residual fill scalars match the stock fill. Pass two walks the chunks in ascending order, filters cached entries by the view's absolute split range (`split_hi = abs_base + end - 63`), and pushes them through a 32-entry ring that preserves insertion order into `insert_masked`. The unaligned first chunk, a trailing chunk whose 63-byte lookahead leaves the view, chunks past the length hint's chunk count and chunks past `MAX_CHUNKS` all take `scan_split_range`, which produces the same splits clipped to the exact view range. The final `rolling` is `gear_entry(win, 0, end)`, which equals the stock state after at least 64 fed bytes; `fed` is `end`; `arm` keeps the `restart(0)` value `0` as in stock. `pack_split` stores the low 16 fingerprint bits and the high 32 checksum bits; every current `LdmState` has `hash_log <= 20` and therefore `hash_mask <= 0xffff`, and the `hash_mask > 0xffff` fallback is correct though unreachable under the current clamp. The chunk index and absolute base math stay in `u64`, while packed offsets stay local to the 64 KiB chunk, so absolute offsets past 2^24 and past the 512 MiB cap incur no truncation.

- Cache lifetime and invalidation: clean. `MtEncoderCore` belongs to one frame (`write::Encoder`, `read::Encoder`, `read::OwnedEncoder`, `raw::Encoder` and the FFI `StreamState` all construct a fresh core per frame). The `Arc<LdmSplitCache>` is created lazily on the core's first eligible post and shared by that frame's eligible jobs. In `run_claimed_job`'s cold arm the driver installs the cache and `view_base` immediately before `run_job_with` and clears both immediately after; a worker panic drops the state (`serve_queue` sets `*state = None`), and a pooled state therefore returns with no cache. The inline job path and every builder path never install a cache. The added `cached_strip_prefill_matches_stock_and_clears` test pins base-zero use, the non-zero-base stock path, and the pooled driver's post-clear reuse against an identical uncleared driver sequence.

- Arming and coordinates: clean. `ldm_splits_subject` requires unpledged, dictionary-free, non-disabled LDM, `LdmArming::Job`, row storage, `strip_span() >= 32 MiB`, no chain and no feed; `post_job` adds `JobSpfStream::None` before attaching the cache. `resolve_far_class`, `resolve_deep_ldm`, `resolve_opt_feed` and `frame_bal_head` run before this check, so the verdict fields are resolved for the frame. A `JobSpfStream::None` row job's `prefill_job_strip` computes `strip = first - overlap = 0`, passes `win_base = 0` and a cache `abs_base` equal to `view_base = strip_lo`; its data slice begins at that absolute frame offset, and driver LDM positions stay view-relative. The cached path maps absolute chunk entries back to `cstart + off - abs_base`, and the `base == 0` guard keeps every other prefill on the stock fill. The added predicate test toggles the strip edge, storage, arming, mode, pledge, dictionary, feed and chain fields, and pins the repeated `Arc` identity.

- Thread safety and hardening: clean. A chunk moves `EMPTY -> BUILDING` through one compare-exchange; `publish` writes the boxed slice before the Release `READY` store; readers load `READY` with Acquire and the slice is immutable afterwards. A `SplitClaim` drop resets an abandoned claim to `EMPTY` and notifies the condition variable; `wait_ready` rechecks under the mutex, so publish, abort and waiter interleavings leave no lost wake. Scope-lane panics unwind through the parent's claim vector, resetting every uncommitted chunk. The cache allocates exact-length boxed slices and a fixed chunk array; no retained allocation has writeable spare capacity, so no poison wall is owed. The existing `cached_fill_matches_stock_fill` covers the 10-bit bucket mask, aligned and unaligned bases, trailing chunks, shared reuse and the short chunk cap; the new tests extend the coverage to the exact `CHUNK + 63` buildable edge, the `CHUNK + 62` short edge, the full 16-bit bucket mask, high virtual offsets, concurrent view races, claim abort and rebuild, and pooled state reuse.

## Tests added

- `cached_fill_matches_stock_fill_edges_and_large_offsets` (`encoding/ldm.rs`): chunk-boundary straddles, `CHUNK + 62/63/64` edges, pooled state reuse across fills, the full 16-bit bucket mask, aligned high-base chunk builds and reuse, virtual bases past the cache cap, and a hint extents smaller than the view.
- `cached_fill_parallel_views_match_stock` (`encoding/ldm.rs`): eight concurrent jobs over one cache with overlapping aligned and unaligned views.
- `split_claim_abort_wakes_waiters` (`encoding/ldm.rs`): abandoned claim wakes a waiter and rebuilds cleanly, and a committed claim leaves its publication standing.
- `cached_strip_prefill_matches_stock_and_clears` (`encoding/match_generator/tests.rs`): driver-installed cache matches stock tables and LDM state at base zero, stays out of a non-zero-base fill, and leaves a pooled driver equal to an un-cached sequence after its reset.
- `ldm_split_cache_arms_only_for_open_far_alive_row_jobs` (`stream/encoder_mt.rs`): every arming and exclusion condition and the shared cache pointer across posts.

## Gates

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | exit 0 |
| targeted new tests | 5 passed |
| `cargo nextest run -j 4 -p zstdx` (debug) | 761 passed, 1 skipped, 131.178 s |
| `cargo nextest run -j 4 -p zstdx --cargo-profile paranoid` | 761 passed, 1 skipped, 52.102 s |
| `cargo check -j 4 -p zstdx --no-default-features` | exit 0, seven pre-existing warnings |
| `cargo clippy -j 4 -p zstdx --all-targets` | exit 0, pre-existing warnings plus four style warnings in the landing's `ldm.rs` |
| `cargo build --release -j 4 -p zstdx-bench` | exit 0, one pre-existing `decoding/mt.rs` warning |
| `emitframe --stream` open read cells against lane S's base binary | six cells byte-equal: dll100 l9 w8 19,596,407 B, w16 19,598,380 B, dll32 l9 w8 4,228,590 B, dll100 l1 w16 24,075,868 B, dll400 l9 w16 72,058,364 B, w8 72,048,729 B |
| `dump --all-levels --parallel 2` base vs candidate | 98/98 frames, `diff -r` empty |
| `dump --stream --all-levels --workers 4 --parallel 2` base vs candidate | 392/392 frames, `diff -r` empty |
| `mtcheck bench/corpus` | ALL OK |
| `mtcheck bench/big` | ALL OK |

Artifacts and logs are under `/root/programs/fork/zstdx-targets/r158-y/`. The fuzz smoke was not rerun because no pooled-state production code changed in this commit; the landing's pooled surfaces were covered by lane S and the debug and paranoid suites here.

## Residual notes

- The trailing chunk of a strip and every chunk past the 512 MiB cache cap stay on the per-chunk stock scan. The cap follows the length hint when one is present, so an under-hinted stream loses cache coverage past the hint without changing bytes.
- The cache is frame-scoped by construction: a second frame constructs a new core and cache. There is no cross-frame reuse or invalidation path to audit.
- `publish` and `abort_claim` notify the condition variable under the ready mutex on every chunk. This is correct; batching notifications is a possible future cost cut.
- The ready mutex and condition variable use `unwrap` on their poisoning results. No panic point exists under the guard today; a future fallible call under the guard would need the publication state separated from the claim reset path.
- Four clippy style warnings remain in the landing's `ldm.rs`: two `semicolon_if_nothing_returned` and two `useless_conversion` on the `u64::from(v & 0xffff)` filters. They were left untouched to keep the audited production code byte-identical to the landing.
