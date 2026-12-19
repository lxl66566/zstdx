# Block and buffer safety
## Reserve against a bounded claim

The ring path sized its reserve as literals plus the sum of match lengths with no output bound. A 129 KB Compressed block using all-RLE sequence modes with ML code 52 could claim about 3 GB and force a multi-gigabyte ring reallocation. Libzstd bounds blocks at `blockSizeMax = min(window, 128K)` before executing. The claim is now checked against `common::max_block_output` ahead of the reserve, reporting `ExecuteSequencesError::BlockOutputTooLarge` for one compare per block on a sum the reserve already needed.

## One output cap feeds every site

Other paths still accepted out-of-spec blocks: the flat executor's budget check bounded only the caller's target, Raw and RLE blocks only by the 128K header cap, and literals sections and MT stage A had no bound. `common::max_block_output` now feeds the literals-section size in `parse_sections` before `decode_literals` sizes from it, since RLE literals can claim 1 MiB from one byte. It feeds Raw and RLE headers in `decode_block_content` and frame-decoder loops, the flat executor's target clamped to `written + cap`, and MT stage A per block. A cap hit with target room left reclassifies from `TargetTooSmall` to `BlockOutputTooLarge`; otherwise the `decode_all_to_vec` retry loop doubles forever chasing an unbounded claim. HEADROOM's wildcopy overshoot of at most 31 B still lands inside `ensure_block_space`'s `window + 2*MAX_BLOCK + slack` allocation.

## Bound-check arithmetic

Bound checks are only as trustworthy as their arithmetic. Sums of match lengths feeding cap checks fold with `saturating_add`. On 32-bit targets a plain sum of untrusted match lengths can exceed `u32::MAX` and wrap past the cap.

## Bound the stored side

Libzstd rejects every block whose stored size exceeds `blockSizeMax` at the header stage; RLE's `cBlockSize` is its single payload byte. A 1 KiB-window frame with a 2 KiB Compressed body is corruption there, while zstdx accepted it because the output cap never fired on a small body. The check lives in `parse_sections` before the body is read, every sequential Compressed path funnels through it, and the MT scan compares the same `max_block_output(window)` so such frames fall back to the sequential error. Own frames stay safe because the encoder shrinks blocks to `min(window, 128K)` and keeps a Compressed block only when its stored size is below the input block size. The splitter runs only at window 2^17 and above, where the cap equals the absolute maximum, and its per-partition `csize >= src_bytes` guard restarts unsplit.

## Restart points have two entropy axes

A segment cut at a block with Raw or RLE literals passed the old "not Treeless and no Repeat" check, yet it reset the Huffman table in stage A; a later Treeless block then failed with `UninitializedHuffmanTable`. Legal frames were rejected at every worker count while sequential decode passed, and libzstd level 3 and above emits Treeless blocks behind incompressible literals. Restart candidacy has two independent axes: literals (rebuild, reuse or ignore) and FSE (explicit or Repeat). A Raw or RLE-literals cut is legal only while no Treeless block precedes the next rebuild; frame-start needs no check. Weakening the check to "Compressed literals only" kills piece-router engagement on our own job boundaries carrying Raw literals.

## Clear X2 when X1 is selected

When a Compressed block selected X1, the x2 table was not cleared, so a later Treeless block could pick up the stale table and end in `BitstreamReadMismatch`. The fix is `x2.clear()` at the top of `build_table_from_weights`. X2 selection follows libzstd's ratio cost model without a pairing gate; the 80% threshold existed while the loop was Rust and cost 2.7% on text, and R152 removed it after the asm loop landed, moving dll100.zst1 bulk +2.28 and stream +2.04 percent with controls inside 1.2 percent.

## Four flat-streaming traps

Returning after a grow without re-checking space led to an out-of-bounds panic or segfault. The doubling anchor was written to slide with `copied`, so an overlap match read unwritten bytes; the anchor must be fixed and the chunk must stay within readable plus copied bytes. The `out = buf[end..]` slice pointer was already offset while the match source still used absolute offsets, so the physical base had to be restored; the slice path's `block_start=0` masked it by coincidence. A wrap must use `origin += end`, since `origin = end` regresses virtual coordinates. Each of the last two was fixed once across the two `FlatView` generations.

## Three wildcopy traps

In `overlap_copy8` the first 4 bytes must be copied byte by byte: at offsets below 4 stores feed loads and whole-u32 reads corrupt the file. The wildcopy helper computed distance from two coordinate systems (output-relative `dst`, physical `src`), so `d - s` mixed spaces; it now uses all pointers. The offset-16-and-above branch does not depend on distance, so most files passed by luck. Tests also went through `decode_blocks(All)`, where `state.flat` wraps, while `decode_all_to_vec` does not; reproduction must use the test's real path.

## overlap_copy8 underflow

The adjustment value in `s2 + (8 - dec64)` is negative at spread offsets 5 to 7 and the usize underflows: debug builds panicked and broke 12 corpus tests while release wrapping happened to be correct. The fix uses a signed table plus `offset()`, matching libzstd's `*ip -= dec64table[offset]`.

## Flat wrap safety

A review flagged `end >= window + MAX_BLOCK_SIZE` as insufficient against a 16-byte wildcopy overshoot clobbering the oldest history. The reported scenario, wrapping with `end` only `window + bs` to `window + bs + 16`, is unreachable: the wrap branch runs only after `end + bs + 16 > buf.len()` fails and `buf.len() >= window + 2*bs + WRAP_SLACK`, so every real wrap has `end >= window + bs + 49`. That 49-byte margin was a coincidence of two constants. The condition now states its own requirement as `end >= window + bs + WILDCOPY_SLACK` with a test pinning the wrap point. When a safety property is implied by a coupling of unrelated constants, encode it at the site that needs it.

## Ring wrap copies cannot overlap

A review suspected an overlap-cut asymmetry in `RingBuffer::extend_from_within_unchecked`. With `start + len <= len()` the source stays inside the wrapped readable set and the destination fills the free region, so neither destination chunk can re-enter the source's physical span and every split copy is non-overlapping. LZ-style overlap never reaches this core because `repeat_in_chunks` anchors its doubling chunks so each source ends where its destination begins. `ringbuffer::tests::extend_from_within_matches_model_across_wrap_edges` sweeps every 16-byte-ring geometry against a flat `Vec` model.

## HEADROOM keeps the budget check

HEADROOM skipped the per-sequence `op + ll + ml <= out_end` budget check along with wildcopy constant-ization, while `ensure_block_space` guarantees only a 128 KiB plus slack mapping. A corrupted segment exceeding the block maximum wrote past the allocation and hit SIGSEGV; nightly's `copy_nonoverlapping` precondition check flagged overlap first. The budget check is now unconditional, aligning with libzstd's `op + ll + ml > oend` rejection, and headroom decides only wildcopy strategy. The dec-st matrix showed no regression. A safety check and an optimization switch must not share one boolean.

## Zero the literals overshoot

The flat executor's 16-byte literal chunks read up to 15 bytes past the final literal. `literals_buffer.reserve(16)` kept the read inside allocation, but the bytes were uninitialized capacity, which is UB under strict Rust even though the values only land in overwritten overshoot. The fix zeroes the overshoot window per block through `resize(len+16, 0)` and `truncate`; the pooled buffer never reallocates and pays a 16-byte memset per block. Centralizing creation and consumption in `DecoderScratch.literals_buffer` makes this cheaper than documenting the tolerance.

## Four-stream quarter split

The slow path decoded each stream to bit exhaustion and checked only the symbol total, accepting a stream that encoded past its quarter while another ran short. It now enforces `finish_streams`' contract: each stream stops at its segment end and hits exact symbol count and bit exhaustion. The segment math also forced adopting libzstd's `MIN_LITERALS_FOR_4_STREAMS`; 4-stream sections below 6 regenerated bytes are rejected up front because the quarter split underflows stream 4, matching libzstd's header rejection. Hand-made Huffman test streams use 4-bit direct weights with the last implicit, summing to a power-of-two leftover; a reversed bit stream byte is padding zeros, end marker 1, then symbol bits read MSB-first.

## Dictionary registration semantics

`FrameDecoder::add_dict` and `add_shared_dict` register id-keyed, so the frame's dictID must match. Options-based entries use `add_options_dict`, which also registers under the null id, because libzstd applies a loaded dictionary to every frame regardless of the header's dictID field. The FFI streaming decoder kept the id-keyed form, so a `ZSTD_c_dictIDFlag=0` frame decoded with a formatted dictionary hit "Data corruption detected" from sequences referencing history never installed. Any new decode surface taking a dictionary follows the options rule unless its contract is id-keyed by name.

## Dictionary repcode load check

`Dictionary::decode_dict` stored the three repeat offsets without libzstd's `ZSTD_loadDEntropy` check of `rep == 0 || rep > dictContentSize`, with content size excluding the 12 rep bytes. A corrupt dictionary then failed later or mid-frame. The fix reports `DictionaryDecodeError::InvalidRepeatOffset`; real `--train` fixtures satisfy it, and only a fabricated test dictionary (rep 0x00abcdef over 25 bytes) was affected.

## Reset restores the flat default

`FrameDecoderState::reset` left `flat_active` cleared, so after a dictionary frame cleared it through the dictionary branches or `force_dict`, every later dictionary-free frame stayed on the ring path. `reset` now restores `flat_active = true`, and `FrameDecoder::reset` re-disables it when the next frame carries a dictionary, keeping the ordering correct on both paths.

## The ring reserves at activation

`reset` eagerly reserved the ring for the frame's declared window. A reused decoder peaked at window size before decoding; a 9-byte frame with a 2^27 window descriptor made the second frame allocate ~134 MB. The reserve moved to `force_dict`'s takeover branch; every append reserves per block, so ring behavior after activation is unchanged.

## Retired bits on no-reload paths

Splitting "read n bits" from "advance the accounting" left the no-reload paths (the block's last sequence in both plain and wide forms) without the advance, and every frame failed `finish` with `ExtraBits{n}`. The old `consumed += n` lived inside `read`, so no-reload paths were auto-accounted. Any reader shape that moves accounting out of the read must repeat it on every path. Corpus roundtrips caught this, not review.

## Reload loads follow the stream's byte order

Huffman and FSE reloads filled bit registers with native word order. On s390x every backward bitstream consumed bytes reversed and all frames failed `ChecksumMismatch` while the reference CLI decoded cleanly with checksum suppressed. Refills now go through `bit_io`'s little-endian load on every target, matching the writers' stores.

## The X2 tail needs the pair table

The X2 interleaved loop finished through `finish_streams`, the single-symbol X1 mirror. On an under-running stream both tails decode rotations of the frozen floor window, and a pair lookup consumes both symbols' bits while selecting from the slot. Both decoders accepted the frame with different bytes from position 245 on a corrupted jump table. The X2 loop now finishes through `finish_streams_x2`, mirroring `HUF_decodeStreamX2`'s three phases including `HUF_decodeLastSymbolX2`'s consumption clamp; the phase shapes must stay separate.

## Asm templates are Intel operand order

`x2_inner_asm` reads as Intel syntax (`dst, src`) though the emitted listing prints AT&T-style `%reg` names. Writing the stretch exit as `cmp {olimit}, {op3}` tested `olimit < op3` and looped the stretch away from its bound until ip retreated and segfaulted; the exit is `cmp {op3}, {olimit}` with `jb`. The round-bound removal was sound: op[3] advances at least 5 per round, so `olimit` terminates within `iters` without a counter.
