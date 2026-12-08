---
id: rel-080-deps
description: "Release v0.8.0: upgrade every dependency to its latest release"
status: done
priority: 1
type: task
tags: [release]
assignee: zcode-release
created_at: 2026-12-08T14:49:05.381982756Z
updated_at: 2026-12-08T14:50:04.505039391Z
done_at: 2026-12-08T14:50:04.493730276Z
---
cargo update moved 16 packages within the existing requirements (anstream, anstyle, cc 1.13, console, getrandom 0.4.4, memchr, pin-project-lite, r-efi 7.2, serde_json). The only manifest change is the direct windows-sys dep of zstdx-cli, 0.61 -> 0.101, whose Win32_Foundation/Win32_Storage_FileSystem features verify by a cargo check on x86_64-pc-windows-msvc. windows-sys 0.61 stays in the tree as a transitive dep of terminal_size. Both workspace lockfiles are gitignored, so the upgrade lands as the manifest bump only.