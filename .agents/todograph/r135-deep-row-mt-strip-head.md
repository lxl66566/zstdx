---
id: r135-deep-row-mt-strip-head
description: "Deep-row verdict resolves per MT job from its own strip head: measure mixed-alphabet frames and price the caller-pinned form"
status: open
priority: 2
type: task
tags: [perf, encode, matchers]
created_at: 2026-12-10T12:06:35.294945589Z
updated_at: 2026-12-10T12:06:35.294945589Z
---
## Current state

The narrow-alphabet deep-row verdict (`DeepEffort`, `docs/src/dev/perf/matchers.md` `## Deep ladder rows 14-22 (R135)`) resolves at each state's first matching entry over that state's own window head, so a multithreaded frame resolves it per job: a job whose strip head samples below the 24-distinct bar runs the balanced tier's chain row and a job whose strip head is wider runs the level's opt row, while the single-threaded frame takes the frame head's verdict for the whole frame. This is the rows 5-12 `RowAttempts` discipline and it keeps the bytes a pure function of the input at a fixed worker count, but it is a divergence class the bulk-mt and pledged-stream grids can see: `skewed` is byte-identical across ST and mt4 today only because every strip of it is narrow.

## Next slice

Measure whether a mixed-alphabet frame (a narrow head with a wide body, or the reverse) actually moves bytes between the ST and mt4 grids on the corpus, and whether pinning the frame's verdict through the caller's head sample (the `set_bt_domain` form) is worth the extra parameter through `run_job_with` and `prepare_job_state`. The pin is the only form that makes the two grids agree on such a frame.

## Reopen condition

A corpus or field payload whose strip heads disagree with its frame head, or an operator bar that the ST and MT grids must agree cell by cell, reopens this with the pin form as the candidate.
