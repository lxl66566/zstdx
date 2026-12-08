---
id: rel-080-figures
description: "Release v0.8.0: refresh the tracked bench data, README figures and bench pages"
status: done
priority: 1
type: task
deps: [rel-080-pass]
tags: [release, bench, docs]
assignee: zcode-release
created_at: 2026-12-08T14:49:05.395942904Z
updated_at: 2026-12-08T16:47:30.769657606Z
done_at: 2026-12-08T16:47:30.769657606Z
---
Logs land under bench/data/pass-083 and bench/data/stream-ladder-20261209, replacing pass-082 and stream-ladder-20261207. plot_readme.py reads the new dirs, its ENCODE_MT and DECODE literals take the pass's cells, and the three SVGs regenerate. README text moves: textreal 9 of 22 smaller frames, the synthetic geo-mean quote 4.0 percent, stream-mt8 1.2x to 4.5x on jsonreal and 1.6x to 3.7x on textreal, decode 0.97x to 1.15x and the 16-worker band 1.5x to 2.1x. matrix.md, snapshot.md, methodology.md, status.md and research.md carry the new tables, provenance and the domain-class trade record; the zstdx-bench Readme names the new dirs.