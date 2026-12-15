---
id: fastest-extend-chunk-width
description: "The Fastest row's forward extend: a 16-byte first chunk costs 2 uops per call, which the 7.67-byte textreal extend cannot fund"
status: open
priority: 3
type: task
tags: [perf, encode, matcher, fastest]
created_at: 2026-12-10T09:32:35.517287125Z
updated_at: 2026-12-10T09:32:35.517287125Z
---
Item: the Fastest row's forward extend chunk width.

State: open, reopen condition. The R135 accept-bar fold removed the row's accept branches; what the same attribution leaves on the extend side is the asm compare's loop exit.

Numbers: 1.877M textreal and 1.154M jsonreal mispredicts over 4.02M and 1.00M extend calls, one 8-byte step per iteration. A 16-byte first chunk (baseline SSE2: two `movdqu`, `pcmpeqb`, `pmovmskb`, one compare) replaces the first test's `p(ml >= 8)` entropy (about 45 percent textreal, 78 jsonreal) with `p(ml >= 16)` and answers any run below 16 bytes exactly in that one branch, falling back to the 8-byte asm loop for longer runs.

Price: the ceiling is single-digit on jsonreal (match lengths 24 to 34) and 1 to 2 percent on textreal (extend calls average 7.67 bytes), because the wider chunk costs 2 extra uops per call on 4.02M calls that the short-match cell cannot fund. A form that keeps the 8-byte case free, e.g. a chunked compare whose short-run path is the existing word compare, is the reopen condition.
