---
id: r143-caller-build-standdowns
description: "The caller's prefix builds are stood down: reopen them on a caller-side scan at the stock fills' rate"
status: open
priority: 2
type: task
tags: [perf, encode, mt, stream, lever]
created_at: 2026-12-13T19:19:20.44584303Z
updated_at: 2026-12-13T19:19:20.44584303Z
---
R143 swept the posting thread's pre-built products after the finish-tail build stood down. Two invert the same way and are stood down: the open fast capture's prefix walk (`FAST_PREFIX_ENGAGED`, 121.3 to 100.2 ms medians on `dll100.fastest.stream-mt8`, -17.4 percent) and the windowed capture band's publisher (`CHAIN_PUB_ENGAGED`, 602.4 to 538.2 ms on the pledged `dll100 l9 w16` arm, -10.7 percent). Both bands keep their grid, window and job arming, and the above-boundary jobs cold-fill their own strips.

## Expected gain

Nothing off the wall directly; the reopening is what would pay: the serial fill each product runs on the caller is the term they cost.

## Blocker

Both build one LDM fill on the posting thread at 0.4 to 0.9 GB/s while the parallel per-job fills they delete cost the makespan one job's span each. A reopening needs a build scan at the stock fills' rate on that thread.

## Evidence

- docs/src/dev/perf/mt-stream.md `## The caller's other build products and their stand-downs (R143)`
- docs/src/dev/negative/mt-stream.md `### The caller's other build products (R143)`