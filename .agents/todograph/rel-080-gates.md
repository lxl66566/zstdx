---
id: rel-080-gates
description: "Release v0.8.0: run the complete test gates on the release tree"
status: done
priority: 1
type: task
deps: [rel-080-deps]
tags: [release]
assignee: zcode-release
created_at: 2026-12-08T14:49:05.38686413Z
updated_at: 2026-12-08T14:55:57.680385925Z
done_at: 2026-12-08T14:55:57.680385925Z
---
All gates green on the release tree: nextest workspace 850 passed, doctests 25, no-default-features 330, paranoid zstdx (607 lib + 2 + 14 + 25 doc), paranoid cli 8, fuzz-target check, ffi C harness against the pinned zstd ref, clippy workspace and no-default-features clean, cargo fmt + tombi fmt clean. One repair landed: 4eeca7e5 gated the alloc Box/Arc import of frame_compressor.rs behind std, which broke the no-default-features build since the CI gates only run on tag push. Four clippy findings from the recent lanes cleared: items_after_statements in params.rs, two undocumented_unsafe_blocks in encoder_mt.rs, redundant closure in cctx.rs, match_wildcard_for_single_variants in block_stream.rs.