---
id: dll-payload-pin
description: "The gen_big dll payload tracks the system generation: its content has no fingerprint and our best row moves 1.6x on it while libzstd stays flat"
status: done
priority: 2
type: task
tags: [bench, measurement]
created_at: 2026-12-12T16:40:33.463881401Z
updated_at: 2026-12-15T18:58:01.985904279Z
done_at: 2026-12-15T18:58:01.985904279Z
---
Item: the dll payload's content.

`bench/gen_big.sh` concatenates whatever ELF binaries the current `/run/current-system` carries, in `find` order, and nothing records or pins the result: the corpus fingerprint in `ratio`'s header covers `bench/corpus` only.

State: measured in R140. On one payload (dll100.raw md5 `153849be1a1a8863bd59683835330fd9`) the dll100 best stream-mt8 cell reads 33 MiB/s for us against zstdmt's 81, while the R139 grid at 19,554,291 B recorded 53 against 82. libzstd's own reading is flat across the two payloads, so the drift is our best row's twin-dense compare class moving with the payload's head rather than the tree moving. dll32 is generated as a prefix of dll100, so the same drift lands on the dll32 cells: dll32.best.stream-mt8 reads 11 MiB/s here against the recorded 80.

Next slice: print a payload hash beside the dll cells' sizes the way the corpus fingerprint rides the ratio header, so a cross-round dll quote carries its payload. Pinning the payload itself is the other form and needs a size decision.

Evidence: docs/src/dev/negative/mt-stream.md (R140 entry), docs/src/dev/bench/r139-targets.md.
## Landed: the payload fingerprint line

`matrix` and `files` print one `# payload: <name> <bytes>, fingerprint <hex>` line per payload file under their header, the same FNV-1a fold as `ratio`'s corpus line (`corpus::Fingerprint`). The fold covers the file as stored, so a dll decode cell's quote carries the frame it read and an encode cell's the raw file. `files` carries the `files-dll` MT-decode scaling row, which is a dll quote outside `--file`. The line is a comment header, so every numeric column stays put.

`bench/gen_big.sh` also rebuilds a `.zst` variant older than the raw: rewriting the raw bumps its mtime, and a stale variant paired a decode cell with another generation's frames.

Evidence: `matrix --mode dec-st --file bench/big/dll100.zst3` heads with `# payload: dll100.zst3 32860974, fingerprint 060a13686c0491b7`, `--file bench/big/dll100.raw` with `# payload: dll100.raw 104857600, fingerprint 5ef484e5138aa800`, `files --threads 2 bench/big/dll100.zst3` with the former. Recorded in docs/src/dev/bench/methodology.md and the bench Readme.

## Remaining: pinning the payload itself

The payload concatenates 74 ELF files, the first 73 whole (98,547,657 B) plus a prefix of the 74th to the 100 MiB cap. Two pinned forms are priced:

- Check in the payload: 229,316,902 B for dll100.raw and its four `.zst` variants, 33,554,432 B for dll32.raw, about 250 MiB of tracked bytes. Reproduces bit-exactly on any host.
- Track a manifest of the 74 `/nix/store` paths with their sha256, about 7 KB. The concatenation is then bit-exact on any Nix host whose binary cache serves that closure, and the non-NixOS `find` root caveat stands as today. It pins the recipe rather than the bytes a host carries, so the script owes a loud manifest-version error.

Neither form is measured work; both wait on the operator's size decision. The fingerprint line is what makes either checkable, and it already turns the R140 drift into a recorded fact: the recorded R139 dll100.zst3 was 19,554,291 B against 32,860,974 B here.
## R151 landing (2026-12-15)

The payload is pinned in `8ea761b8`. `bench/gen_big.sh` generates `bench/big/dll100.raw` and its 32 MiB prefix `dll32.raw` from `bench/gen_dll_pin.py` with integer splitmix64 draws, a fixed literal table and no host inputs. The pinned SHA-256 values are `ee6483c7b25dab5dd0515747d338d1f3d61d538405e05406e45c8933bbf2207b` for `dll100.raw` and `21e5a1e3f9a45cdd3215700f5812c254a06e1575c1a51747074f283323408713` for `dll32.raw`. The fingerprint line and the generator record live in `docs/src/dev/bench/dll-payload.md`; cross-round dll quotes now carry the pinned payload identity.
