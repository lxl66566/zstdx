---
id: ci-windows-timed-fn-flaky
description: "Windows CI fails timed_fn_reports_fastest_and_completes: the test asserts a budget postcondition the reference does not guarantee"
status: done
priority: 1
type: task
tags: [ci, test, bench, cli]
assignee: main-session
created_at: 2026-11-28T13:44:41.095172325Z
updated_at: 2026-11-28T14:08:53.900293542Z
done_at: 2026-11-28T14:08:53.900293542Z
---
# Problem

test.yml's Windows job fails `zstdx-cli::bin/zstdx bench::tests::timed_fn_reports_fastest_and_completes`:

```
thread panicked at crates\zstdx-cli\src\bench.rs:1304:9:
a 1-second budget is spent once a floor-clearing round lands
```

(run 46103346135, job 140850511783; test duration 1.03s, so both rounds ran.)

# Analysis

`bench_timed_fn` is a faithful port of upstream `BMK_benchTimedFn` (benchfn.c:211-255):
it returns once a floor-clearing round lands (loop_ns >= run_budget/2), and the CALLER
loop (`run_bench`, mirroring benchzstd.c's `while (!(compressionDone && decompressionDone))`)
re-invokes until `state.completed()` (time_spent >= time_budget). Upstream guarantees no
more than that: one call can return with the budget unspent.

The TEST asserts `state.completed()` after a single `bench_timed_fn` call. That holds only
when round 1 measures its nominal spin: with a 60 ms spin, round 1 measures ~60 ms, the
estimate sets nbLoops = 1000/60 + 1 = 17, round 2 runs 17 x 60 = 1020 ms, spent = 1080 ms
>= 1000 ms -> completed. But the estimate divides by the MEASURED round-1 time, and a
scheduler overshoot in round 1 deflates nbLoops, so the single call can land under the
budget:

| round-1 measured | nbLoops | spent after round 2 | verdict |
|---|---|---|---|
| 60 ms | 17 | 1080 ms | PASS |
| 66 ms | 16 | 1026 ms | PASS |
| 67 ms | 15 | 967 ms | FAIL |
| 80 ms | 13 | 860 ms | FAIL |

A ~8 ms deschedule inside the 60 ms busy-wait (routine on a loaded Windows CI runner)
produces exactly the observed failure. Linux runners are quiet enough that round 1
measures ~60 ms, which is why only Windows flaked. Production behavior is correct and
faithful (the caller just re-invokes, costing an extra round); the test's assertion is
the only thing wrong.

# Fix

Fix the test to assert the real contract: one call guarantees a floor-clearing round
landed and the fastest run was reported (plus calls >= 2: a below-floor round is
grown), while the phase budget is spent by the caller-shaped re-invocation loop,
exactly like `run_bench`/benchzstd.c. Each `bench_timed_fn` call banks at least
run_time_min (500 ms) of measured time, so the while-loop is deterministic and the
test costs at most one extra round (~1.7 s worst case). No production change; keep
the `zero_budget_reports_the_first_round` test as the clamp coverage.

# Verification

No Windows machine available: validate by reasoning plus the local run of the zstdx-cli
bench tests (the re-invocation loop path is observable on Linux; the noise scenario is
covered because the assertion no longer depends on round-1 accuracy).