---
id: rel-080-bump
description: "Release v0.8.0: bump the version, check the package list, commit"
status: done
priority: 1
type: task
deps: [rel-080-figures]
tags: [release]
assignee: zcode-release
created_at: 2026-12-08T14:49:05.400923086Z
updated_at: 2026-12-08T16:47:55.191067702Z
done_at: 2026-12-08T16:47:55.191067702Z
---
Workspace version 0.7.3 -> 0.8.0 in Cargo.toml (both the package version and the zstdx path-dep requirement), status.md's snapshot line carries the new version and pass date. cargo package --list verified for zstdx, zstdx-ffi and zstdx-cli: the file sets match the manifests, with decodecorpus_files and dict_tests excluded from the lib. Both workspaces check clean at the bumped version. Publishing stays with the owner; the tag push runs the CI gates.