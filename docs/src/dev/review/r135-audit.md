# R135 audit: the round's perf landings against the invariants

Scope: six landings on `r135-j2` at `e7dc10db`: fastest hash accept bar folded into the probe (`fac0f065`), opt MT strip fill bound (`9d5858e0`), LDM fill lane key (`58ca6bcd`), Best far tree domain (`e3ea4662`), narrow-alphabet deep verdict (`e695da63`), ultra seed parse literal reserve (`f898ea64`). Each was byte-gated alone; this pass checks each proof and their combination.

## Verdicts

- `fac0f065`: clean. The fold tests exactly the old bar's bytes (`MIN_ML <= 6`); candidate reads stay inside the position's own read; the gap clamp cannot cap below the bar; `64 - 8 * MIN_ML` const-evaluates at 32 and 16.
- `9d5858e0`: clean. `opt_tree_strip` is `reach.min(1 << bt_log)`; `saturating_sub` floors `bound` in `[base, base + len]` for every strip length. Tail-strip truncations encode byte-identically at 2/4/8 workers; corpus cells reproduce the landing (text l16 mt4 576,716 B). Row 16 was outside the dump ladder; filed `dump-ladder-deep-rows`.
- `58ca6bcd`: **holed, fixed**. The registration ended at the lane decision, so the serial arm ran its multi-millisecond scan uncounted and the burst re-opened the oversubscription the key exists to hold. Both arms now dispatch inside `with_fill_in_flight`, and `fill_serial`/`fill_parallel` assert a live registration; `the_fill_registration_spans_the_scan` fails the old shape. Late registration, panicking fills, nested pools and small-core boxes checked.
- `e3ea4662`: clean. Ring budget equals admission window in all three classes (Far 2^23/2^23, Dense 2^22/2^22, Near 2^12/2^12); `PackedPos` masks are magnitude-invariant; null sentinel stays dead by stored form; `bt_row_domain_geometry_pins_the_ring` pins it.
- `e695da63`: clean. Head sample is pure; dictionary load cancels the pending verdict; MT strip jobs parse unindexed as a ratio residue (+101/+39 B on skewed) rather than a correctness issue; pooled state is per-frame and pinned by `deep_effort_pooled_reuse_is_output_neutral`.
- `f898ea64`: clean. One seed site, reserve covers `span + 8` up to `SEED_SPAN`; stream jobs reserve their own strip length + 8; pinned by `ultra_seed_parse_reserves_its_literal_span` and the paranoid suite.

## Combined-tree gates

`ratio` 120 cells geo-mean **+4.03%** (worst text.opt.bulk-st -0.68%); `dump --all-levels` 42, `--workers 4` 42 and `--stream --all-levels` 168 emit and roundtrip; `parity --cases 2000` PARITY OK (37 oneshot-asymmetry, 16 block-cap); `mtcheck` corpus and big ALL OK; `tierdiff` green; corrupt 64/64/32/32 clean; workspace 623 lib plus integrations pass; no-default 331, release 607, paranoid 612. Clippy clean (landed `reserve_after_initialization` fixed here). The reported dll100 w3/w6 decode failure is the known separate base defect; `mtcheck`'s grid avoids it.

## Residuals

- `dump-ladder-deep-rows`: rows 16/18/20-22 were outside the ladder (closed later).
- `r135-deep-row-mt-strip-head`: narrow MT jobs parse their strip unindexed (open at the time).
- `mt-strip-fill-bound-per-frame`: the one-ring bound is static, so json pays 14 percent wall for text's ring; reopen on a per-frame head statistic.
- The census quoted skewed row 9 at 16,782,193 B; this tree reads 16,782,197 B, so re-read the census before quoting.
