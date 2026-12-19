---
id: rel-090-deps
description: "Release v0.9.0: upgrade every dependency to its latest release"
status: done
priority: 1
type: task
tags: [release]
assignee: zcode-release
created_at: 2026-12-19T17:02:23.863596119Z
updated_at: 2026-12-19T17:02:23.905257007Z
done_at: 2026-12-19T17:02:23.905257007Z
---
cargo update within requirements; gungraun 0.19.4 -> 0.20.1 manifests verified on stable 1.100.1 and nightly 1.102.0. The lockfiles are gitignored.2026-12-19: cargo update moved 12 packages within requirements plus gungraun 0.19.4 -> 0.20.1; stable 1.100.1 and nightly benches build clean.