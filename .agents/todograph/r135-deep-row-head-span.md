---
id: r135-deep-row-head-span
description: "Deep-row verdict reads only the frame head: price a body sample for frames whose alphabet changes mid-frame"
status: open
priority: 3
type: task
tags: [perf, encode, matchers]
created_at: 2026-12-10T12:06:35.298789057Z
updated_at: 2026-12-10T12:06:35.298789057Z
---
## Current state

The narrow-alphabet deep-row verdict reads `sampled_distinct` over a state's first 8 KiB (`DEEP_EFFORT_HEAD_SPAN`), the span the row-band attempts and the balanced-store verdicts read. The single-threaded frame samples its own frame head. At levels 16-19 a multithreaded job samples its own strip head, so a frame whose head is narrow and whose body is wide takes the chain row on the early jobs and the level's opt row on the body jobs, while rows 20-22 and the feed-armed wide heads sample the frame head on every job. The corpus has no such shape, so the class is bounded by construction rather than measured: the corpus head sweep reads 16, 39, 63, 69, 77, 145 and 255 sampled distinct, and no shape's own head and body classes disagree. R138's mixed-fixture pricing is in `r135-deep-row-mt-strip-head`: the per-job sample is 1.91 percent denser than the frame-head pin on a narrow 8 KiB prefix followed by json.

## Next slice

Price a second sample over the frame's last block (or at each MT job's strip head, which the per-state resolve already reads) as a confirm/deny pass, and measure it against the verdict's own cost, which today is a few microseconds per frame. A frame class that disagrees mid-frame is the only thing that pays for it.

## Reopen condition

A payload whose first 8 KiB alphabet disagrees with its body's, or a verdict that measurably loses on such a payload, reopens this with the two-sample form as the candidate.
