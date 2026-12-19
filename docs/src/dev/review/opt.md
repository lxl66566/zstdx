# Optimal parser review

First dedicated audit of the btopt and btultra port in `opt.rs`, answering how its economics, search and tree agree with libzstd's `zstd_opt.c`, which fidelity defect was fixed, and which deviations are deliberate. Earlier reviews covered the entropy cores, emit chain and structural invariants; this covers the parse engine and ratio flagship. The audit compared two halves against C reference v1.6.0 at `/root/programs/fork/zstd`. Economics covered weights, rescale, update and price functions, DP price stewardship and ultra seeding stats. Search and tree covered count kernels, the Finder, hash3, `LdmCursor`, cursor and fill mechanics, the driver bridge and ladder geometry. One fidelity defect was fixed. Everything else is a verified deviation map: constants, BASE tables, weight/price/update formulas, DP bookkeeping and per-block table contracts are field-for-field equal to C.

## The fix

The ULTRA match-plus-one-literal recheck in `run_once` used `pos + cur + 1 < block_end`. C gates btultra on `ip + cur < iend` at `zstd_opt.c:1225`, so the guard was one byte stricter: a DP position whose single priced literal was the block's last byte never considered match-plus-one-literal. The guard now matches C, for ultra rows only.

Output moves only at that boundary: 5 dump cells, all json l19, move by +1 B on bulk, stream and stream-pledged, and +60 B on stream-mt4 and pledged. MT job-boundary seed parses amplify it into seeded stats. Revert-against-fix ratio A/B under the bench lock moves 4 json.ultra cells by at most +0.0013%, leaves 116 cells byte-identical and the geo-mean unchanged at +8.69%. json.ultra stays ahead of libzstd. Changed frames roundtrip through the system zstd CLI md5-identical to pre-fix decodes. Debug, release, no-default-features and cli suites are green. Paranoid and Ir A/B were skipped with cause: one comparison operand, no structure or instruction count change. Fuzz smoke QUICK, 120 s across 16 workers, is clean.

## Verified equal to C

- Constants and BASE tables are byte-equal: BITCOST_MULTIPLIER 256, OPT_NUM 4096, OPT_SIZE = OPT_NUM+3, LL/ML/OF table sizes 36/53/32, baseLLfreqs/baseOFCfreqs sums 40/53. `bit_weight`, `frac_weight` and `weight<ULTRA>` match `ZSTD_bitWeight`, `ZSTD_fracWeight` and `ZSTD_WEIGHT`. `new_rep` matches `ZSTD_updateRep` including the repCode==3 pseudo-slot, pinned by a unit test.
- `rescale_freqs` matches `ZSTD_rescaleFreqs` for every path: first-block histogram branch, downscale shifts and the scale-down factor-at-most-1 early return. `compressedLiterals`' absence is equivalent because C's flag defaults to true and no literal-compression toggle reaches opt. `set_base_prices` matches `ZSTD_setBasePrices` at C's cadence, on rescale and after every emitted series.
- `update_stats` matches `ZSTD_updateStats`. `lit_price`, `lit_length_price` and `match_price` match `ZSTD_rawLiteralsCost`, `ZSTD_litLengthPrice` and `ZSTD_getMatchPrice`, including offCode extra bits, the offCode 20-or-more opt-level handicap, ML extra bits, the +BITCOST/5 match surcharge and litPriceMax clamp. Prices come from flat per-symbol mirrors maintained with the frequencies (see [price-table mirrors in matchers](../perf/matchers.md)); mirrors equal the scalar C form entry for entry under C's u32 wrapping, pinned by `price_mirrors_match_scalar_formulas` across rescales, sequences and both instantiations. `ll_inc_price` matches `LL_INCPRICE` with i64 intermediates. The price model's LL and ML code ladders and extra bits match `seq_codes` byte for byte.
- DP stewardship in `run_once` is field-for-field equal to `ZSTD_compressBlock_opt_generic`: opt[0] init, min_match skip-position init, first-match coverage, literal-fix block, rep rewrite at litlen 0, ilimit continue, 3-way jump, downward mlen scan with store rule and !ULTRA early break, MAX_PRICE gap fill, `_shortestPath` reverse walk, and per-series stats and base-price refresh.
- Count kernels cap every read at `block_end`; there is no extDict surface because the window is one contiguous borrowed slice. `LdmCursor` matches `ZSTD_optLdm_maybeAddMatch` and `getNextMatchAndUpdateSeqStore`. Every `get_all_matches` exit leaves C's next_update and table postcondition.
- The u32 pack and epoch discipline holds. Live entries rebuild under wrap. Cross-frame stale entries and dist-0 self-compares die on the `cand < pos` resolve. `reset`'s origin advance kills every prior-frame entry. The cumulative-origin phantom above 4 GiB is the documented accepted class. Repcode wrap arithmetic through `checked_sub` and `saturating_sub` is complete. DP array bounds follow from `sufficient_len <= 999 < OPT_NUM` before any over-range write.
- Ultra seeding matches `ZSTD_initStats_ultra` and btultra2: first-block gate, throwaway parse with restored reps, table invalidation through the origin advance matching C's window rewind, and seeded-stats rescale. The job-boundary strip-tail seed and dict-tail seed are documented zstdx extensions. Every S, TL and ring field of rows 16 to 22 matches `clevels.h` except the three knobs under [follow-ups below](#follow-ups-resolved); C24 to C23 and L17-cap equivalences are documented forms.

## Kept deviations

| Deviation | Class | Why kept |
|---|---|---|
| Ultra seeding's both passes see the LDM candidates, where C's shared rawSeqStore loses them in pass 2 | lenient superset | More parse options. Matching C would drop candidates and any change is a ratio campaign. |
| No C dictionary entropy-table branch in `rescale_freqs`, which seeds price tables from formatted-dict CTables and FSE tables | fidelity, superseded | Non-ultra dictionary frames shape prices through the seed-parse replay instead. Dict-row family measured ahead of C's rows on the fixture in the [encoding campaign](../perf/encoding.md). Porting the branch is a campaign. |
| `bt_low = pos - ring/2` against C's `curr - (ring-1)` | lenient by one position | Threads one extra below-ring hop; aliasing is safe in both. |
| Insert-side per-position floor against C's fill-target-based windowLow | lenient superset | Admits candidates in `[pos-max_window, target-max_window)` during fills; search-side floors match C. |
| Dictionary frames probe the first payload position, where C's `ip += (ip==prefixStart)` skips it | lenient, one position | Negligible. |
| POS_BIAS makes window position 0 a representable candidate, where C's matchLow=1 excludes it | lenient | Documented in the POS_BIAS comment. |
| Insert-side count cap at `idx + OPT_NUM`, clamp_lag gating, and `cand_floor`'s stock search domain on dictionary content | documented deliberate | Recorded in code and [pitfalls/encoding](../pitfalls/encoding/codegen.md). The count cap is a measured speed/ratio trade; the dictionary domain is handled by the skip-shape guard. |

## Verified sound, no finding

Read bounds at tails hold: hash, count and byte reads are bounded by `idx+HASH_READ <= block_end` and debug-asserted at both entries. `lit_price` underflow is unreachable because a zero-length first block is never emitted and C has the same shape behind an assert. `predef` on every block against C's first-block-only is dead in both because prices are consulted only in the parse loop, which needs at least 9 or 10 bytes. `frac_weight`'s `hb < 23` guard holds because the widest realistic table stays far below. `lit_length_price(MAX_BLOCK_SIZE)`'s recursion arm is dead because DP stretches end before the cap.

## Pitfall

The shared-cursor hoist trap is recorded in [pitfalls/encoding](../pitfalls/encoding/codegen.md). hash3's fill cursor rides `next_update` and the eager seed moved one without the other. The gap is unreachable on the current ladder because every hash3 user row has mls 3, so the 22-bit main tree shadows the 17-bit slot, probed byte-identical on plain and adversarial rep-suppressed fixtures. The prefill closing the gap landed in the [follow-ups below](#follow-ups-resolved).

## Follow-ups resolved

Resolved on 2026-10-24 in the review's second pass.

- Row 16 with mls 5 and row 22 with search_log 9 were falsified with data in the [matcher review](../negative/matchers.md); the remaining tuned-ladder deviations are measured-optimal.
- `hash3_log` clamps to the final window log through `MIN(17, windowLog)`, from `zstd_compress.c:2027`. Corpus byte-identical; saves the 512 KiB table on forced-small-window opt states.
- The hash3 dictionary-seed prefill landed. The eager seed fills the 3-byte table over `[0, keep-OPT_NUM)`, closing the pitfall in code and output-neutral everywhere.
- The dead `lit_length_price(MAX_BLOCK_SIZE)` arm carries a `debug_assert`.
- These experiments exposed the forced-window interop bug where unpledged tree-row streams emit offsets past the declared window and libzstd rejects them, covered in [window semantics](winsem.md).

## Commits

- 7d030838 fix(opt): match C's guard on the ultra match+1-literal recheck
