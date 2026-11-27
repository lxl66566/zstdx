---
id: ci-i686-deep-band-oom
description: "i686 cross CI fails: deep_band_open_stream_past_the_buffer_cap exhausts the 32-bit address space"
status: done
priority: 1
type: task
tags: [ci, test, memory, stream, mt]
assignee: main-session
created_at: 2026-11-28T13:44:31.263031754Z
updated_at: 2026-11-28T14:08:53.899868908Z
done_at: 2026-11-28T14:08:53.899868908Z
---
# Problem

cross.yml's i686 job (paranoid profile, qemu-user, `--test-threads=1`) aborts with
`memory allocation of N bytes failed` (SIGABRT, the alloc-failure abort) while running
`stream::tests::mt_dict::deep_band_open_stream_past_the_buffer_cap`.

- Run 45884775047 (b5fe6672): failed alloc 536870912 (512 MiB).
- Run 46103346043 (0828ecc): failed alloc 268435456 (256 MiB).

# Analysis

Regression window: last green cross run at 5219e03b (2026-11-25), first red at
b5fe6672 (2026-11-26). The commits between are 869ecf05 (pledged windowed capture
band) and 1f524b03 (reach-band shared strip build for the balanced row's MT jobs),
which widened the open deep-row stream's per-job strip to the full window.

The test's solo peak components (all live inside one process; serial test run so
the mem gate cannot help mid-test):

- fixture: 264 MiB (`deep_band_far_fixture(264 MiB, 5 MiB)`);
- each encode pass rides the accumulate buffer up to `BUF_CAP_MAX` = 256 MiB, and
  the open deep-row strip spans the full 256 MiB window (the regression's addition);
- the windowed prefill's 64 MiB retention stays live per armed pass;
- decode output for 264 MiB content: the destination Vec grows past the cap by
  doubling (256 -> 512 MiB is the observed 512 MiB alloc-failure size);
- per-thread pooled buffers retained for the whole test (`BUF_POOL_KEEP_MAX` =
  `BUF_CAP_MAX`, depth 2), plus the worker-state pool across up to 8 workers.

Sum comfortably exceeds the ~3 GiB user address space of a 32-bit process. On
64-bit hosts this is a few GiB and fine (x86_64/aarch64 CI and the 13.7 GiB local
gate pass); the mem-gate's `release_pinned_pools` only runs at lease drop, and the
allocation failure aborts the whole run so the tests after this one never execute
on i686.

Production code needs no change: the 256 MiB cap is legal on 32-bit (it is an
upper bound reached only for long streams); only this test's combined peak (its
purpose is crossing the cap) does not fit the address space. Same treatment as
the hugepage.rs 32-bit counterpart note ("the 3 GiB user space has no spare TiB")
and the parity.rs 32-bit verdict.

# Fix

`#[cfg_attr(target_pointer_width = "32", ignore = "the cap-scale peak (264 MiB
fixture + full-window strip + 512 MiB decode growth + pooled retention) exceeds
the 32-bit address space")]` on the test, with a comment stating the geometry.

# Verification

Reproduce locally with qemu-user (no admin needed on the CI side): build the lib
test binary for i686-unknown-linux-gnu (32-bit linker via nix `pkgsi686Linux.gcc`
or equivalent), run the affected stream tests under qemu-i686 `--test-threads=1`,
confirm the OOM abort before the fix and a green suite after. Then run the full
lib suite once under qemu to confirm no other test inherits the overflow.