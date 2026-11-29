---
id: rel-073-regress
description: "Release v0.7.3: attribute and fix the MT encode regressions against pass-080 (text.balanced.mt8, MT stream cells)"
status: done
priority: 1
type: task
tags: [release, bench, encoder]
assignee: zcode-release
created_at: 2026-11-29T16:34:31.687911016Z
updated_at: 2026-11-29T18:19:42.381338539Z
done_at: 2026-11-29T18:19:42.381338539Z
---
Regression candidates read from the pass-081 sections against `bench/data/pass-080` (recorded on the v0.7.2 tree):

- `text.balanced.mt8` ours 1229 -> 980 MiB/s over three runs, reference flat. Suspect `1f524b03`, whose gate measured jsonreal and textreal walls only.
- MT stream cells at balanced, opt and ultra: `dll100.balanced.stream-mt8` 178 -> 141, `text.ultra.stream-mt8` 406 -> 306, `text.opt.stream-mt8` 748 -> 681.

Two lanes run in separate worktrees: commit attribution over the v0.7.2 to HEAD ladder, and a fix attempt for the shared strip build.