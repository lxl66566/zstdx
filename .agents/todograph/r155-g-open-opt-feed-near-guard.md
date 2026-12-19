---
id: r155-g-open-opt-feed-near-guard
description: Open dense-binary opt feed drops the 4 to 8 MiB near-band LDM candidates the tree ring does not cover
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream]
created_at: 2026-12-17T17:01:03.575625105Z
updated_at: 2026-12-17T17:01:03.575625105Z
---
Current state: R155 lane G landed the content-keyed open grid pin (sparse-wide tiled class, two tree-fill strips per job) and the open dense-long binary serial LDM feed with wrapped-window slicing and block-end span clipping. The open dense-binary key admits `bt_domain_class`'s dense-long `Dense` branch, which covers dll32/dll100 and leaves the Far repeat class on its per-job LDM (DEEP_BAND_FAR unchanged). The feed publishes only `offset > reach` (8 MiB at row 17), while the row's tree ring covers 4 MiB (non-ultra) or 8 MiB; the dense-long class's 4 to 8 MiB near band therefore has no per-job LDM server when the feed arms, and a dense-long head whose match mass sits in that band with no paying far class is not separated by the current key.

Next slice: separate the paying far class from dense-local-only heads, or publish the near band with the tree ring's own state, priced on the open dll cells and the DEEP_BAND_FAR fixture. Reopen needs a byte-neutral or priced near-band form that keeps dll32/dll100 open opt/ultra bytes at or under the landed values (dll100 ultra 16,646,292 B, dll32 ultra 3,742,693 B) and does not regress the Far repeat class.
