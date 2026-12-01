---
id: tourbillon-micro-suite-growth
description: "extend the tourbillon micro bench: wider pair grid, pass.sh wiring, upstream ergonomics adoption"
status: open
priority: 3
type: task
created_at: 2026-12-01T18:03:56.105330791Z
updated_at: 2026-12-01T18:03:56.105330791Z
---
From the 2026-12-02 tourbillon-micro landing (docs/src/dev/bench/tourbillon.md). The suite covers 30 pair cells plus 9 prefill micros; growth points, none blocking:

- Wider pair grid: the pair families cover dec (4 shapes, zst3 only), enc 4m strips (json l1/l3/l9, text l1/l3) and small (json/text x 4k/64k/1m x l1/l9). Candidates for the next widening: the remaining ladder tiers on enc strips (best/opt/ultra), zst1/zst9/zst19 frames for dec, and the real-corpus shapes jsonreal/textreal. Keep the plan-mismatch safety in mind: the harness re-pairs by id across builds, so adding cells is safe, but recorded verdict comparisons should note which cells a run covered.
- pass.sh wiring: a `micro` section running the tourbillon bench under the machine lock, so the daily pass gates regressed pairs (exit 1) alongside the ratio log.
- Upstream ergonomics: tourbillon todo `ab-pair-ergonomics` tracks custom arm labels (zstdx/libzstd instead of candidate/baseline) and a `--no-ab` convenience flag; adopt them when tourbillon publishes, and flip the doc's arm naming then.
- The small l1 cells read +25 to +50 percent against libzstd across sizes and text/64k/l9 reads +184 percent; these are gate readings on synthetic corpus, recorded here only as the baseline for future verdict movement, not as tracked perf work.