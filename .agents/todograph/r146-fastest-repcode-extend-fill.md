---
id: r146-fastest-repcode-extend-fill
description: "R146: the Fastest row's only DRAM read stream is the extend loop's repcode arm"
status: open
priority: 3
type: task
tags: [perf, encode, st, memory]
created_at: 2026-12-14T08:52:42.222300577Z
updated_at: 2026-12-14T08:52:42.222300577Z
---
State: unmeasured lead. The R146 candidate-read measurement ([perf](../docs/src/dev/perf/matchers.md#the-level-1-folds-candidate-read-is-an-l2-hit-r146)) put the hash candidate's two loads in L2 at both positions on both payloads: zero last-level read misses under a 32 MiB model, 1.33 and 0.98 L1 misses per pair on textreal and jsonreal. The same run attributes the encode's DRAM read misses to the `extend_match` asm line, 147,561 of 539,130 on textreal and 368,560 of 530,115 on jsonreal (27.3 and 69.5 percent).

Mechanism, inferred from the geometry: the hash arm's candidate sits 26 to 32 KiB back and its first word pair is the line the fold just loaded, so it cannot reach DRAM. The aggregate also carries the repcode arm, whose offset is arbitrary and clamped only by the window, plus the long-tail extends, so the far reaches are the fill stream. Per pair the row runs 0.478 extends at position 0 with a mean forward length of 33.25 B on jsonreal and 0.320 at 9.30 B on textreal, and 13.7 percent of jsonreal's sequences are repcode emissions.

Next slice: attribute the stream by call site before pricing anything. The inlined body collapses both call sites onto the asm line, so the first measurement is per-site counters or a `callgrind --dump-instr` run mapping each inlined copy's addresses back to its call site, then the offset histogram of rep hits against their line count. Only then is a prefetch, a rep-specific reject or a window-clamp change priceable. Pins: textreal.fastest x1.541, jsonreal.fastest x1.231, `AbReport::print`'s x as zstdx time over libzstd time.
