# R155 audit: the merged landings and the round integration gates

Scope: merged R155 landings on `r155-i` at `41e1531b`: `cebd7cc9` (aliased-ring refusal), `964c9f8f` (open btlazy pinned grids), `7b0d530a` (open row-tail shared strip), `f0534c87` (fast open capture seed-scan skip), `41e1531b` (fast/dfast dictionary attach). Auto-merged cherry-picks were checked against the encoder invariants, hardening checklist, cross-target cfg and records; fixes landed in `cfc8eaa8`.

## Verdicts

- `cebd7cc9`: clean. Record matches `r155-c-ring.patch`, latches, payload, laps and peak table; R137 lineage and reopen consistent; `todograph doctor` clean.
- `964c9f8f`: clean. Growing re-grid arms only on Dense 4 MiB twin-dense non-deep runs; `JobGrid::Deep` removed with no references; merged stream grids move only text l13-15 open frames per worker count (`l13` 620,925 to 620,812 B, `l14` 615,104 to 614,945, `l15` 612,819 to 612,686), now worker-independent and hash-matching lane D; l14/l15 shrink figures corrected to 159/133 B.
- `7b0d530a`: **holed, fixed**. Shared build, snapshot ownership and frame-absolute views hold, but `wait_shared_row_demand` relocked the gate monitor while holding its guard on a poison path. The branch now sets `g.aborted` under the held guard, drops it and notifies; `shared_row_demand_wait_aborts_on_poison` pins it with a 10 s watchdog. Merged bytes: w4 textreal l9 10,403,981 to 10,404,226 B (+245 B), w8 jsonreal 2,835,726 to 2,835,503 (-223 B), w8 textreal 10,411,142 to 10,411,284 (+142 B), w16 jsonreal 2,837,902 to 2,837,644 and textreal 10,419,296 to 10,420,387; record corrected to +245 B.
- `f0534c87`: clean. `windowed_ldm_adopted` runs gate replay alone, sound because the shared walk indexes the far class; `adopted_prefix_skips_the_seed_scan` pins zero seed offset. Merged `emitframe --stream` reproduces lane A deltas: dll100 l1 w4/w8 +393 B (24,083,464 to 24,083,857), dll32 l1 w8 +390, dll400 l1 w8 +579, dll100 l3 w8 +1, dll32 l3 w8 +4; moved frames hash-match lane A.
- `41e1531b`: clean. `dict_attach_ok` is pure and mirror-checked; all payload writes carry the tag bias; read-only handles are constructed with checked masked lengths; stale test is exact under injective `pack_pos` and tag overflow clears; `materialize_dict_attach` preserves single-tree residue; no new poison wall. Six non-std/clippy warnings gated or allowed; fixture sweep 1,976 + 216 cells zero mismatches.

## Integration and gates

Five landings form a linear history; A/B/E cherry-picks auto-merged preserving every side. Pre-existing conflict markers in `r154-audit.md` and a stray diff3 line in `negative/matchers.md` were stripped. Behavior is disjoint and the moved dump set is exactly the union of lane sets.

Gates: fmt clean; debug 676 lib plus integrations/doctests, release 671, no-default 352, paranoid 676 (one recorded scheduler flake on an earlier pass, solo green); workspace and no-default clippy exit 0 with pre-existing warnings only; five cross targets clean; bulk dump 98/98; targeted stream grids levels 1-15 diff-empty on untouched bands with moved sets hash-matching candidates; emitframe and dictionary sweeps as above; `todograph doctor` exit 0.

## Residual notes

- The full 392-frame stream dump was not run under shared-lock contention; targeted grids cover every touched level plus chain and w16 controls.
- B's l9 row-tail frames also move at w16 (jsonreal/textreal) by the same mechanism.
- Attach tables stay per pooled state; chain/row/BtLazy/opt copies remain on `r154-p-dict-table-restore-floor`; other perf rows keep their recorded state.
- Pre-existing warnings (`mt.rs` `unused_mut`, `flat_buffer.rs` `end_abs`) are outside the diff.
