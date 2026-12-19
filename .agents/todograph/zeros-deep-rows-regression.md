---
id: zeros-deep-rows-regression
description: Deep zeros rows regress against v0.8.0 while fastest and fast improve; candidate commits are unvalidated
status: open
priority: 2
type: task
tags: [perf, encode]
created_at: 2026-12-19T19:05:39.064953915Z
updated_at: 2026-12-19T19:05:39.064953915Z
---
The 2026-12-20 release pass reads zeros.opt 28,545 and zeros.ultra 28,550 MiB/s against 44,771 and 44,622 in the 2026-12-09 pass, and ladder rows l7/l8/l14-l22 fall 16 to 57 percent, while l1/l3 improve to 64,398/65,420 against 48,657/48,189. A subagent reproduced it in a clean v0.8.0 vs HEAD worktree (l17/l19/l20: 44,365/44,211/42,036 old against 31,288/31,330/28,191 new) with session/build variation on top. Candidate commits by inspection, unvalidated: 9627f564 (opt/ultra scan constants), d602619b (distance-space opt tree walk / budget 20), f5348944 (long-match emit fill skip), cd81b684/96ab3f83 (uniform-run gate). No root-cause commit was isolated before the bisection was stopped, and no fix landed. Next step: targeted v0.8.0 vs HEAD A/B on zeros.l17/l19 with fixed build and repeated runs, then test the three encoder candidates, starting with 9627f564 and d602619b.