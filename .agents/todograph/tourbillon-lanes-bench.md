---
id: tourbillon-lanes-bench
description: Tourbillon lanes bench target covers the recurring lane timing cells for cross-build A/B
status: done
priority: 2
type: task
tags: [benches, measurement]
created_at: 2026-12-18T19:02:02.421317918Z
updated_at: 2026-12-18T19:02:05.496498493Z
done_at: 2026-12-18T19:02:05.496498493Z
---
Landed `crates/zstdx-bench/benches/lanes.rs` (`[[bench]] name = "lanes"`): 260 solo zstdx cells covering full-shape ST bulk encode at l1/l3/l6/l7/l8/l9/l13/l17 (`bulk`), streaming encode ST/MT open/pledged read/owned plus the 64 KiB write cells (`stream`), and the 128 KiB hinted field write-feed on dll100/dll400 workers 8/16 (`field`). Every cell uses deterministic static inputs roundtrip-gated in setup and `Throughput::Bytes`.

Base-vs-candidate lane A/B uses tourbillon native `--compare`/`--compare-bin` replay interleave plus `--json`; linked worktrees share the workspace history. In-process `ab_pair`/`ab_pair_state` stays the zstdx-vs-libzstd instrument in `micro`. Ad-hoc `ab.py`/`ab.sh` pair scripts are retired for lane timing.

Tags: `bulk`, `stream`, `field`, `read`, `owned`, `write`, `st`, `mt`, `w8`, `w16`, `open`, `pledged`, shape, level, `controls`, `row`, `best`, `opt`, `deep`. Docs: `docs/src/dev/bench/tourbillon.md`, `crates/zstdx-bench/Readme.md`, `docs/src/dev/bench/methodology.md`.