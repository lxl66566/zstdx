---
id: r147-spec-post-ramp-row-fault
description: Cover the row scan's post-miss-ramp successor fault (refused at a sub-0.8 percent ceiling).
status: open
priority: 2
type: task
tags: [r147, spec, row-scan]
created_at: 2026-12-14T16:19:18.445978343Z
updated_at: 2026-12-14T16:19:18.445978343Z
---
R147-spec measured the shipped cross-boundary speculation (hash + row-line hint of `pos + 1` at the row scan's loop top) at 2.2 to 2.8 percent of `textreal.l9` and 5.3 to 6.2 percent of the prose level-6 cells by ablation, and censused its consumer split at 95.1 percent used on `textreal.l9`, 94.0 on `text.l9` and 69.6 on `jsonreal.l9`. The one uncovered class is a store-gate miss whose ramp step has grown past one (4.8 to 5.0 percent of steps on the prose cells, 26.7 on `jsonreal.l9`): nothing faults that position, because the gate's outcome is what decides it. Redirecting the loop-top target to `pos + 1 + ramp(miss_count)` is refused on its own arithmetic (ceiling under 0.3 percent prose, under 0.8 `jsonreal.l9`, inside the cells' spreads), so the reopening is a store-gate outcome the loop can read before its search issues. Record: docs/src/dev/perf/matchers.md, the cross-boundary row fault section.