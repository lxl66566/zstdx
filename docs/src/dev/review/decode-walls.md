# Decode-path walls

This page records the decode-side hardening round that followed the encode-path [hardening](hardening.md) model. An audit confirmed no reachable memory-safety bug on decode paths, but five load-bearing invariants were held up by comments alone. The round turns each into a debug-detectable check, and the state-writing ones into structure that cannot be violated sideways. Every wall lives under `cfg(debug_assertions)`; release codegen and semantics stay untouched.

## Blind spots

The sequence decode loop reads its three FSE tables through raw `*tbl.add(slot + state)` loads whose safety rests on a theorem about the table builder's output. The literals staging publishes uninitialized heap with `set_len` and relies on a cross-function write-before-read discipline; an unwritten byte is an uninitialized read that no sanitizer sees. The FlatOut generation fields and the decode ring's cursors are paired state written field by field at multiple sites. The mt stage's output accounting sums plain `usize`, which wraps consistently on 32-bit targets.

## Walls

### FSE table factory proofs

Every raw table load descends from `build_decoding_table`'s spread math: each entry gets `base_line + (1 << num_bits) <= 1 << accuracy_log`, so any state transition lands inside the table. Two `cfg(debug_assertions)` scans pin it at the factories. The raw scan runs over the finished `decode` table in `fse_decoder`, covering sequence tables, predefined tables, Huffman weight tables and dictionary tables. The packed scan runs inside `pack_seq_table` over packed entries in the packed index domain: the decode loop computes its next state as packed `next_state_base + add_bits` and indexes directly, and the stale slot tail beyond real table length stays unreachable while every packed entry's transition stays below that length. The u16 next-state field survives packing only while the theorem holds. A builder regression is now a debug panic at build time instead of a heap overread at decode time.

### Literals staging poison

The 4-stream fast path in `literals_section_decoder` reserves the section's size and publishes with `set_len`, then the interleave plus `finish_streams` overwrite every byte before any read. Before `set_len`, the to-be-published region plus a 64-byte margin behind it is filled with the pattern through spare capacity, with a debug-only extra reserve for the margin. At interleave exit, success and error, before the length is restored, the margin is asserted intact. An unwritten byte now reads the pattern instead of uninitialized memory, and a write past the published region panics with the checkpoint name. The assert runs inside `decompress_literals`, not at the next call's entry, because the flat block path legitimately zeroes the first 16 slack bytes right after (`block_decoder`'s wildcopy overread guard).

### FlatOut generation chain

The eight coupled fields carry three invariants: `origin == prev_origin + seg_a_end` is what `copy_wrapped_match`'s fast path folds into one pointer add; a `true` return from `ensure_block_space` promises `block_max + WILDCOPY_SLACK` bytes of target room beyond the cursor; and a block never straddles a wrap because wraps fire only on a fully handed-out buffer inside `ensure_block_space`.

All generation-field writes go through `set_generation_chain`, which checks the chain identity at the single write point, the `HeadTables` shape. `ensure_block_space` became a checked entry over unchanged room logic, asserting the target-room promise and cursor invariants on every `true` return. `advance` asserts its cursor stays inside the buffer, and `view` runs the state check per block. `decompress_block_flat` asserts that `headroom` implies block maximum plus slack inside the target slice, connecting the chain to the executor's unconditional wildcopy. `copy_wrapped_match` pins its segment mapping with `src_abs < seg_end`. The `seg_a_end` field docs were wrong; it stores the previous generation's run length.

### Decode ring write points

The ring's invariant `head < cap` and `tail < cap` is `wrap_add`'s precondition. None of the 29 existing debug asserts pinned it, `tail` had eight scattered write points, `head` three, and realloc wrote the `buf`/`cap`/`head`/`tail` quartet field by field. `advance_tail` and `advance_head` now take every append and drop with bounds and `wrap_add` preconditions checked before and after, and `install_allocation` owns the realloc quartet with the sentinel bound asserted. The raw-pointer factories `data_slice_parts` and `free_slice_parts` check cursor bounds before computing addresses. All are `#[inline(always)]` with debug-only checks.

### mt stage accounting saturation

Stage A's `out_size` accumulation (Raw, RLE and Compressed arms) and stage B's `cap` fold now use saturating arithmetic. On 32-bit targets a segment with enough capped blocks wrapped both consistently; the accounting that sizes the stage-B region degraded silently. Saturation fails region sizing loudly. Three R74 pins also became debug checks: `repeat_in_chunks` pins the doubling-anchor identity `buffer.len() == start_idx + offset + copied`, the dict-reach gate in `repeat_from_dict` pins `total_output_counter >= buffer.len()`, and `FlatOut::abs_slice` pins the checksum range inside the decoded cursor of one physical generation.

## Gate numbers

Tests with every wall armed: debug 432+12+21, release 427+12+21, no-default-features 253+21, paranoid 432+12+21. Zero failures. `nm` over the release rlib shows no wall symbols; the only `poison` matches are std's mutex namespace. Decode output is unchanged by construction, so no dump gate was required.

A full per-function disassembly diff of the release bench binary against pre-round base shows four changed functions out of 3237: the renamed `ensure_block_space` body compiles instruction-identical, `reserve_amortized`'s merged install block is a cold growth tail, and the two mt stage functions carry the saturating arithmetic. Every decode hot-path function is instruction-for-instruction identical. Interleaved wall A/B (`prof dec`, 12 iters per round, both binaries alternating under the bench lock, medians of three rounds): json.zst3 +0.2%, text.zst9 0.0%, skewed.zst1 -1.7%. Same-binary swings reached 5% on skewed and 10% on text, so all deltas sit inside noise.

## Known unwallable zones

The literals buffer's first 16 slack bytes are the executor's documented wildcopy overread zone; `block_decoder` zeroes them per block, and the staging margin assert runs before that by design. The ring's free zone is every append's write destination, so only cursor bounds are assertable. The flat buffer's handed-out previous generation is live match history until the next wrap. Caller-borrowed output slices are ASAN's territory. `FlatView::one_shot`'s `seg_a_end` filler is never read, so the chain identity is asserted on `FlatOut` only.

## Commits

- dec: factory-proof asserts over built and packed FSE tables
- dec: poison wall over the literals staging's published region
- dec: single write entry and invariant asserts for the FlatOut generations
- dec: named cursor write points and bound asserts for the decode ring
- dec: saturate the mt stage's output-size accounting
