---
id: r154-large-window-ring-refusal
description: "The 8 MiB-window mirror ring is refused: two virtual copies and monotonic pages exceed the TLB, hugepage advice cuts TLB misses with flat interleaved wall"
status: open
priority: 2
type: decision
tags: [perf, decode]
created_at: 2026-12-17T06:54:23.461359956Z
updated_at: 2026-12-17T06:54:23.461359956Z
---
R154 lane I (docs/src/dev/negative/decoding.md, 'The large-window mirror ring and hugepage-backed output (R154 lane I)'; docs/src/dev/bench/dec-gap.md, 'The R154 mirrored ring output window').

Uncapped four-copy ring on the zst19 trio read json.zst19.stream +5.78, text.zst19.stream +1.18 and skewed.zst19.stream -4.72 percent at flat controls. A monotonic lazily repeated mapping read skewed.zst19.stream -5.27 percent, raising ls_l1_d_tlb_miss.all_l2_miss from 131,981 to 182,931 over eleven decodes. MADV_HUGEPAGE advice on the Vec capacity cut that counter to 75,290 but the same-binary interleaved A/B read json +0.94, text +0.15 and skewed -0.14 percent, so the TLB cut did not convert to the wall. shmem THP is never on this box and MADV_COLLAPSE on a populated 2 MiB-aligned memfd period costs 2.8 ms per 10 MiB.

Reopen with fault-time hugepage backing for the aliased mapping, a layout whose virtual reach fits the ~6 MiB L2 TLB, or a form whose TLB cut prices on the interleaved wall. Patches and binaries: /root/programs/fork/zstdx-targets/r154-i/ (r154-i-mono.patch, r154-i-vecpool-experiment.patch, r154-i-adv.patch).