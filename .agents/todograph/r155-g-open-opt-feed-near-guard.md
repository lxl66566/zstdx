---
id: r155-g-open-opt-feed-near-guard
description: Open dense-binary opt feed drops the 4 to 8 MiB near-band LDM candidates the tree ring does not cover
status: done
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-17T17:01:03.575625105Z
updated_at: 2026-12-18T10:28:25.000000000Z
done_at: 2026-12-18T10:28:25.000000000Z
---
Current state: R155 lane G landed the content-keyed open grid pin (sparse-wide tiled class, two tree-fill strips per job) and the open dense-long binary serial LDM feed with wrapped-window slicing and block-end span clipping. The open dense-binary key admits `bt_domain_class`'s dense-long `Dense` branch, which covers dll32/dll100 and leaves the Far repeat class on its per-job LDM (DEEP_BAND_FAR unchanged). The feed publishes only `offset > reach` (8 MiB at row 17), while the row's tree ring covers 4 MiB (non-ultra) or 8 MiB; the dense-long class's 4 to 8 MiB near band therefore has no per-job LDM server when the feed arms, and a dense-long head whose match mass sits in that band with no paying far class is not separated by the current key.

Next slice: separate the paying far class from dense-local-only heads, or publish the near band with the tree ring's own state, priced on the open dll cells and the DEEP_BAND_FAR fixture. Reopen needs a byte-neutral or priced near-band form that keeps dll32/dll100 open opt/ultra bytes at or under the landed values (dll100 ultra 16,646,292 B, dll32 ultra 3,742,693 B) and does not regress the Far repeat class.

R155 lane L post-merge census (2026-12-18): the open dll stream-mt8 cells reproduce G's bytes exactly: dll100.ultra 16,646,292 B (-16.25% vs zstd) at x0.891, dll100.opt 17,489,818 B (-15.65%) at x0.631, dll32.ultra 3,742,693 B (-15.67%) at x0.714, dll32.opt 3,893,358 B (-15.50%) at x0.469; text.opt 575,968 B and text.ultra 566,489 B also reproduce G. The near-band guard remains the open item on the dense-binary open feed.

R156 lane B (2026-12-18), base `b39e9c2a`: the new stride-8 reach head fill stands down on jobs with the serial LDM feed armed (`opt_strip_lo == opt_strip_base`), so the open, pledged and bulk dll opt/ultra cells stay byte-identical and the feed's near-band gap remains open. The non-feed opt MT real cells use the fill; see docs/src/dev/perf/mt-stream.md, 'The opt rows reach head fill at stride 8 (R156 lane B)'.

R156 lane I (2026-12-18), base `40690170`: the feed's beyond-reach retain is now the consumer's dense tree ring (`opt_ldm_feed_reach`), so row 17 publishes its 4 to 8 MiB near band from the frame-continuous pass (rows 16, 18 and 19 keep their strip bars), and a job whose published span is empty falls back to the per-job model in both bulk and stream, restoring the tree reach head fill and its own LDM for dense-local-only heads. Current-main open w8 bytes: dll100 opt 17,557,175 -> 17,556,285 B, dll32 opt 3,897,469 -> 3,897,228 B, both ultra cells byte-identical (16,663,565 and 3,743,286 B); bulk and pledged l17 move -1,012 and -124 B. The dense-local-only fixtures recover to feed-off or denser (long-twin 9,135,510 -> 9,134,054 against feed-off 9,134,280; short-twin 16,051,387 -> 16,048,514 equal feed-off). Wall medians sit inside the 2 percent bar on open, pledged, bulk dll cells and controls, the 98-frame bulk and 392-frame stream dumps diff empty, the 56-cell opt/ultra ratio sweep reads identical sizes, and the four suites pass. The stride-8 reach fill and the full 8 MiB dense tree on feed jobs are refused on dll32 byte regressions in docs/src/dev/negative/mt-stream.md. The R155 census opt/ultra bytes sit under current main by R155 lane K's accepted fill skip (`f5348944`); the lane re-measured them at base `40690170` and records the comparison.
