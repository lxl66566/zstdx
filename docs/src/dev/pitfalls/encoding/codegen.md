# Guard and codegen follow-ups
## Sentinels through contracted helpers


Btlazy's depth-0 rep probe priced the incumbent `best` even when the tree search returned nothing. `lazy_value`'s `debug_assert!(len >= MIN_MATCH)` fired on the `{off: 0, len: 0}` sentinel and broke `full_ladder_roundtrip` in debug. Release passed because `s*0/4 - lazy_price(0) == 0` is accidentally the correct no-candidate baseline. State the sentinel at the call site, with `incumbent = 0` when `best.len == 0`, instead of relying on len-0 arithmetic degenerating to the right value.
## Keep the btlazy2 rep off-base


Collapsing the longest-rep candidate to `off_base 1` emits the wrong offset when the winner is rep1 or rep2. The roundtrip fails only on rep-dense data far into the stream, about 4 MiB on json. Off-base 1, 2 and 3 each name a different decoder action at ll==0 (swap, rep2, rep3) and a different plain repcode at ll > 0.
## opt.rs port traps


A debug `eprintln!` under `#[cfg(feature="std")]` compiles into default-feature release builds and once flooded stderr. `ZSTD_count` returns a pointer difference, so continuing a count must replace the value, never accumulate it. Rep history is updated once per series by the path walk; emitter-side per-sequence updates are the decoder-equivalent semantics, so pick one because duplicate updates always blow up. The insert-into-tree counting cap belongs in the DP window of 4096 slots, or regions skipped by the parser get re-counted from stale heads, as when text moved from 45 to 313 MiB/s.
## Gain gate meaning


C's +7 is the margin for whether a later candidate replaces the held match, not a store gate. Putting it on the store decision is stricter than C and deliberate because our tables are denser, at the cost of falsely killing short-distance matches in text.
## Wrap-dependent fused checks


The DUBT diet's fused checks `cand - (floor + 1) >= span` rely on unsigned wrap to resolve a below-floor candidate to huge. The same wrap trips debug overflow checks; 16 tests were red for a commit while release gates stayed green. Spell wrap-by-design arithmetic with `wrapping_sub` even when release semantics are intended. A red debug suite on a landing branch is a gate failure.
## Cost table -1 markers


`ZSTD_crossEntropyCost` maps `norm == -1`, the low-probability NCount wire form, to probability 1 before the `kInverseProbabilityLog256` lookup. The port read raw i32, so `(u32::MAX << shift)` indexed 4 GiB past the 256-entry table. Reachable only through the exact-cost arm for DictEntropy frames, where a literal run of 2051 bytes or more hits the LL default distribution's -1 tail at codes 32 to 35. One rebuilt-fixture holdout file carried it, while the earlier fixture had that file in train so the roundtrip gate never compressed it. A dictionary-frame-only panic at a table index is a wire-form artifact, not memory unsafety.
## Gate dict-cursor updates


The catch-up insert cursor initializes to `u64::MAX` on no-dict frames but advanced `next_ins = pos + 1` after every probe unconditionally. One probe in, the cursor went live, `pos > next_ins` fired on no-dict frames, and json and skewed l9 bytes changed. The full-ladder dump caught it; dictionary-fixture sweeps cannot see the leak. Per-frame feature state that decides fills belongs in the guard itself.
## Full-width mask shifts


The row search's head rotation masked its rotated candidate mask with `(1u64 << entries) - 1`, correct for the 16-entry rows it shipped with. At rowLog 6, `entries` is 64 and the shift equals the register width: debug panics; release x86 masks the count to 6 bits, shifts by 0, collapses the mask to 0 and returns no match. Every test passed at rowLog 4. The full-row arm now uses `rotate_right`, which is total for any count. `(1 << N) - 1` and `x << N` are total only for N below the type width, so a const-generic width needs its full-width arm explicit, and every new width instantiation needs a debug-mode roundtrip at that width.

An array length also cannot key off a const generic through arithmetic: `[0u32; 1 << ROW_LOG]` wants `generic_const_exprs`, and a `const` item cannot see outer generics. Materialize shipped widths through compile-time dispatch onto `row_search_cap::<ROW_LOG, 16/32/64, _>`, which preserves the pre-existing width's stack layout.
## Live window length is not source size


The small-frame tree-hash screen keyed on `win.len() <= 128 KiB`, but the window slice is ring or buffer capped near one block, so it held on every block of every large text frame. It switched the DUBT tree to 4-byte hashing frame-wide, costing 32 MiB text 30% at the Best tier, and only the 120-cell sweep caught it while small-payload gates stayed green. Size-keyed policy must read the declared input shape through `params.small_src`, never the accumulated window. The dual bug: row replacement through `return adjust_params(btlazy(...))` resets constructor-defaulted flags, so `small_src` came back false and disarmed the same screen, costing 115 B on text-16K l9 with all gates green. The symptom class is per-cell ratio drift with no test failure; only the sweep's byte accounting catches it.
## Screens are O(samples)


At fastest, a 1 KiB to 128 KiB call is 6 to 40 µs and one extra window pass costs 20% to 50% of it, measured 47% slower on skewed-16K. A `[u64; 4]` bitmap indexed as `bitmap[b >> 6] |= ...` compiles to a store-forwarding chain at about 2.8 cycles per sample; keeping the four words in registers through a `match` fixes it. A runtime-variable bar in the scan's hot loop (`ml >= min_ml`, `miss >> shift`) costs 22% wall, while an instantiation constant folds away.

Frame-parser section-diff map: literal size formats `00`, `01`, `10`, `11` mean 10-bit one-stream, 10-bit four-stream, 14-bit and 18-bit. `read_ncount`'s `nbBits` and `threshold` shrink with `remaining`, and the reader prefetches, so each table needs a fresh reader before its walk. The NCount header's accuracy field stores `log - 5`.
## Hot loop body shape


Restructuring `rep1_chain`'s tail into clamp-first form cost balanced json +1.39% Ir while the restructured body is never executed by the bench. A semantically identical revert measured +3.0%; the landed post-emit `pos.min(block_end)` clamp recovered to +0.44%, all register-allocation placement around the once-per-parse accessor chain. Semantic gates such as dumps and tests are blind to this; only gungraun Ir sees it. When hardening edits share a file with a hot loop, keep the loop's instruction shape and attach the guard before or after the loop. Bisect with gungraun per hunk, because placement effects do not compose linearly.
## Clamp search domains to the final window


The tree rows' domain was `chain_reach`, the ring's reach, not `window`. A forced `window_log` on an unpledged stream updated `p.window` while `adjust_params`' unknown-length early return left `chain_reach` at stock `1<<22` or `1<<23`, so rows 9, 13-15 and 16-19 emitted offsets past the declared window. Libzstd rejects those; at w16 its ring silently decodes wrong bytes, gated only by the checksum. C's legality invariant is `ZSTD_getLowestMatchIndex` at the final windowLog in every search loop, while `adjustCParams` log clamps run only under a known srcSize because they are memory clamps. The zstdx mirror is the unconditional `clamp_geometry_to_window`: chain, row and bt at most wlog; hash and dfast short at most wlog+1; the bt ring's two-link-slot layout makes `bt_log` exactly C's cycleLog, with the length-gated downsize separate.

Repro shapes for beyond-window redundancy need no near twins; `farfrags` and `twinhalves` in `encode_edges` cover them, while near-periodic shapes never catch the class. Audit is in [winsem](../../review/winsem.md).
## Hoist every cursor of a moved field


C derives `nextToUpdate3 = ms->nextToUpdate` at block entry. The eager dictionary seed moves `next_update` to `keep - OPT_NUM` without moving hash3's coverage, so the first block inherits a hash3 fill hole over `[0, keep-OPT_NUM)` where lazy fills contiguously from 0. Probed unreachable on the current ladder: every hash3 user row from 18 to 22 has `mls == 3`, and the 22-bit main tree re-finds any candidate the 17-bit slot would offer. Cached-versus-fresh output is byte-identical on ordinary and adversarial rep-suppressed fixtures. The property belongs to the ladder, not the code.

A seed-time hoist that other cursors derive from owes a fill or a reachability proof for every derived cursor. Cite what makes the gap unreachable, here mls shadowing, rather than a byte-exact argument over audited tables.
