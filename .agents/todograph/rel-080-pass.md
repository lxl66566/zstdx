---
id: rel-080-pass
description: "Release v0.8.0: run the release bench pass and read it against pass-082 for regressions"
status: done
priority: 1
type: task
deps: [rel-080-gates]
tags: [release, bench]
assignee: zcode-release
created_at: 2026-12-08T14:49:05.391473265Z
updated_at: 2026-12-08T16:25:14.031074056Z
done_at: 2026-12-08T16:25:14.031074056Z
---
The full-pass run (59 min) plus the dec-mt-real top-up and the enc-st/enc-st-real re-runs at --parallel 1, twice each, matching the recorded methodology. Read against bench/data/pass-082 and stream-ladder-20261207:

- ratio: the 120-cell sweep reproduces every non-text cell byte for byte; the whole text row is the regenerated text.raw corpus, and the sweep confirms the corrected +4.02 percent geo-mean that research.md records for a fresh corpus.
- ratio-real and every sizes line outside text: byte-identical, except textreal.best (l13), which reads 10,031,681 B in bulk-st, exactly the priced output of 2cd98b21's tree-domain resolution (its commit message quotes the number; the trade bought 1.58x wall on that cell and 1.80x/2.02x on rows 14-15).
- timing: no regression cell survives the read. enc-st/enc-st-real improved widely (dll100.balanced +20.6 percent, json.balanced and skewed.balanced +33 to +71 percent), dec-mt textreal mt8/mt16 +9 percent, files and dec-st within their spreads, stream-ladder holds inside the n=2/3 wander class.
- micro: harness exit 1 stays the recorded synthetic encode regression set; the fresh text corpus moves the text cells as tourbillon.md's 2026-12-07 table already recorded.

No unexplained regression, so the regression-investigation lane never opens.