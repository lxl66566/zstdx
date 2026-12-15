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

The narrow-alphabet deep-row verdict reads `sampled_distinct` over the frame's first 8 KiB (`DEEP_EFFORT_HEAD_SPAN`), the span the row-band attempts and the balanced-store verdicts read. A frame whose head is narrow and whose body is wide takes the balanced tier's chain row for all of it at levels 16-22, and a frame whose head is wide and whose body is narrow keeps the opt row. The corpus has no such shape, so the class is bounded by construction rather than measured: the corpus head sweep reads 16, 39, 63, 69, 77, 145 and 255 sampled distinct, and no shape's own head and body classes disagree.

## Next slice

Price a second sample over the frame's last block (or at each MT job's strip head, which the per-state resolve already reads) as a confirm/deny pass, and measure it against the verdict's own cost, which today is a few microseconds per frame. A frame class that disagrees mid-frame is the only thing that pays for it.

## Reopen condition

A payload whose first 8 KiB alphabet disagrees with its body's, or a verdict that measurably loses on such a payload, reopens this with the two-sample form as the candidate.
