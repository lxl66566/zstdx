---
id: rel-090-bump
description: "Release v0.9.0: bump the version, check the package list, commit"
status: done
priority: 1
type: task
deps: [rel-090-figures]
tags: [release]
assignee: zcode-release
created_at: 2026-12-19T17:02:23.89658067Z
updated_at: 2026-12-19T19:05:39.091554495Z
done_at: 2026-12-19T19:05:39.091554495Z
---
Workspace version 0.8.0 -> 0.9.0 in Cargo.toml, docs version pointers, cargo package --list verification.
2026-12-20: workspace version 0.8.0 -> 0.9.0 in Cargo.toml for the package and zstdx path-dep requirement; cargo package --list verified for zstdx, zstdx-ffi and zstdx-cli with decodecorpus_files and dict_tests excluded from the lib; cargo metadata and fmt/tombi clean.