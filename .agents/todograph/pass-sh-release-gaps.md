---
id: pass-sh-release-gaps
description: "pass.sh release gaps: the micro jsons land inside crates/zstdx-bench and dec-mt-real needs a manual top-up"
status: done
priority: 2
type: task
tags: [bench]
created_at: 2026-12-08T16:48:07.251911284Z
updated_at: 2026-12-11T08:03:33.813838717Z
done_at: 2026-12-11T08:03:33.813838717Z
---
Two warts found by the 2026-12-09 release pass:

- The micro section passes its relative $out to cargo bench, whose cwd is crates/zstdx-bench, so the micro-run jsons land under crates/zstdx-bench/bench/scratch/... instead of the pass directory. An absolute path or a post-run move fixes it.
- The REAL section list lacks dec-mt-real, but the README decode figure reads pass-XXX/dec-mt-real.log, so every release pass needs a manual dec-mt top-up run under its own lock hold. Adding the section keeps the figure's provenance inside one pass.sh invocation.

Next slice: fold both into bench/pass.sh and re-check a daily pass's summary table.

## Resolution

`bench/pass.sh` resolves the pass directory once with `abs_out=$(cd "$out" && pwd)` and passes that to `cargo bench --json`, while the gate and the summary keep the repo-relative paths. The micro section's jsons land beside its log.

`REAL` is `dec-st-real dec-mt-real ratio-real enc-st-real enc-stream-mt8-real`, and the new `dec-mt-real` section runs `"$BIN" matrix --mode dec-mt --shape jsonreal,textreal`, so `bash bench/pass.sh all` produces every log the README decode figure reads in one invocation.

Evidence: `bash bench/pass.sh --out bench/scratch/r137i-pass micro dec-mt-real` wrote `micro-run1.json` and `dec-mt-real.log` into the pass directory, with the micro json absent from `crates/zstdx-bench/bench/scratch`, and the log carries exactly the rows `bench/plot_literals.py` reads: `jsonreal.zst3.mt16` 4196 against `jsonreal.zst3.zstdref` 2880, and `textreal.zst3.mt16` 2566 against 1318.
