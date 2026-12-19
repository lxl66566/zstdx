# R158 emit audit: the shared sequence and literal writers

Scope: commit `cd2b1ab7` on `r158-q`, covering `crates/zstdx/src/bit_io/bit_writer.rs`, `crates/zstdx/src/encoding/block_enc/compressed.rs` and `crates/zstdx/src/huff0/huff0_encoder.rs`. The audit checked the branchless packed-code flush, the container round dispatch, the combined sequence arena and the byte-code histograms against the encoder invariants, then fixed three defects with focused regression tests in the commit carrying this record.

## Verdicts

- `write_packed_codes_dual_impl<ROUND>` flush and loop geometry: clean after documentation and dispatch hardening. The round products are `11*5=55`, `9*6=54`, `8*7=56`, `7*8=56`, `6*9=54` and `5*10..=11=50..=55`, so every reachable pending count `T` stays at `T = r0 + sum(n_i) <= 7 + 56 = 63`. `bc = b0 & 0x3f` therefore equals `T` in `0..=63`. `sh = (64 - bc) & 63` yields `64 - T` for `T >= 1`. At `T = 0`, the only reachable zero-pending cases are the empty entry and zero-bit codes, where the store is dead and `publish` leaves no pending bits.
- The dirty low nibble stays below the pending window. Each round's last add is cleaned, and the closest earlier dirty add sits at positions `0..=3 - n_last` after the later shifts. The window clears those positions when `64 - T >= 4 - n_last`, which is equivalent to `T - n_last <= 60`. Every arm satisfies `7 + (ROUND - 1) * max_nb <= 57`, so the bound holds. The merged container adds a second container built from `b1 = 0`, and the same `T - n_last <= 57` argument applies to it and to the head groups.
- The unconditional store at `pos` writes only bytes at or above the current semantic position. The bytes below `pos` are never touched. After a zero advance the bytes at `pos` are overwritten by the next store or cut off by `publish`'s `set_len(pos)`. The entry state holds at most 63 bits, so the final position is at most `floor((63 + 11n) / 8)`. Every store ends at or below `floor((63 + 11n) / 8) + 8`, and `floor(11n / 8) + 16` covers that for every `n >= 0`. `publish` extracts the top `pending <= 7` bits into `partial` when `pending > 0`. A following `write_bits` append, fill marker, `flush` and byte-aligned `reset_to` trim reproduce the reference stream.
- `HuffmanTable::max_nb_bits` and the round dispatch: **holed, fixed**. The table stored `highest_bit_set(weight_sum) - 1` as `max_nb_bits`. That value equals the actual longest code for valid weights, yet two builder cases escaped it. A shifted uniform weight set such as `[11; 256]` produced a table log of 18 for actual 8-bit codes, and a public weight set `[11; 7, 10, 9, 8, 7, 6, 5, 4, 3, 2, 2]` passed the debug-only code-length check with an actual 12-bit code, which also made `ROUND * 12 = 60` exceed the accumulator budget in release. A single-symbol weight `[1]` computed `0 - 1 + 1` and shifted a u64 by 64 in debug. The builder now computes the exact longest code `max_num_bits + 1 - min_weight`, asserts it is at most `MAX_CODE_LENGTH = 11` in all profiles, stores that length in `max_nb_bits`, and writes a zero-bit aligned element without shifting. The writer's dispatch now has explicit `10..=11` arms and an `unreachable!` arm above 11, so every arm satisfies the container bound:

| `max_nb_bits` | `ROUND` | `ROUND * max_nb_bits` | `7 + ROUND * max_nb_bits` | `7 + (ROUND - 1) * max_nb_bits` |
|---|---|---|---|---|
| 0..=5 | 11 | <= 55 | <= 62 | <= 57 |
| 6 | 9 | 54 | 61 | 55 |
| 7 | 8 | 56 | 63 | 56 |
| 8 | 7 | 56 | 63 | 55 |
| 9 | 6 | 54 | 61 | 52 |
| 10..=11 | 5 | <= 55 | <= 62 | <= 51 |

- `max_nb_bits` covers every construction path. `HuffmanTable` has the single builder `build_from_weights_slice`; count tables, dictionary tables through `build_from_code_lengths`, rebuilt tables from `HuffScratch`, and clones all carry the field. Dictionary table lengths pass through the decoder's format validation and rebuild through the same weight path. Uniform alphabets set `uniform_nb` from the same longest-code value. The zero-bit single-symbol table (`max_nb_bits = 0`, `aligned[S] = 0`) dispatches `ROUND = 11` with pending count zero throughout and emits only the end marker, pinned by test.
- Combined sequence arena: **holed, fixed**. The `WIDE` variant pushed the initial last sequence with `hot_push_raw(w.add, w.add_nb)` while the stock writer used `push_add`. A feasible `w27` window sequence has `ll 16 + ml 15 + on 27 = 58` add bits (see `pack_seq_wide_add_payloads`). With a 58-bit add at the last index and a sequence count at or above 64, `combined_eligible` selected `WIDE` and the initial push fired `hot_push_raw`'s 56-bit debug assert. Clamped release code shifted the accumulator past 64 bits and corrupted the stream. The `WIDE` arm now calls `push_add` for the initial push, while the branchless arm keeps the raw push. The reproduction failed the debug assert at `test-wide-repro.log` before the fix and matches the stock writer after it.
- `SEQ_CODE_SPACE = 64` covers every wire code. `pack_seq` emits LL at most 35, ML at most 52 and OF at most 27 under the w27 window clamp, and the predefined OF table stops at 28 while table selection rejects uncovered codes. The `SeqWord` const asserts pin size 16 and field offsets 0, 8 and 12. The code byte offsets are 0, 1 and 2 on little endian and 3, 2 and 1 on big endian, matching the native `u32` byte order; both cross checks compile the arena and asserts. `tt_delta_nb` reads the low 32-bit `deltaNbBits` on both endians; the little-endian path now uses `read_unaligned` so the load does not depend on a compiler-level alignment assumption.
- State-row pointer construction is safe. `deltaFindState` stores `total - p` (or `total - 1` for single-state symbols) as a two's-complement u32 with magnitude at most `table_size <= 512`, so the `i32` sign extension is exact. Adding `state >> nb` lands the final index in `[total, total + p)`, inside the copied `st[..table_size]` prefix. The intermediate `wrapping_offset` may form a pointer outside the arena for dead or stale codes, and those entries are never dereferenced. `st.len() == table_size <= 512` holds for fresh, predefined, flat, RLE and dictionary tables: encoder sequence logs cap at 9/9/8 and dictionary decoding validates the same limits. A one-state RLE table (`st.len() = 1`) and a 32-state flat table are covered by the new short-table test.
- The `WIDE` split path keeps the 56-bit capacity. Every live symbol's transition width is at most its accuracy log, so `trans_nb <= table_bits <= 27 <= 56`. `push_add` splits an add wider than 56 into LL, ML and OF fields of at most 16, 16 and 27 bits, and the feasible merged width caps at 58 by the const grid. The split pushes `trans` then `add`, matching the stock bit order. The branchless gate `max_add_nb + table_bits <= 56` already bounds the single push, and the arena reserve `n * 11 + 32` covers the 63 entry bits, per-sequence `trans + add <= 86` bits and the 8-byte store overshoot.
- `choose_tables_fast` byte loads stay inside the 256-entry lane histograms and the four-word chunk zip matches the 12-lane layout. The direct path masks codes with `0x3f` for the 64-entry histograms, and the merge loop reads only `0..64`. Code bytes stay below 64 by `pack_seq`'s construction. `block_max_add_nb_avx512` covers its 64-word and 32-word chunks and the scalar tail exactly.
- `BitWriter::reset_to` clears `partial` without flushing full pending bytes. Production callers pass a block start whose pending bytes are already flushed; the trim test flushes before the byte-aligned reset. This pre-existing API footgun is outside the lane K diff and remains a residual note.

## Fixes and tests

- `crates/zstdx/src/encoding/block_enc/compressed.rs`: the `WIDE` initial push uses `push_add`; `tt_delta_nb` uses `read_unaligned` with a safety comment. New tests `combined_sequence_writer_wide_add_matches_stock`, `combined_sequence_writer_random_tables_match_stock` and `combined_sequence_writer_short_state_tables_match_stock` cover 57/58-bit adds at the last, middle and first indices, lengths around 64, entries 0/7/63, random tables across accuracy logs 5 to 9 with sparse gaps and `-1` weights, RLE one-state tables, flat tables and full-alphabet wide rounds.
- `crates/zstdx/src/huff0/huff0_encoder.rs`: exact longest-code `max_nb_bits`, release assertion against codes above 11, zero-bit aligned element and underflow-free code length arithmetic. New tests `max_nb_bits_bounds_every_build_path` and `overlong_huffman_weights_rejected` cover pooled, fresh, cloned and dictionary path tables, uniform and shifted weights, single-symbol zero-bit encoding and the overlong rejection.
- `crates/zstdx/src/bit_io/bit_writer.rs`: round dispatch rejects `max_nb` above 11, the head and reserve comments match the dynamic round, and the stale head description was removed. New tests `packed_codes_rev_round_boundaries_match_write_bits` and `packed_codes_rev_leaves_state_for_append_and_reset` cover every `max_nb` class 0 through 11, all 64 entry bit alignments, lengths through two rounds plus 4-round and 20-round boundaries and 1025/4097 symbols, random, all-maximum and mixed code tables, non-empty buffer prefixes, following writes and flush-then-reset trims.

## Gates

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | exit 0 |
| `cargo nextest run -j 4 -p zstdx` | 748 passed, 1 skipped, 111.749 s |
| `cargo nextest run -j 4 -p zstdx --release` | 743 passed, 1 skipped, 38.513 s |
| `cargo nextest run -j 4 -p zstdx --no-default-features` | 384 passed, 11.337 s |
| `cargo nextest run -j 4 -p zstdx --cargo-profile paranoid` | 748 passed, 1 skipped, 51.780 s |
| `cargo test --doc -p zstdx` | 25 passed |
| `cargo clippy -j 4 -p zstdx --all-targets` | exit 0, pre-existing warnings only |
| `cargo check -p zstdx --target i686-unknown-linux-gnu` | exit 0 |
| `cargo check -p zstdx --target s390x-unknown-linux-gnu` | exit 0 |

Artifacts and logs are under `/root/programs/fork/zstdx-targets/r158-q/`. The `--tests` cross-target checks failed in the `zstd-sys` dev-dependency C build because the i686 and s390x cross compilers are absent, so the cross coverage is the library check that compiles the arena, const asserts and both endian branches.

## Residual notes

- The full `dump --all-levels` and `dump --stream --all-levels` ladders were not rerun in this lane. The fixes touch the wide initial-add split, the single-symbol table builder and out-of-range weight rejection; valid corpus tables keep their prior `max_nb_bits` and the wide split emits the same bits as `push_add` for widths up to 56, so corpus output is expected unchanged.
- `docs/src/dev/perf/encoding.md` records the R158 landing with the bound `ROUND * max_nb <= 57` and a seven-bit remainder. The dispatch products top out at 56 and the pending bound is 63; the table above is the exact envelope.
- Cross-target test compilation needs cross C compilers for `zstd-sys`; the library cross checks pass on i686 and s390x.
