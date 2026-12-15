---
id: r135-deep-row-mt-strip-head
description: "Deep-row verdict resolves per MT job from its own window head: mixed-alphabet frames priced, caller-pinned form refused"
status: done
priority: 2
type: task
tags: [perf, encode, matchers]
created_at: 2026-12-10T12:06:35.294945589Z
updated_at: 2026-12-11T14:19:03Z
---
## Current state

The narrow-alphabet deep-row verdict (`DeepEffort`, `docs/src/dev/perf/matchers.md` `## Deep ladder rows 14-22 (R135)`) resolves at each state's first matching entry over that state's own window head. That window head is the job's strip head on the rows whose strip stays under the frame length. It is the frame head on every job whose strip or widened LDM window covers the frame prefix: rows 20-22 at 16 to 64 MiB strips, and rows 16-19 when the opt LDM feed arms on a wide head. The two grids therefore diverge on a frame whose strips disagree in alphabet, and the single-threaded frame takes the frame head's verdict for the whole frame.

## R138 pricing

Constructed four 32 MiB fixtures and emitted them at level 16 through `emitframe` at w1/w4/w8. A narrow 8 KiB prefix followed by json reads 4,711,557 B at w1 and 4,623,040 B at w4/w8, so the per-job resolve is 1.91 percent denser than the pinned frame-head twin (at least 1.6 percent after the 0.26 percent job-split term). The caller-pinned form is refused.

The explicit strip-head sample at the job prefill site is refused too. It moves only the feed-armed class, 16,784,620 B to 16,764,301 B (0.12 percent, under the 0.3 percent bar) on a dll 128 KiB prefix with a skewed body, and it moves corpus `skewed.l16` mt4 3,364 B sparser because the early class change resizes the tables before the strip fill. Wall on the feed-armed class does follow the row swap, 3.8 s to 1.15 s at w4.

The record and the numbers are in `docs/src/dev/negative/matchers.md` `### The deep-row verdict's job sample (R138)`.

## Reopen condition

A shape whose narrow body loses at least 0.3 percent to the level's own row under a feed-armed frame head (skewed measures 0.17 to 0.19 percent across rows 16-22), or a strip-head sample form that leaves the non-feed cells' prefill timing and bytes intact.
