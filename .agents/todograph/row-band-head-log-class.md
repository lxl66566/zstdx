---
id: row-band-head-log-class
description: Rows 5-8 carry the head-log win on json only, so the knob needs the narrow-head verdict instead of a level row
status: done
priority: 2
type: task
tags: [perf, encode, matcher, row]
created_at: 2026-12-11T07:04:03.900859852Z
updated_at: 2026-12-11T10:23:41.259426802Z
done_at: 2026-12-11T10:23:41.259426802Z
---
Item: the row band's head-table log as a per-class value.

State: open. R137 landed the head log one step under libzstd on rows 10-12, where the level row serves both shapes at a bar-clearing price (json -0.018 to -0.010 percent size, text +0.049 to +0.140, wall +9.5 to +23.5 percent). Rows 5-8 carry the same win on json (+6.1 percent at l7, +13.6 at l8) and pay text a percent of size for it, so a level row cannot take it.

Form: extend the narrow-alphabet head verdict (`RowAttempts::{Stock,Light}`, resolved from `sampled_distinct` over the first 8 KiB in `params.rs`) with a head-log component, so a narrow head runs the smaller table and every wide head (text 66-79, dll 108-213, random 251-256) keeps its bytes exactly. The attempts diet's own record is the precedent: the blanket budget halving stays refused as a static row change for the same reason.

Landing needs the class-separation and per-frame-state unit tests, the full-ladder dump, the 120-cell ratio sweep and a locked A/B on the json and text cells of rows 5-8.
