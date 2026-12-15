# Research strategy
## A floor label closes only the forms that were measured


The decode sequence loop was closed as a floor in 2026-11 after every single-change A/B re-rolled its register allocation, and the wholesale port of `ZSTD_decompressSequences_body` then moved the cells 14 to 51 percent in one commit. The R129 encode round repeated the mistake from the other side: the fastest scan's "floor" label steered every lane into scan-edge candidates (deferred events, inline packing, non-match pipeline) while the scan body's registered 2.25x per-event volume against the reference held the actual gap. Six lanes closed the edges and the body stayed untouched.

A floor label is a property of the measured forms, not of the code. Before scheduling lanes against a floor, check whether the reference body itself was ever ported as a unit, and whether the gap survives a reference-compiler differential (see the methodology page). When an after-action review finds a whole untouched component, record the follow-up as a todo item in the same round; conclusions that live only in conversation are lost by the next session.

## A measured win must be captured as a patch

The 2026-12-14 R143 jsonreal lane measured the lazy in-branch mapping as a 4.7 to 5.4 percent stream wall cut at flat bulk and recorded it in prose, then removed its worktree. The next lane could not rebuild it: three dated reconstructions priced the closest spelling at +1.99 to +2.02 percent stream instructions at +2.87 to +3.14 percent bulk, whose wall is a uniform regression, so the recorded win is a codegen accident of one exact source arrangement and the entry is unactionable.

A lane that measures a form and does not land it must leave the diff as a patch file under its target directory, with the binary it measured, and name both in the record. Prose cannot reproduce register allocation.

## A subagent's shell starts in the parent's checkout

A worktree-isolated subagent gets its own worktree, and its first shell command still starts in the parent's directory. Three lanes in one round edited `crates/zstdx` in the main checkout before noticing, so main carried two lanes' experiment arms at once and every timing from that window sampled a mixed tree.

Every lane must print `git rev-parse --show-toplevel` before its first edit and refuse to continue when the answer is the main repository. The manager must check `git status` in main whenever a lane reports a wall number, and revert foreign edits after saving them as patches.
