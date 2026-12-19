# R155 audit: the merged landings and the round integration gates

Scope: the merged R155 landings on branch `r155-i` at `41e1531b` — `cebd7cc9` (aliased-ring refusal record), `964c9f8f` (open btlazy stream pinned grids), `7b0d530a` (open row tail shared strip), `f0534c87` (fast open capture seed-scan skip) and `41e1531b` (fast/dfast dictionary match-table attach) — read against the encoder invariants and the hardening checklist. This pass checks the auto-merged cherry-picks, cross-lane interactions, table and coordinate invariants, snapshot/pool contracts, poison walls, unsafe blocks, cross-target cfg and the doc/todograph records. The merged-tree behavior matches the union of the four lane candidate binaries; the audit fixes land in `cfc8eaa8`.

## Verdicts

| landing | subject | verdict |
|---|---|---|
| `cebd7cc9` | aliased-ring refusal docs | clean: the record matches the R137 refusal lineage, the references resolve and `todograph doctor` is clean |
| `964c9f8f` | open btlazy stream pinned grids | clean: the two planner rules touch only the btlazy rows, the removed ramp has no remaining references and the moved frames match the lane candidate hashes; two recorded byte counts are corrected |
| `7b0d530a` | open row tail shared strip | **holed, fixed**: the shared build, snapshot ownership and frame-absolute views hold, but the finish drain's undemanded poison wait relocked the gate monitor while holding its guard; the deadlock is fixed and pinned, and the lane's +249 B record is corrected to +245 B |
| `f0534c87` | fast open capture seed-scan skip | clean: the adopted arm keeps the gate replay and its LDM walk already indexes the far class; the moved dll frames match the lane candidate hashes |
| `41e1531b` | fast/dfast dictionary match-table attach | clean: the tag domain, stale-slot fallback, materialize merge and pooled restore sequencing hold on the full fixture sweep; non-std and clippy warnings are cleared and the pooled stream test is extended |

## `cebd7cc9`: the aliased-ring refusal

The record matches the built form it prices (`r155-c-ring.patch`, latch set, the 400 MiB payload, the 256/512 MiB laps, the release/no-release peak table); the R137 predecessor and its reopen conditions stay consistent. No code changes, so the byte gates are unaffected. `todograph doctor --dir /root/programs/fork/zstdx-r155-i` exits 0 after the R155 records and the audit edits.

## `964c9f8f`: the open btlazy stream grids

`resolve_bt_domain` computes the head sample once and leaves the non-btlazy rows at the early return. The fixed/pledged branch keeps the old `job_size_for_level` resolution including the deep verdict; a `Fixed` grid without a pledge returns unchanged. The new `Growing` arm re-grids only when the class is `Dense`, the 4 MiB screen is twin-dense, and the deep band is off, so the deep open arm still resolves at its staging span; its `deep_open_subject` still requires `Growing`, and `resolve_deep_ldm` now lands on the same `Fixed(btlazy_job_size(overlap))` as the pledged and bulk entries. The opening `self.overlap = strip` remains ahead of both. `JobGrid::Deep`, `deep_body_step` and `deep_head_end` are removed with no remaining references in code or tests; the two replacement pins cover the twin-dense Dense pin and the deep-band pinned re-grid, and the pooled deep-head test keeps its in-process sequence.

Merged-tree bytes: the 98-frame bulk dump diffs empty. `dump --stream --levels 13,14,15 --workers 4`, `--workers 8` and `--workers 16` each move only `text.raw.stream-mt{4,8,16}.l{13,14,15}.zst` (3 frames per worker count, 84 frames per grid); the merged frames hash-match the lane D `dump-stream-w{4,8}` candidate artifacts (`l13` text 620,925 to 620,812 B, `l14` 615,104 to 614,945 B, `l15` 612,819 to 612,686 B; the open l13 frame is now worker-independent and equal across w4/w8/w16). The perf record's text l14/l15 shrink figures are corrected from 162/136 to 159/133 B.

## `7b0d530a`: the open row tail's shared strip

The arming predicate is restricted to the unpledged growing finish tail in the far-dead row-storage class with no dictionary, capture, deep or feed engagement, at least two adopters and the copy-price bar. The builder is prepared through `prepare_job_state` on a pooled state with the frame head sample and `FarDead` arming, and `fill_row_strip_shared_build` -> `fill_window_grid(Strip, Snapshot)` clears the table and `row_heads` before its stride-3 fill. The segment resume `(from - HASH_READ).div_ceil(stride) * stride` is the first grid index a from-scratch fill of the longer prefix takes for both stride 3 and 4; the existing incremental-prefix pin runs at stride 4 and the new stream grid confirms the stride-3 stream results. The snapshot handoff moves owned `RowStripTables` pairs through the existing spare filter (length and row-head length checked), the builder's last boundary uses `publish_row_strip_snapshot_move`, and `finish_shared_row` keeps at most one spare in `SHARED_ROW_SPARE`; an all-gated frame builds nothing and a poison or drop aborts the gate.

The adopter view starts at offset zero with `buf_base == 0`, so the snapshot's frame-absolute entries resolve against the job's `adopt_window`; `strip_lo = 0` gives `first = start` and the same stock `[start - reach, start)` gate replay and seed scan after adoption. `post_job` sends the gate to every job after job zero, matching the gate's `adopters` count. No new unsafe block lands; the posting-scope `DeferredStrip` pointer contract is unchanged and the gate `Arc` outlives every job.

**Fix.** `wait_shared_row_demand` held the `share` mutex guard and called `StreamRowGate::abort()`, which locks the same non-reentrant monitor again. A worker poison observed while the finish drain was parked on an undemanded shared-row build would deadlock instead of aborting the gate and waking adopters. The branch now sets `g.aborted` under the held guard, drops it, and notifies; `shared_row_demand_wait_aborts_on_poison` pins the poison path with a 10 s watchdog. The shipped poison/abort paths still run under the existing settle and `Drop` hooks.

Bytes: the level-9 stream w4/w8 dumps match lane B's recorded three-frame set byte-for-byte against the lane candidate artifacts: w4 `textreal.raw.stream-mt4.l9.zst` 10,403,981 to 10,404,226 B (+245 B), w8 `jsonreal.raw.stream-mt8.l9.zst` 2,835,726 to 2,835,503 B (-223 B) and `textreal.raw.stream-mt8.l9.zst` 10,411,142 to 10,411,284 B (+142 B). The not-recorded w16 grid moves the same two shapes (jsonreal 2,837,902 to 2,837,644 B, textreal 10,419,296 to 10,420,387 B); that is the same row-tail class, not a new behavior. All single-threaded, pledged and other-shape cells and the 98-frame bulk dump are byte-identical. The perf record and todograph notes are corrected to +245 B and to the actual section heading.

## `f0534c87`: the fast open capture's seed scan

`windowed_ldm_gate` keeps the LDM flag resets, uniform scan and `seed_gate_probe`; `windowed_ldm_scans` adds the `acquire_seed` walk only for the stock windowed path. `windowed_ldm_adopted` runs the gate replay alone, which is sound because the shared prefix walk already indexes the armed far class and the incompressibility gate still needs the window history; the new `adopted_prefix_skips_the_seed_scan` fixture pins the zero seed offset with an equal probe table. The full seed scan remains on the cold and unadopted paths.

Merged-tree bytes: `emitframe --stream` on dll32/dll100/dll400 at the armed rows reproduces the lane A deltas exactly (`dll100` l1 w4/w8 24,083,464 to 24,083,857 B, +393; `dll32` l1 w8 5,433,776 to 5,434,166 B, +390; `dll400` l1 w8 88,485,079 to 88,485,658 B, +579; `dll100` l3 w8 +1 B; `dll32` l3 w8 +4 B) and the moved frame hashes match the lane A `emit-gate` candidate. Corpus stream levels 1-3 at w4/w8 diff empty.

## `41e1531b`: the fast/dfast dictionary match-table attach

`dict_attach_ok` is a pure projection of the seeding's resolved shape/params/row, carried in `DictSeedKey` and checked by `seed_key_mirror_ok`, so a capture and its restores cannot cross representations. The payload table writes all carry the generation bias through `insert_at`/`put_both`/`TableEmit::emit::<ATTACH>`/`DfastEmit::entry_base`; the dictionary handles are read-only `ReadTableHandle`s into the `Arc<DictMatchTables>` held by the driver for the whole scan, with masked slots and the exact table lengths checked at construction (`debug_assert`). The stale test `entry <= tag` is exact because `pack_pos` is injective and the restore advances the tag to `old_tag + prev_pos + 1` with the `ATTACH_SPAN_MAX + MAX_BLOCK_SIZE + 2` headroom checked against `u32::MAX`, clearing and restarting on overflow. A live payload entry shadows the dictionary slot even when out of reach on both the fast and dfast probes, matching single-tree newest-wins; the dictionary fallback resolves in the unbiased `lo` coordinate. `materialize_dict_attach` merges live entries over the dictionary half under the same geometry and falls back to `HeadTables::restore` on a geometry change, preserving the single-tree residue on plain reset and past-span streams; `fill_window_grid` materializes before any non-dictionary fill, and the epoch rollover drops the attach before clearing (unreachable while attached within the span bound). `same_seeded_state` accounts for the attached half and treats only entries above the tag as live. No new poison wall applies: the read-only snapshot is exactly sized, the payload table is exactly sized, and no initialized slack is exposed. `ReadTableHandle` is the one new unsafe read path and its slice stays alive for the handle's use.

The attach gate leaves chain, row, BtLazy and opt rows and unpledged streams on the seed-image copy, as the open `r154-p-dict-table-restore-floor` row records. The dictionary fixture sweep against the e1cb1c68 base reads 1,976 cells and 216 streaming cells with zero mismatches. The unit pins cover capture/repeated restore/single-tree residue/re-attach, overflow clear and the gate shapes; `dict_attach_stream_pledged_byte_identity` is extended with a repeated attached restore and a plain stream interlude on the pooled stream core.

**Fix.** The landing's non-std surface emitted six dead-code warnings (`ATTACH_SPAN_MAX`, the two payload bars, `ReadTableHandle::of_slice`, `DictMatchTables` fields and methods) and the no-default clippy run warned about `dict_attach_tables`' unused `self`; the std-only items are now gated and the dead-code/unused-self lints are cfg-scoped. `start_matching_codes_inner`'s grown dispatch carries `#[allow(clippy::too_many_lines)]` like the parse loops. No generated code changes.

## Merged-tree integration

The five landings form a linear history; the A/B/E cherry-picks auto-merged with the `match_generator/mod.rs` resolution preserving every side: A's `windowed_ldm_gate`/`windowed_ldm_scans`/`windowed_ldm_adopted` split, B's `fill_window_grid` `snapshot_stride` argument threaded through every fill caller and the shared-build signatures, and E's attach fields/methods, materialize call sites, attach dispatch and `insert_at`/`put_both` bias plumbing. No hunks were lost, no duplicate R155 doc sections remain, docs links resolve, and no conflict markers are left in the R155 changes. A pre-existing set of git conflict markers in `docs/src/dev/review/r154-audit.md` and a stray diff3 marker line in `docs/src/dev/negative/matchers.md` were stripped.

The lanes are behaviorally disjoint: B requires `Row` storage, `FarDead` arming, no dictionary/capture/feed and the `Growing` grid; A only arms the fast-row capture (`JobSpf::FastPrefix`/`WindowedAdopted`); D only re-grids the btlazy rows and removes the `Deep` lattice; E only attaches on the fast/dfast dictionary rows. The stream shared-row arm's `Row`/non-dict gates exclude D's btlazy re-grid and E's dictionary rows; A's fast capture never reaches the row tail; B's `Growing` gate excludes D's re-gridded dense fixed grid. The merged dump sweeps show the moved set is exactly the union of the lane sets: A's dll fast/dfast stream frames, B's graded l9 row-tail frames and D's text l13-15 open frames, with C and E byte-neutral.

## Gates

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo test -p zstdx -j 4` | 676 lib + 2 `decoder_alloc` + 14 `mt_piece_decode` + 25 doctests pass; `giant_stream` 1 ignored |
| `cargo test --release -p zstdx -j 4` | 671 lib + 2 `decoder_alloc` + 14 `mt_piece_decode` + 25 doctests pass; `giant_stream` 1 ignored; one pre-existing `decoding/mt.rs` `unused_mut` warning |
| `cargo test --profile paranoid -p zstdx -j 4` | final rerun 676 lib + 2 + 14 + 25 doctests pass; an earlier final-tree pass hit the recorded `encoding::ldm::tests::the_fill_registration_spans_the_scan` scheduler flake (675 pass; solo rerun 1/1 pass) |
| `cargo test -p zstdx --no-default-features -j 4` | 352 lib + 2 `decoder_alloc` + 23 doctests pass; only the pre-existing `decoding/flat_buffer.rs` `end_abs` warning |
| `cargo clippy --workspace --all-targets -j 4` | exit 0; no R155 warning; the pre-existing warnings in decoding, ldm, params, parse_chain, huff0 and test modules remain |
| `cargo clippy -p zstdx --no-default-features --all-targets -j 4` | exit 0; no R155 warning; pre-existing warnings only |
| `cargo check -p zstdx --target s390x-unknown-linux-gnu \| aarch64-unknown-linux-gnu \| i686-unknown-linux-gnu \| x86_64-pc-windows-gnu \| x86_64-apple-darwin` | exit 0 each, no warnings |
| `zstdx-bench dump --all-levels --parallel 4` vs base built from `e1cb1c68` | 98/98 frames; `diff -rq` empty |
| stream targeted grids vs base (`--levels 1,3,2,4,5,6,7,8,10,11,12` w4/w8; `--levels 9` w4/w8/w16; `--levels 13,14,15` w4/w8/w16) | l1-3, l2, l4-8 and l10-12 grids diff empty; l9 moves the two B shapes at w8/w16 and one at w4 (w4/w8 frames hash-match the B candidate); l13-15 moves only the three text open frames per worker count (hash-match the D candidate); the final lint-attribute-only binary reproduces the l9w8 and l13-15w4 moved sets; the full 392-frame stream dump was not run under shared-lock contention |
| `emitframe --stream` dll32/dll100/dll400 vs base | `dll100` l1 w4/w8 +393 B, `dll32` l1 w8 +390 B, `dll400` l1 w8 +579 B, `dll100` l3 w8 +1 B, `dll32` l3 w8 +4 B; moved frames hash-match the A candidate |
| dictionary `dictprobe` sweep vs base built from `e1cb1c68` | 1,976 + 216 cells; 0 mismatches |
| `todograph doctor --dir /root/programs/fork/zstdx-r155-i` | exit 0 |

## Residual notes

- The full 392-frame stream dump was not run because the machine lock was shared; the targeted grids cover every level any R155 landing touches (1-15) plus the chain controls and w16 on the moved l9/l13-15 bands. The opt stream levels 16-22 are untouched by these landings and the 98-frame bulk dump covers every level single-threaded.
- The merged tree moves B's l9 row-tail frames at w16 as well as the recorded w4/w8 grids (jsonreal and textreal); the mechanism is the same row-tail share, and the lane record only claimed the w4/w8 dumps.
- The attach representation stays per pooled state, and chain/row/BtLazy/opt table copies remain open on `r154-p-dict-table-restore-floor`; the remaining perf rows (`r155-b-row-tail-share-delay`, `r139-dll-stream-mt-wall`, `mt-deep-head-ramp-bulk`, `mt-shared-strip-cost`, `r146-dll100-best-body-wall`, `fastest-open-capture-grid`, items 33/35/42/43/55) keep their recorded state; `todograph doctor` is clean.
- Pre-existing release/no-default warnings (`decoding/mt.rs` `staging_put` `unused_mut` and `decoding/flat_buffer.rs` `end_abs`) are outside this audit's diff.

## Commits

- `cfc8eaa8` fix(r155): abort the shared-row wait under its guard and clear audit residue
- R155 audit record: `docs/src/dev/review/r155-audit.md` and the `SUMMARY.md` review index entry.
