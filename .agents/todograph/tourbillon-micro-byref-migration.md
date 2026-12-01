---
id: tourbillon-micro-byref-migration
description: replace the Copy-handle workaround in benches/micro.rs with the upstream by-ref API once tourbillon ships it
status: done
priority: 3
type: task
created_at: 2026-12-01T18:13:53.424724759Z
updated_at: 2026-12-01T18:26:44.005276722Z
done_at: 2026-12-01T18:26:44.005276722Z
---
After tourbillon's by-ref-input-passing lands (its todograph, same id): benches/micro.rs carries a hand-rolled workaround for the clone-in-loop problem — shared inputs are Copy handles into static LazyLock corpus data (EncInput/DecInput wrapping &'static [u8]), and the decode arms additionally RefCell-reuse their decoder and output buffers.

Migration: switch the pair registrations to the upstream by-ref forms (routines take &I, setup may stay a plain closure returning the corpus bytes), delete the Copy-handle structs, and re-verify: same --list ids (the history cache must keep pairing the same ids across the fingerprint change, which re-measures arms anyway), gate outputs unchanged, dec/json verdict within noise of the recorded -9.6..-10.2% band. Also revisit whether the decode arms' RefCell reuse should stay (it is a deliberate dec-st bulk semantic, keep it) and update docs/src/dev/bench/tourbillon.md's contract section to name the by-ref API instead of the Copy-handle trick.