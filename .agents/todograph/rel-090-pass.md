---
id: rel-090-pass
description: "Release v0.9.0: run the release bench pass and read it against pass-083 for regressions"
status: done
priority: 1
type: task
deps: [rel-090-gates]
tags: [release, bench]
assignee: zcode-release
created_at: 2026-12-19T17:02:23.879790311Z
updated_at: 2026-12-19T19:05:39.07377118Z
done_at: 2026-12-19T19:05:39.07377118Z
---
Full pass.sh all plus serial duplicates of enc-st and enc-st-real, read against bench/data/pass-083 and stream-ladder-20261209.
2026-12-20: full pass completed on tree be90fb75 with dll100 rebound to the pinned generator; dec-st, small, and two serial runs of enc-st and enc-st-real ran outside pass.sh, and the dll-bearing sections were rerun on the pinned payload. Ratio +4.04% over 120 cells and +1.46% over the real axes. 272 of 354 comparable non-dll cells improve x by >5%; no unexplained >5% regression survives outside the documented R140 deep opt/ultra stream-MT wall price, the deep zeros rows (filed as zeros-deep-rows-regression), and the one-round json.l22 cell. Logs archived under bench/data/pass-084 and stream-ladder-20261219.