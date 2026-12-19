# Entropy coding and bitstream


- Rust operator precedence differs from C's call reading: `1u64 << 62 / total` parses as `1 << (62 / total)` because `/` binds tighter than `<<`, which dropped ratio 28%. Parenthesize ported `f(a,b)` calls by hand.
- In the literals 5-bit size format, `size_format` occupies only 1 bit. In the 1-bit form, bit 3 is part of the size, so writing it as 2 bits misaligns the rest of the block. For Compressed, `sf=2` and `sf=3` are 14-bit and 18-bit sizes with 4-byte and 5-byte headers, unlike Raw and RLE.
- Mask packed-bitstream fields per segment. `(packed >> 8)` still carries up to 0xFFFF of OF high bits, so `& 0xFF` is needed before casting to `usize`; only a cast to `u8` truncates naturally.
- `SeqWord.codes` fields are FSE codes, not raw values. `ml-3` holds only for `ml < 15`; diagnostics must use the META base or the reconstruction path.
- `of_value` semantics differ by match kind: non-rep is `offset+3`, rep is in {1, 2, 3}. A printed 307203 means 307200+3 and is not an independent constant.
- Parsing frame structure in Python has its own traps: `nbSeq` bit width, `+` binding tighter than `|`, and sort mixing in kernel symbols. See [engineering methodology](../workflow/toolchain.md).
## Degenerate FSE distributions


The reduce-max-to-half normalization assumes a second non-max symbol exists to receive moved weight, and a one-symbol distribution has nowhere to move it. `write_table`'s trailing zero-probability scan also ran unbounded past the table end. Handle the degenerate case explicitly.
## The FSE -1 symbol


Cross-check inputs' positive-probability sum must equal `table_size - count(-1)`, or the test generates malformed inputs and false positives. SoA construction filters the -1 symbol by `prob <= 0`, so its start state must be written explicitly at allocation. The packed transition baseline uses 9 bits and requires a baseline below 512, so widening `acc_log` must widen the packed width in lockstep.
## BitWriter hot-state handover


A batched writer taking the writer's hot-loop state and assuming adds are at most N bits with flush keeping `nb < 48` must establish that invariant with one conditional flush before the first add. `bits_in_partial` is unbounded 0 to 63, so the first add can shift bits past the u64 top. `FSETable::write_table` lost the high bits of its first description entries this way, surfacing downstream as a sequence-section underflow in `ramp_frames_decode_byte_exact`.
## Table coverage at every emit site


After the predefined-mode bound went onto `FseTable::max_symbol`, two fallbacks in `select_from_counts` still returned Predefined unconditionally: the `nb_seq <= 2` basic shortcut matching libzstd's `isDefaultAllowed && nbSeq <= 2`, and the normalization-corner fallback. Libzstd wraps all `set_basic` returns in `isDefaultAllowed`; porting a per-site decision without the surrounding gate leaves holes unreachable under today's window clamp that corrupt once it relaxes. Both fallbacks now check coverage first, and the corner's uncovered arm takes a flat one-state-per-symbol table through `flat_table`, where validity is the contract.
## FSE transition packed width


The u32 entry's baseline keeps only 9 bits, covering at most 512 states. Production `acc_log` is at most 9 (huff0 weight table 6, sequence table 9). The `fuzz_exports` `round_trip` with `max_log=22` builds a log10 table, makes the baseline at least 512 and silently truncates it, then writes diffs above the packed width: debug asserts blow up under fuzz and release emits a misaligned stream. The layout is now 12+4+12; `optimal_table_log` clamps 5 to 12 and `build_table_from_counts` clamps to 12 with a `build_table_from_probabilities` debug assert. Enforce implicit bitfield limits at the construction entry because fuzz and later extensions reach parameter ranges production never uses.
## Pooled scratch state reaches the bytes


`BlockScratch::literals_gate_hold` is a sticky skip flag: once one block's literals pass the sampled entropy gate, later blocks skip the sample. It lived in pooled scratch with no reset entry; the comment even said "or the frame resets the scratch", a reset that did not exist. A pooled state reused across MT jobs carried the previous job's hold into the next job's first literals block, which skipped the sampled reject and took Huffman when the exact compare won. Ramp-gated dll-class frames keyed bytes on worker count: 4786591 bytes at mt4 against 4786978 at mt8 and mt16, identical sequence streams, one job-boundary block flipped between raw and Huffman literals.

`frame_compressor::reset_entropy_state` is the single reset entry every multi-frame CompressState reuse passes through, so the clear belongs there; the dictionary path's inline duplicate reset folded into it. The regression fixture must both pin the level-3 capture grid (recurring 64-byte windows through the far screen at the 32 MiB mid band) and land literals in the sampler's flip window near 7.9 bits per byte, where a fresh state raws the block while a carried hold's exact Huffman compare wins. A plain pattern head leaves the job grid worker-scaled and uniform entropy never flips, so equality asserts nothing. Sticky decision flags in pooled scratch carry frame provenance into the next frame or job. Size-keyed gates stay green on them because each worker count is internally consistent; a cross-worker byte-identity assert sees the divergence.
