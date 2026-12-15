---
id: nostd-ldm-fill-cfg-break
description: "The no_std gate broke on the R140 gated LDM fill deferral: the fed getter was std-gated, the split-fill test was not"
status: done
priority: 3
done_at: 2026-12-13T06:40:10.607995Z
type: task
tags: [build, cfg, testing]
created_at: 2026-12-13T06:36:15.943270749Z
updated_at: 2026-12-13T06:40:10.607995Z
---

Found by R141's gate run. `cargo test -p zstdx --no-default-features` fails with four errors: `no method named fed` at `match_generator/mod.rs:2290` (`adopt_window`'s deferred-span flush) and `match_generator/mod.rs:5341` (`ldm_fill_through`), plus two `no method named snapshot` at `ldm.rs:1719` in `union_fill_matches_split_fills`. `LdmState::fed` and `LdmState::snapshot` are `#[cfg(feature = "std")]`, while their call sites are not.

`git blame` puts all four lines in 312a4c59 ("perf(encoding): defer the LDM fill across gated runs"), which is on main before R141, so the break predates this lane. R140's record quotes 333 no-default-features tests, which is an earlier point of that round.

Landed 2026-12-13: `LdmState::fed` is a pure getter and loses its `std` gate, so `adopt_window`'s deferred-span flush and `ldm_fill_through` compile on both surfaces; the `std`-only `snapshot` reader keeps its gate, so the split-fill test carries `#[cfg(feature = "std")]`. `cargo test -p zstdx --no-default-features` reads 336 lib tests and the 23 doctests green.