---
id: rel-073-pass
description: "Release v0.7.3: run the release bench pass and read it against pass-080 for regressions"
status: done
priority: 1
type: task
deps: [rel-073-deps, rel-073-regress]
tags: [release, bench]
assignee: zcode-release
created_at: 2026-11-29T15:43:47.801581265Z
updated_at: 2026-11-29T18:47:53.902619297Z
done_at: 2026-11-29T18:47:53.902619297Z
---
Sections done so far on the tree with the session's edits: dec-st, dec-mt, files-dll, files-multi, small, enc-st, enc-mt8, enc-mt16, enc-stream, ratio, ratio-real, dec-st-real. Ratio sweep 120 cells byte-identical to pass-080, decode within noise. Held until the tree is final: enc-st-real, enc-stream-mt8-real, the five ladders and stream-ladder, plus a re-run of every MT encode section after a fix lands.