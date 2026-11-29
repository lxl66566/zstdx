---
id: mt-shared-strip-cost
description: "Shared strip build on the balanced row's MT jobs costs 22 percent on text.balanced.mt8: gate its arming or restructure the adoption"
status: open
priority: 1
type: task
tags: [perf, encode, mt, ldm, lever]
created_at: 2026-11-29T18:17:50.314395105Z
updated_at: 2026-11-29T18:19:42.227843984Z
---
Commit 1f524b03 arms the reach-band shared strip build on the balanced row's plain-lattice MT jobs, where the storage substitution arms on wide-head row-9 frames with more than two jobs. It moved jsonreal.balanced.bulk-mt from +5.00% to +10.91% and textreal.balanced.bulk-mt from -0.27% to +0.18%, and it costs 22 percent on text.balanced.mt8: 1260 MiB/s at 869ecf05 against 978 at 1f524b03, then flat at 976 to 980 through every later commit. The commit's gate accepted a wall cost on jsonreal and textreal alone.

## Mechanism: lost parallelism

Measured on HEAD with a same-binary latch, armed against disarmed, interleaved and locked, 32 MiB in 8 jobs of 4 MiB on 8 workers.

- **Stock schedule:** jobs 1 to 7 clear and fill their own 4 MiB strip in parallel at about 11 ms per job and finish 11 to 15 ms after claim. Job zero's cold parse sets the wall: about 27 ms on text, 60 ms on jsonreal, 175 ms on textreal.
- **Shared schedule:** the calling thread fills 28 MiB sequentially in 18 to 26 ms, and jobs 1 to 7 block until the one final snapshot. Each adopter then pays 12 to 17 ms: clone 3 to 4, LDM ingest 4 to 6, gate 0.3, grid replay 4.5 ms on text and 8 to 13 ms on textreal. The chain lands past the stock wall on text and jsonreal.
- **Why it loses:** the adopter costs about what the stock fill it replaced cost, so the serialization has no per-job saving to show for it.

| cell, ours MiB/s | armed | disarmed |
| --- | --- | --- |
| text.balanced.mt8, enc-mt harness | 998 / 1013 / 1001 | 1175 / 1177 / 1208 |
| jsonreal.balanced bulk mt8 ceiling | 458 / 423 | 548 / 557 |
| textreal.balanced bulk mt8 ceiling | 162 / 160 | 174 / 175 |

Json and skewed are Chain frames at balanced and never arm. The stream MT core (`stream/encoder_mt.rs`) has no `JobSpf::Shared` arm, so the open-stream cells never run the shared strip.

## Candidates, byte-identical output

The landed armed frames are the bytes to hold, which pins the order: build over the union, one final snapshot, then per job clone, LDM ingest, gate replay, grid replay and seed scan over the job's own strip span.

1. Hoist the LDM ingest, the uniform check and the gate replay ahead of the snapshot wait. They touch only the LDM state and the probe table. Estimated chain 28.5 ms on text against the 27 ms stock wall.
2. Build the union by position chunks on the waiting workers plus the caller, then merge. Each chunk fills a private zeroed table from head 0. For one row the merge walks chunks newest first and takes the last 16 entries of the concatenation, and the final head is the sum of the chunk heads mod 16. An inexact timing probe read 1.0 to 4.8 ms against 18 ms sequential. Together with 1 the chain drops under job zero's parse.
3. Disarm the class. Restores every wall and gives back the ratio gain (jsonreal 2,852,298 B back to 3,012,775 B). The unit test at `mt.rs` asserting that the row class arms would need its expectation flipped.

## Evidence missing

- Neither candidate 1 nor 2 is implemented. Worktree `/root/programs/fork/zstdx-ab-strip` on branch `ab-shared-strip-fix` holds only the experiment: an env latch, trace prints and a racy chunked-build probe. Logs under `/tmp/zstdx-ab-strip/`.
- No gate ran on a fix: dump gate, ratio-real, paranoid tests, nextest, fmt, clippy, codegen diff.
- The w16 arm and the jsonreal and textreal walls in the matrix tool are unmeasured with the latch.

Arm predicate `shared_row_strip_arms` in `crates/zstdx/src/encoding/mt.rs`, waiter `wait_shared_row_strip`, build and adopt in `crates/zstdx/src/encoding/match_generator/mod.rs` (`RowSharedStrip`), consumed in `crates/zstdx/src/encoding/frame_compressor.rs`. The 2026-11-30 release pass records the cost in `docs/src/dev/bench/matrix.md` under Encode multi-thread bulk.