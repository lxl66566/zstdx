# Divergences from libzstd
## Header reserved bits are strict

The FHD reserved bit at bit 3 is rejected at header parse with `FrameDescriptorError::ReservedBitSet`, matching libzstd's "unsupported frame parameter" and its `fhdByte & 0x08` check. The spec's Unused_bit at bit 4 stays accepted, since a compliant decoder shall not interpret it and libzstd ignores it. The interop gate covers 1300 reference frames from fuzz interop, decode and decode_dict payloads crossed with the zstd CLI at -1, -3, -9 and -19; all still decode, and the raw decode-corpus pass set stays at 20 files. The two b5593b58 replay tests flipped to reference-parity errors.

## Frame content size is a contract

zstdx once decoded frames without comparing output against the header's FCS, so a frame declaring 57 bytes whose blocks produced 5 decoded cleanly, and inside a larger stream gave the misleading "Reserved block occured" while libzstd reports a size error at the frame tail. Every frame-finish point now verifies output count against the declared size and reports `FrameDecoderError::ContentSizeMismatch`; frames without an FCS stay unchecked. The ring path's count came from `DecodeBuffer::total_output_counter`, which missed raw blocks, RLE blocks and full-dictionary repeats; a per-path counter is only trustworthy when every writer feeds it. MT never sees a frame tail, so `scan` records pledges in `ScanPlan::frame_pledges` and both executors verify each frame's executed span after execution. The piece winner path is exact by construction because its pieces tile the pledge. The pledge check runs before checksum comparison to preserve sequential error precedence. The count must also survive a mid-frame path switch: a `force_dict` takeover moves from the flat counter to the ring counter starting at zero, so the flat bytes are recorded as a baseline at takeover.

## Streaming generation shortcut

With a known FCS, the whole frame already in input and enough output room, libzstd's streaming call becomes a one-shot pass through `zdss_loadHeader` and `ZSTD_decompress_usingDDict`, accepting out-of-window offsets (`pledged_w10_f60015_o50000` accepts under a 64 KiB-out call and rejects under a 4 KiB-out call). zstdx streaming always applies the generation model and rejects. The divergence covers invalid frames only and is pinned in `decode_window_semantics::window_semantics_pledged`.
