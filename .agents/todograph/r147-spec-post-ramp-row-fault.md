---
id: r147-spec-post-ramp-row-fault
description: Cover the row scan's post-miss-ramp successor fault (refused at a sub-0.8 percent ceiling).
status: done
priority: 2
type: task
tags: [r147, spec, row-scan]
created_at: 2026-12-14T16:19:18.445978343Z
updated_at: 2026-12-14T17:43:24.407727329Z
done_at: 2026-12-14T17:43:24.407727329Z
---
R147-spec measured the shipped cross-boundary speculation (hash + row-line hint of `pos + 1` at the row scan's loop top) at 2.2 to 2.8 percent of `textreal.l9` and 5.3 to 6.2 percent of the prose level-6 cells by ablation, and censused its consumer split at 95.1 percent used on `textreal.l9`, 94.0 on `text.l9` and 69.6 on `jsonreal.l9`. The one uncovered class is a store-gate miss whose ramp step has grown past one (4.8 to 5.0 percent of steps on the prose cells, 26.7 on `jsonreal.l9`): nothing faults that position, because the gate's outcome is what decides it. Redirecting the loop-top target to `pos + 1 + ramp(miss_count)` is refused on its own arithmetic (ceiling under 0.3 percent prose, under 0.8 `jsonreal.l9`, inside the cells' spreads), so the reopening is a store-gate outcome the loop can read before its search issues. Record: docs/src/dev/perf/matchers.md, the cross-boundary row fault section.
---
R147-ramp landed the class. The loop top knows the ramp step (`1 + miss>>2`) before the gate decides, so both targets can be faulted: the walk's `pos + 1` and, when the step is past one, `pos + step`. The new `RowSpecRampEmit` counter prices the waste side: the class is 5.7 to 44.0 percent of steps, 17.4 to 45.8 percent of it passes the gate (2.6 to 7.7 percent of all steps). Correct fraction goes 95.1 to 99.9 percent on `textreal.l9`, 69.6 to 96.3 on `jsonreal.l9`, 92.6 to 99.9 on `textreal.l6`, 63.7 to 100.0 on `json.l6`. Three-arm rotation, six rounds, one exclusive hold per round: the union form reads +0.5 percent on `textreal.l6` bulk, +0.4 stream and `text.l6`, +1.7 on `json.l6` and `dll100.l9` bulk, and the two remaining negatives sit inside their cells' spreads; the replace form loses the same level-6 cell at -0.5 percent, which is its own coverage trade (3.5 to 4.9 percent of steps lose the walk's fault). Landed the union form. Record and per-cell numbers: docs/src/dev/perf/matchers.md, "The post-ramp row fault". The remaining lever on this axis is the fault's placement, not its target: the added pair rides the same shadow as the shipped one.