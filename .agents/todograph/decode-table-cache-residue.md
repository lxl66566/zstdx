---
id: decode-table-cache-residue
description: "Decode table cache residue: cold key hash cost and oversized-frame admission"
status: done
priority: 3
type: task
tags: [perf, decode]
created_at: 2026-12-17T08:42:13.626198626Z
updated_at: 2026-12-17T10:14:44.144126273Z
done_at: 2026-12-17T10:14:44.144126273Z
---
State: closed by R154 lane Q. The seen set now stores 64-bit word-wise key hashes only and copies no key bytes on first sight. Admitted keys are at least four bytes; the probe hash covers the first four key bytes, so a description maps to one probe start wherever it occurs and exact stored bytes resolve collisions. The per-kind cap is 2048 live entries with slot tables that grow from 64 to 4096 at half load, and sequence payloads store only the `1 << accuracy_log` reachable packed entries. Promotions past the cap are dropped, replacing the per-frame oversized flag whose state the MT segment scratch never reset. `dll100.zst3` promotes about 15.3 MB of payload plus 2.4 MB of slot tables. The locked position-balanced dec-st A/B against base 7d623882 reads `dll100.zst3` bulk +3.88 and stream +0.95 percent, `dll100.zst1/9/19` bulks +4.76 to +5.61 percent, jsonreal cells -0.08 to +1.65 percent, the four-invocation control session -0.93 to +4.57 percent with `skewed.zst19` bulk +4.57 from within-frame hits, and cold callgrind instructions flat at +0.002 and +0.009 percent. Residual: `dll100.zst19.stream` keeps a 0.8 to 1.1 percent frontend placement tax measured by l1-icache and itlb misses; the reopening is an isolated codegen unit for the outlined cache helpers. Record: `docs/src/dev/bench/dec-gap.md` "The R154 lane Q cache admission and probe form", `docs/src/dev/perf/decoding.md`.
