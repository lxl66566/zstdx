---
id: r146-fastest-repcode-extend-fill
description: "R146: the Fastest row's only DRAM read stream is the extend loop's repcode arm"
status: done
priority: 3
type: task
tags: [perf, encode, st, memory]
created_at: 2026-12-14T08:52:42.222300577Z
updated_at: 2026-12-14T09:45:01.128897853Z
done_at: 2026-12-14T09:45:01.128897853Z
---
State: unmeasured lead. The R146 candidate-read measurement ([perf](../docs/src/dev/perf/matchers.md#the-level-1-folds-candidate-read-is-an-l2-hit-r146)) put the hash candidate's two loads in L2 at both positions on both payloads: zero last-level read misses under a 32 MiB model, 1.33 and 0.98 L1 misses per pair on textreal and jsonreal. The same run attributes the encode's DRAM read misses to the `extend_match` asm line, 147,561 of 539,130 on textreal and 368,560 of 530,115 on jsonreal (27.3 and 69.5 percent).

Mechanism, inferred from the geometry: the hash arm's candidate sits 26 to 32 KiB back and its first word pair is the line the fold just loaded, so it cannot reach DRAM. The aggregate also carries the repcode arm, whose offset is arbitrary and clamped only by the window, plus the long-tail extends, so the far reaches are the fill stream. Per pair the row runs 0.478 extends at position 0 with a mean forward length of 33.25 B on jsonreal and 0.320 at 9.30 B on textreal, and 13.7 percent of jsonreal's sequences are repcode emissions.

Next slice: attribute the stream by call site before pricing anything. The inlined body collapses both call sites onto the asm line, so the first measurement is per-site counters or a `callgrind --dump-instr` run mapping each inlined copy's addresses back to its call site, then the offset histogram of rep hits against their line count. Only then is a prefetch, a rep-specific reject or a window-clamp change priceable. Pins: textreal.fastest x1.541, jsonreal.fastest x1.231, `AbReport::print`'s x as zstdx time over libzstd time.

## Closed (R146 repcode-extend lane)

Measured, then landed the one form the geometry leaves ([perf](../docs/src/dev/perf/matchers.md#the-level-1-repcode-extends-fill-r146)). The repcode arm holds 1.3 percent of textreal's extends (52,571 of 4.01M) and 5.5 percent of jsonreal's (54,091 of 992K), on offsets of 21,938 and 73,522 B mean, none past 1 MiB, with forward runs of 17.18 and 57.34 B (census `hit_dist`/`hit_ml`). The extension's start line is not this arm's to demand: the prefilter's own compare load reads those four bytes one compare earlier, at 5.19M reads, 124,896 L1 misses and zero last-level misses on textreal, and the fold's candidate line is a different address class. The extend asm line's 147,561 and 368,560 last-level misses are the first-touch stream of a 32 MiB window under a prefetcher-free model (539,130 and 530,115 cell read misses against 524,288 window lines), which bounds this arm at 29K and 97K lines. The whole hardware DRAM term is 213K and 98K demand fills per encode, 1.3 and 1.8 percent of wall, so this arm cannot fund textreal.fastest x1.541 or text.fastest x1.478.

Landed: `prefetch_line` on the line after the candidate's own line, issued at the prefilter hit. Byte-identical on the 98-frame bulk and 392-frame streaming dumps. Position-balanced 6x interleaved, json.fastest 673.5 to 683.0 (+1.41 percent, disjoint ranges), text.fastest 337.0 to 339.0 (+0.59, overlapping), textreal.fastest 293.5 to 293.5; the fast and balanced controls run no fast-family scan and moved inside their drift. A record-class-only lever.