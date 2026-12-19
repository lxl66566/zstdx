# R152 audit lane 18: reach-band shared row strip prefix snapshots

Scope: landing `8b79b450` at base `4dfb906a`: `SharedStripPublish::snapshots`, `SharedRowStripGate::demand`, `fill_row_strip_shared_segment`, `row_strip_snapshot`, `adopt_row_strip_shared`, and the MT boundary loop. One repo defect fixed: an unquoted `: ` in the rewritten `mt-shared-strip-parallel-fill` description broke YAML; two stale comments corrected. No encoder behavior changes.

## Verdicts and contracts

- `8b79b450`: clean. `SharedStripPublish` is the sole owner of the publish list and `upto` keys; adopters take their own snapshot under the same lock with `swap_remove`; the boundary mapping is bijective, all-gated jobs use `finish_without_demand`, and build panic sets `aborted` under the monitor, notifies all waiters and resumes into `run_caller_builds`. Lock order is one-sided and matches the prefix-build waiters.
- Segment equivalence: resume index `(from - HASH_READ).div_ceil(PREFILL_STRIDE) * PREFILL_STRIDE` is the first grid index a from-scratch fill would take; `incremental_shared_row_fill_matches_from_scratch_prefixes` pins aligned and unaligned cuts over a cycling-head fixture. Global stride-3 grid makes each boundary snapshot depend only on the prefix; adopter keeps stock seed scan and existing LDM/gate/latch setup. Row entries are frame-absolute 24-bit positions bounded by the 16 MiB reach; snapshot storage is immutable, exactly sized, no new unsafe or mutable slack.
- Frontmatter: **holed, fixed** (`0323e5ee` quotes the description); `todograph doctor` exits 0.

## Residuals and gates

Residual notes: an adopter that never demands leaves its snapshot until the frame gate drops (bounded by adopter count); the after-partial-publish panic arm is code-inspection only; synthetic `text` sizes shift with the tree's sources while tree-independent shapes reproduce recorded sizes. Gates: fmt/clippy clean; debug 648, no-default 341, paranoid 648 pass; `dump --levels balanced --workers 8` 7/7, `--all-levels` 98/98, `--stream --all-levels --workers 4` 392/392; `todograph doctor` exit 0. Commits: `0323e5ee`, `9eddbd50`.
