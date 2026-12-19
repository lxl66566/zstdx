---
id: r155-g-open-opt-feed-near-guard
description: Open dense-binary opt feed drops the 4 to 8 MiB near-band LDM candidates the tree ring does not cover
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-17T17:01:03.575625105Z
updated_at: 2026-12-18T05:56:16.000000000Z
---
Current state: R155 lane G landed the content-keyed open grid pin (sparse-wide tiled class, two tree-fill strips per job) and the open dense-long binary serial LDM feed with wrapped-window slicing and block-end span clipping. The open dense-binary key admits `bt_domain_class`'s dense-long `Dense` branch, which covers dll32/dll100 and leaves the Far repeat class on its per-job LDM (DEEP_BAND_FAR unchanged). The feed publishes only `offset > reach` (8 MiB at row 17), while the row's tree ring covers 4 MiB (non-ultra) or 8 MiB; the dense-long class's 4 to 8 MiB near band therefore has no per-job LDM server when the feed arms, and a dense-long head whose match mass sits in that band with no paying far class is not separated by the current key.

Next slice: separate the paying far class from dense-local-only heads, or publish the near band with the tree ring's own state, priced on the open dll cells and the DEEP_BAND_FAR fixture. Reopen needs a byte-neutral or priced near-band form that keeps dll32/dll100 open opt/ultra bytes at or under the landed values (dll100 ultra 16,646,292 B, dll32 ultra 3,742,693 B) and does not regress the Far repeat class.

R155 lane L post-merge census (2026-12-18): the open dll stream-mt8 cells reproduce G's bytes exactly: dll100.ultra 16,646,292 B (-16.25% vs zstd) at x0.891, dll100.opt 17,489,818 B (-15.65%) at x0.631, dll32.ultra 3,742,693 B (-15.67%) at x0.714, dll32.opt 3,893,358 B (-15.50%) at x0.469; text.opt 575,968 B and text.ultra 566,489 B also reproduce G. The near-band guard remains the open item on the dense-binary open feed.

R156 lane B (2026-12-18), base `b39e9c2a`: the new stride-8 reach head fill stands down on jobs with the serial LDM feed armed (`opt_strip_lo == opt_strip_base`), so the open, pledged and bulk dll opt/ultra cells stay byte-identical and the feed's near-band gap remains open. The non-feed opt MT real cells use the fill; see docs/src/dev/perf/mt-stream.md, 'The opt rows reach head fill at stride 8 (R156 lane B)'.
