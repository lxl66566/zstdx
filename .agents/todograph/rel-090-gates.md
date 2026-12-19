---
id: rel-090-gates
description: "Release v0.9.0: run the complete test gates on the release tree"
status: done
priority: 1
type: task
deps: [rel-090-deps]
tags: [release]
assignee: zcode-release
created_at: 2026-12-19T17:02:23.871701456Z
updated_at: 2026-12-19T17:02:23.913638861Z
done_at: 2026-12-19T17:02:23.913638861Z
---
Workspace nextest, doctests, no-default-features, paranoid zstdx and cli, fuzz check, ffi C harness, clippy workspace and no-default, gungraun stable/nightly bench builds, cargo fmt and tombi fmt.2026-12-19: all gates green after clearing the clippy backlog and replacing the ldm fill-registration sampler with a deterministic counter.