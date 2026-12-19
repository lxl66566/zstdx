# R152 audit: dfast selectAddr admission and compare-step census

Scope: merged code at `8b5b2e13`: `8135cab5` (dfast long probe's `selectAddr` admission and `far_screen::twin_chunk` trim) and `e59dd943` (`scan_census` descent-step counters). One defect fixed in the long probe's hit path; one `undocumented_unsafe_blocks` warning closed with a SAFETY comment.

## Verdicts

- `8135cab5` selectAddr admission: **holed, fixed**. The hit path tested `cand_ptr == valid_ptr`, a proxy for `idx < ip_idx` that could match a wrapping pointer coincidence with the 8-byte `DFAST_DUMMY` and pass the window bar with an out-of-window index. The hit path now tests `idx < ip_idx as u32`, the predicate the select itself used; accepted set is unchanged on valid runs. The x86-64 asm constraints hold (AT&T `cmpl` CF, early-clobber output, `leaq` address-only, `movq` reads selected address only); the portable path selects with `load_le64`, byte-swapping on big-endian; the entry-domain assert keeps `lo + block_len + max_window` inside u32. The dummy comment now rejects by admission, not by value.
- `8135cab5` `twin_chunk`: clean. Local `count` writes back on every exit; early `true` returns stop at `TWIN_ACCEPT` and no caller reads the count after `true`; table state is discarded with the return and the screen has no pooled state.
- `e59dd943` `census::step`: clean. Feature-gated under `scan_census` (absent from default), relaxed atomics, reset in the existing chain, unused `Rep` slots zeroed, no encoder contract reads it.

## Gates and commit

fmt clean; clippy workspace, no-default and `scan_census` all exit 0 (pre-existing warnings only); debug/paranoid 647 + integrations + doctests pass; no-default 341 pass; `todograph doctor` exit 0. Commit: fix(dfast) recheck the long probe's admission bound in the hit path. No open items; remaining probe branch cost is refused in [negative/matchers](../negative/matchers.md).
