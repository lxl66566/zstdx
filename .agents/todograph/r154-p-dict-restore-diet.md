---
id: r154-p-dict-restore-diet
description: "R154 lane P: dictionary restore skips window and probe copies, caches small-src BtLazy tree fill; dict L1 -35%, L3 -15%, L9 -41%"
status: done
priority: 2
type: task
tags: [perf, encode, dict]
created_at: 2026-12-17T09:20:28.162373974Z
updated_at: 2026-12-17T09:20:28.176273035Z
done_at: 2026-12-17T09:20:28.176273035Z
---
The R154 lane P dictionary restore diet landed on base `b98ac112` worktree `zstdx-r154-p`. Two identity tokens on the match driver and the seed image (`win_gen` for the owned window prefix, `probe_gen` for the 128 KiB gate probe table) elide the corresponding restore copies while the live bytes still carry the captured content. The small-band alphabet screen's `sampled_distinct` folds its bucket words branchlessly. The small-src BtLazy dictionary rows, whose tree capture the seeding skips because the tree hash width is screened over dictionary plus block, fill and cache their `[0, keep - HASH_READ)` dictionary prefix tree once per width (`adopt_dict_btlazy_fill`, bounded to the 128 KiB small-src span) and later frames copy it.

On the 4 KiB json payload over the 110 KiB formatted dictionary fixture, pinned-core position-balanced cross-binary A/B over five rounds reads level 1 15.3 to 9.9 microseconds (-35%), level 3 26.2 to 22.4 (-15%) and level 9 155.4 to 91.8 (-41%), with levels 13, 15 and 19 inside noise. Other measured cells: json 1K level 1 -43%, text 4K level 1 -33%, json 1K level 3 -17%, text 4K level 3 -15%, text 4K level 9 -51%; 64 KiB payload cells flat. Plain small cells are unchanged, since the pooled state caches the alphabet screen per window.

Gates: 1,898-cell dictionary fixture sweep byte-identical against two dictionaries; 98-frame bulk and 392-frame stream dumps diff empty; 120-cell ratio sweep identical at +4.03% geo-mean; debug (660), release (655), paranoid (660) and no-default-features (348) suites pass. Record: `docs/src/dev/perf/encoding.md` "Dictionary restore copy diet and small-src tree fill (R154)". Test: `dict_btlazy_small_src_fill_cache_matches_fresh_seeding`. Artifacts: `/root/programs/fork/zstdx-targets/r154-p/`.
