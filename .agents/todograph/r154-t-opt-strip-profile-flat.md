---
id: r154-t-opt-strip-profile-flat
description: Opt rows' MT strip const-profile fold cuts 2.5 to 5.4 percent instructions for flat cycles; the fill is latency-bound on its two load lines
status: open
priority: 3
type: task
tags: [perf, encode, mt, opt, wall]
created_at: 2026-12-17T10:12:19.882590127Z
updated_at: 2026-12-17T19:14:55.693586796Z
---
The opt and ultra rows keep the runtime profile body on MT job strips because the const profiles fold the strip bounds to zero. R154 lane T built strip variants that keep the folded geometry and pass `strip_top` and `strip_base` at runtime. The frames stay byte-identical on the dll32 emitframe cells at levels 17 and 19 in bulk and stream, and instructions fall 2.5 to 5.4 percent on `dll100.raw` at w8 and w16. Cycles stay inside -1.2 to +4.0 percent and no cell clears the 2 percent wall bar: `dll100` level 17 reads 1.008 to 1.018 and 0.979, level 19 reads 1.016 and 0.974 to 1.022, the pledged level-19 cell 1.010 and `dll400` level 19 w16 1.015, against a level-13 control at 0.994.

The strip fill and parse are latency-bound on the candidate ring's child link and the compare's first window word, so the folded constants remove instructions outside the dependent load chains. Refused, no code lands. Patch and numbers: `/root/programs/fork/zstdx-targets/r154-t/`.

Reopen needs a byte-identical form that cuts the strip fill's cycles: fewer admitted inserts at the same candidate state, a node or index layout that merges the link pair and the leading word without doubling the ring, or a schedule that shares a strip fill between jobs. It must clear 2 percent of wall on real 8 and 16-worker dll opt and ultra stream cells with the same-binary control inside noise and the dump ladders byte-identical.

R155 lane G (2026-12-17): the opt/ultra stream schedule gaps this profile fold targeted are partially closed by scheduling/content-key changes (pinned sparse-wide grid and dense-binary open feed; see `docs/src/dev/perf/mt-stream.md`), not by the strip profile fold. The fold and its cycles-flat refusal stand; reopening still needs a byte-identical cycle cut in the strip fill or a shared strip build.

R155 lane K (2026-12-17) landed the emission-time fill skip on the opt/ultra finder (`docs/src/dev/perf/matchers.md`, "The optimal finder's emitted-match fill skip (R155 lane K)"); the MT strip const-profile residue this item tracks is unchanged and remains its subject. The new item `opt-emit-fill-skip` carries the same landing and reopen.
