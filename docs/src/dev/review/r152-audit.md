# R152 audit: dfast selectAddr admission and compare-step census

Scope: the round's merged code at base `8b5b2e13` — `8135cab5` (the dfast long probe's `selectAddr` admission and `far_screen::twin_chunk` trim) and `e59dd943` (`scan_census`'s descent-step counters) — read against the encoder invariants and the hardening checklist. One defect was found and fixed in the long probe's hit path, one `undocumented_unsafe_blocks` warning is closed with a SAFETY comment, and the remaining checks hold. The fix is semantically identical: the hit path tests the exact predicate the select used, so the accepted set is unchanged while the pointer-equality reliance is removed.

## Verdicts

| landing | subject | verdict |
|---|---|---|
| `8135cab5` | dfast long probe's `selectAddr` admission | **holed, fixed**: the hit path tested `cand_ptr == valid_ptr` instead of `idx < ip_idx`, so a wrapping pointer coincidence with the dummy could admit an invalid index |
| `8135cab5` | `far_screen::twin_chunk` local count and early return | clean: the boolean matches the old group-boundary check, and the only callers discard the count and table on `true` |
| `e59dd943` | `census::step` counters | clean: feature-gated, relaxed atomics, reported and reset with the existing counters |

## `8135cab5`: the asm admission select

The x86-64 select constrains its operands correctly. AT&T `cmpl {ip:e}, {idx:e}` computes `idx - ip` and sets CF when `idx < ip`, so `cmovae {d}, {p}` moves the dummy exactly when `idx >= ip`; `{idx}` and `{win}` are 64-bit `leaq` base/index registers (`idx as usize`), while the compare uses the 32-bit subregisters. Rust's `out(reg)` is early-clobber (the compiler rejects an explicit `out`/`in` register conflict), so the output `p` cannot overlap `idx`, `ip`, `win` or `d`, and `leaq` computes an address without dereferencing it. `load_candidate_u64`'s `movq` reads only the selected address and carries no `pure`/`nomem` option, so LLVM keeps it after the select and out of the hit branch.

The bounds are the pre-existing entry-domain ones. `idx = entry - lo` wraps above `ip` for the empty sentinel (`2^32 - lo`), previous-cycle entries and entries past the scan position, so the select sends every invalid index to the 8-byte static `DFAST_DUMMY`; the debug assert `win_base + block_len + max_window + 1 < 2^32` keeps `lo + block_len + max_window` inside `u32` and makes `max_window_u32 = max_window as u32` lossless. On an admitted index `idx < ip_idx <= limit_idx`, so `idx + 8 <= win.len()` and the word read is inside the window; the dummy is an 8-byte read-only allocation with byte alignment, which the unaligned `movq` tolerates. The window bar `idx.wrapping_add(max_window_u32) >= ip_idx` is equivalent to the old `idx + (max_window + 1) > ip_idx` with no wrap under the same assert, on the long probe and both short-probe sites. The non-x86-64 path is the portable `if idx < ip` select plus `load_le64`, which byte-swaps on big-endian so the word still matches `read8`/`v0`; x86-64 is little-endian. `unsafe_op_in_unsafe_fn` is honored: `load_candidate_u64` wraps its asm and load in explicit `unsafe` blocks with SAFETY comments.

**Defect and fix.** The hit path checked `cand_ptr == valid_ptr` with `valid_ptr = win.as_ptr().wrapping_add(idx as usize)`. That is only a proxy for `idx < ip_idx`: for an invalid index it holds when `win + idx` equals the dummy's address, which requires the dummy to sit within `u32` range above `win` (possible when the window slice points into a caller's static data below the crate's rodata) and an entry resolving to that exact offset (previous-epoch entries can supply arbitrary `u32` values). The hit path then passed the window bar and ramp checks with `cand = idx as usize` out of the window, into `extend_match`. The hit path now tests `idx < ip_idx as u32` directly, the predicate the select itself used, so the accepted set is identical on every valid run and no pointer coincidence can widen it. The `DFAST_DUMMY` comment no longer claims its bytes can never match a window word; the hit path rejects them by admission, not by their value. Clippy's `undocumented_unsafe_blocks` warning on `select_candidate_ptr` is closed with a SAFETY comment stating the asm's register-only arithmetic and distinct operands.

## `8135cab5`: `far_screen::twin_chunk`

The local `count` shadows the old in-place `*twins` increments, and every exit writes it back: the `true` returns set `*twins = count` before returning, and the chunk's end sets `*twins = count` before `false`. The new early returns fire on the increment that reaches `TWIN_ACCEPT`, so `*twins` on `true` is `512` where the old group-end check could leave up to three extra increments; `twin_scan` is the only caller, returns immediately on `true` for both the opening and the inward walk, and never reads the count afterwards, so the difference is unobservable. On the `false` path every position is walked and the count is written before the opening's `twins < REJECT_TWINS` test, so the reject boundary is unchanged. The table state left by an early `true` return is discarded with the caller's return, and the screen has no pooled state; the result is a pure function of the head bytes. `get_unchecked(i..)` is guarded by `i + 4 <= hi <= head.len()`, and `gear4` reads only `w[0..4]`.

## `e59dd943`: `census::step`

`census` is declared under `#[cfg(feature = "scan_census")]` in `match_generator/mod.rs`, and both `dubt.rs` call blocks are gated the same way; `scan_census = ["std"]` is absent from the default feature set, so default builds contain no counters or `step` code. The five counter arrays use the module's `Ordering::Relaxed` atomics, `STEP_CLASSES` derives from the `StepClass` discriminants and `STEP_N` from `CMP_SITES`, `report` prints the `Sort` and `Descent` first/later rows and then resets all five arrays in the existing reset chain; the unused `Rep` step slots are still zeroed. `if step == 0` selects `First` and `step` resets per descent in both `insert_dubt1` and `find_best_inner`; the census output is not part of the encoder contract and no default-build path reads it.

## Gates

| gate | result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --workspace --all-targets -j 4` | exit 0; 4 pre-existing lib warnings (`ldm.rs`, `encoder_mt.rs`), new `undocumented_unsafe_blocks` gone |
| `cargo clippy -p zstdx --no-default-features --all-targets -j 4` | exit 0; 2 pre-existing warnings (`mod.rs` unused import, `ldm.rs` pointer cast) |
| `cargo clippy -p zstdx --features scan_census --all-targets -j 4` | exit 0; same 4 pre-existing lib warnings |
| `cargo test -p zstdx -j 4` | 647 lib + 2 + 1 ignored + 14 + 25 doctests pass |
| `cargo test --profile paranoid -p zstdx -j 4` | 647 lib + 2 + 1 ignored + 14 + 25 doctests pass |
| `cargo test -p zstdx --no-default-features -j 4` | 341 lib + 2 + 0 + 0 + 23 doctests pass |
| `todograph doctor --dir <worktree>` | exit 0 |

## Commits

- fix(dfast): recheck the long probe's admission bound in the hit path

## Open items

None for the checked landings. The long and short probes' remaining branch cost is the refused all-probe form recorded in [negative/matchers.md](../negative/matchers.md); the census split is measurement-only and carries no encoder contract.
