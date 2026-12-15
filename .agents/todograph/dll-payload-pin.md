---
id: dll-payload-pin
description: "The gen_big dll payload tracks the system generation: its content has no fingerprint and our best row moves 1.6x on it while libzstd stays flat"
status: open
priority: 2
type: task
tags: [bench, measurement]
created_at: 2026-12-12T16:40:33.463881401Z
updated_at: 2026-12-12T16:40:33.463881401Z
---
Item: the dll payload's content.

`bench/gen_big.sh` concatenates whatever ELF binaries the current `/run/current-system` carries, in `find` order, and nothing records or pins the result: the corpus fingerprint in `ratio`'s header covers `bench/corpus` only.

State: measured in R140. On one payload (dll100.raw md5 `153849be1a1a8863bd59683835330fd9`) the dll100 best stream-mt8 cell reads 33 MiB/s for us against zstdmt's 81, while the R139 grid at 19,554,291 B recorded 53 against 82. libzstd's own reading is flat across the two payloads, so the drift is our best row's twin-dense compare class moving with the payload's head rather than the tree moving. dll32 is generated as a prefix of dll100, so the same drift lands on the dll32 cells: dll32.best.stream-mt8 reads 11 MiB/s here against the recorded 80.

Next slice: print a payload hash beside the dll cells' sizes the way the corpus fingerprint rides the ratio header, so a cross-round dll quote carries its payload. Pinning the payload itself is the other form and needs a size decision.

Evidence: docs/src/dev/negative/mt-stream.md (R140 entry), docs/src/dev/bench/r139-targets.md.