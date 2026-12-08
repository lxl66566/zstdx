---
id: pass-sh-release-gaps
description: "pass.sh release gaps: the micro jsons land inside crates/zstdx-bench and dec-mt-real needs a manual top-up"
status: open
priority: 2
type: task
tags: [bench]
created_at: 2026-12-08T16:48:07.251911284Z
updated_at: 2026-12-08T16:48:10.228093848Z
---
Two warts found by the 2026-12-09 release pass:

- The micro section passes its relative $out to cargo bench, whose cwd is crates/zstdx-bench, so the micro-run jsons land under crates/zstdx-bench/bench/scratch/... instead of the pass directory. An absolute path or a post-run move fixes it.
- The REAL section list lacks dec-mt-real, but the README decode figure reads pass-XXX/dec-mt-real.log, so every release pass needs a manual dec-mt top-up run under its own lock hold. Adding the section keeps the figure's provenance inside one pass.sh invocation.

Next slice: fold both into bench/pass.sh and re-check a daily pass's summary table.