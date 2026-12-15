---
id: r135-deep-row-head-span
description: "Deep-row verdict reads only the frame head: price a body sample for frames whose alphabet changes mid-frame"
status: done
priority: 3
type: task
tags: [perf, encode, matchers]
created_at: 2026-12-10T12:06:35.298789057Z
updated_at: 2026-12-15T03:45:22.374409809Z
done_at: 2026-12-15T03:45:22.374409809Z
---
## Current state

The narrow-alphabet deep-row verdict reads `sampled_distinct` over a state's first 8 KiB (`DEEP_EFFORT_HEAD_SPAN`), the span the row-band attempts and the balanced-store verdicts read. The single-threaded frame samples its own frame head. At levels 16-19 a multithreaded job samples its own strip head, so a frame whose head is narrow and whose body is wide takes the chain row on the early jobs and the level's opt row on the body jobs, while rows 20-22 and the feed-armed wide heads sample the frame head on every job. The corpus has no such shape, so the class is bounded by construction rather than measured: the corpus head sweep reads 16, 39, 63, 69, 77, 145 and 255 sampled distinct, and no shape's own head and body classes disagree. R138's mixed-fixture pricing is in `r135-deep-row-mt-strip-head`: the per-job sample is 1.91 percent denser than the frame-head pin on a narrow 8 KiB prefix followed by json.

## Next slice

Price a second sample over the frame's last block (or at each MT job's strip head, which the per-state resolve already reads) as a confirm/deny pass, and measure it against the verdict's own cost, which today is a few microseconds per frame. A frame class that disagrees mid-frame is the only thing that pays for it.

## Reopen condition

A payload whose first 8 KiB alphabet disagrees with its body's, or a verdict that measurably loses on such a payload, reopens this with the two-sample form as the candidate.

## Closed by R138's measurement (r150)

The item's premise, "the corpus has no such shape", stopped holding in R138: `r135-deep-row-mt-strip-head` built four mixed fixtures (`narrowjson` 8 KiB of narrow body then json, `jsonnarrow`, `dllskew`, `dlljson`) and priced the per-job strip-head resolve against the frame-head pin. The per-job sample is 1.91 percent denser at the single-thread twin (4,711,557 against 4,623,040 B at w4, 4,623,040 on the `narrowjson` head) with the MT job split explaining 0.26 of it, and the explicit prefill-site form is refused at 0.12 percent on `dllskew` while moving a corpus cell's bytes. The shipped in-driver per-state resolve already samples each state's own window head, and the frame-head pin survives only for rows 20-22 and the feed-armed wide heads, where the strip covers the frame. The double-sample confirm/deny form this item scored has a few-microsecond cost against a class that R138 measured to pay 1.91 percent on a constructed mixed frame, so the sample exists and the verdict the item asked for is on record.

Record: docs/src/dev/research.md, 'R150 round map'; docs/src/dev/negative/matchers.md, 'The deep-row verdict's job sample (R138)'.
