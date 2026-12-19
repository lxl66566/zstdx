# Build and cargo


- Build-to-build A/B runs back-to-back on the same machine through the tourbillon targets (`cargo bench -p zstdx-bench --bench micro|lanes -- --compare-bin <base-bench-binary>` or the target's in-process pairs), never an ad-hoc binary swap or shell pair loop. After a rebuild or base-binary swap, `target/` is not rebuilt automatically; one session spent half a day objdump-ing a stale BASE binary while asking why BMI2 was missing.
## Shared stash stack

All worktrees push onto one `refs/stash`, so a `git stash pop` after any delay can restore and drop another session's WIP; this was observed live. Verify the top entry with `git stash show --stat`. On a wrong pop the dropped commit usually still exists and `git stash store <sha>` re-registers it. For worktree-local parking, prefer scratch commits on the branch with `git add -A && git commit -m wip` and reset later.
## Gitignored AGENTS.md is absent from fresh worktrees

`AGENTS.md` is ignored and untracked, so a fresh worktree carries no copy and a session starting by reading it dies. Copy the main checkout's file into a new worktree before handing it over; the ignore rule keeps the worktree clean.
## The todograph MCP writes the main worktree

The todograph server holds the main worktree root, so an item update issued from a lane's worktree lands in main's `.agents/todograph/` instead of the lane. A lane files and folds items through the MCP and leaves them to the manager's fold commits; it does not re-file them by hand in its own commit. Confirm landed state by reading main's file, not the lane's.
## Per-package cargo binaries

`cargo build -p zstdx` does not refresh `target/release/zstdx-bench`, so rebuild the bench binary after every edit; a ratio run once showed byte-identical output from a stale binary.
## No-default caching illusion

`cargo build --no-default-features` recompiles examples as no-std and overwrites the default build under `target/release`, with AVX-512 kernels cfg'd out and xxhash gone, invalidating later measurements. Rebuild default and verify with `nm ... | grep <kernel symbol>`. The no-default check must carry `-p zstdx` because a root build lets the CLI bring the hash feature back (examples have since moved out, so that risk is gone).
## Cargo test's piped exit code

With `cargo test | tail`, a cargo failure is swallowed by the `&&` chain while the success marker prints. The gate must persist to disk and check both exit code and FAILED count; `2>&1 | tail -N` truncates the output file and wastes a re-run.
## The debug test suite is mandatory

A green release suite does not mean a bug-free tree. If the suite seems hung, suspect a poisoned thread pool first: an MT worker panic makes the join wait forever (once 17 minutes of zero output). Localize with `--test-threads 1` and by running the test binary directly. A suite dying on `signal: 15, SIGTERM` with all visible results ok is the host's `earlyoom -m5,3`, not the code; the paranoid profile's parallel MT tests each pool 256 MiB buffers and are the usual victim. Rerun at `--test-threads=1` (finished 570 lib tests in 68 s); since R116 `tests::mem_gate` bounds the suite's peak (see [testing](../../testing.md)).

- Running the test binary directly needs the crate root; 13 corpus tests use relative paths.
- The bench corpus is an untracked generated artifact, so copy it before benching in a worktree.
- Delete debug panic and eprintln instrumentation before committing; an eprintln under `#[cfg(feature="std")]` compiles into release with default features.
- On this repo's git version, `git stash push --staged` only copies without restoring the scene; split atomic commits with `git restore --staged` plus `git commit <path>`.
- `cargo fmt` touches historically unformatted files; run `git checkout --` on unrelated files before committing.
## Un-CI'd configuration drifts

`--no-default-features` drifted uncompilable across two optimization rounds when every agent checked default features only; a one-line `cargo check --no-default-features` catches it. `--all-features` is the same trap on the lint side: `#[cfg(any(test, feature = "fuzz_exports"))]` huff0 helpers sat as invisible dead code, and a `#[cfg(feature = "dict_builder")]`-only import warned only on default builds. The lint gate is `cargo clippy --workspace --all-targets --all-features` plus a default-features pass, now CI-enforced through `.github/workflows/lint.yml` with `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets` and `cargo clippy -p zstdx --no-default-features --all-targets`. Clippy also drifted on 2026-10-24 when a newer toolchain fired `manual_div_ceil` and `manual_ilog2` on old helpers; re-read gate output after toolchain updates.
## A round gate needs the box, and /tmp is RAM

`/tmp` is tmpfs, so dump directories, base-tree copies and bench binaries there are resident memory. Running a gate beside three lanes pushed a 13 GB box past its ceiling and systemd-oomd killed processes, reading as a gate failure with no failing assertion (`signal: 9, SIGKILL`). Cap each lane's cargo at `-j 4`, pass `dump --parallel 1` or `2`, delete a dump directory with its literal path once its diff is recorded, and keep two lanes as the concurrency limit. The round gate runs with no lane building or measuring, one dump pair at a time: base dump, new dump, `diff -r`, then `rm -rf` both literal paths. `dump --stream --all-levels` alone is 1.4 to 1.7 GB per side. The harness also spills command output past about 50 KB into a `/tmp` file; a progress line per frame can leave a 925 MB spill per side. Write artifacts and logs to real disk (`/root/programs/fork/zstdx-targets/<round>-out/`), redirect heavy commands there, and print verdicts with `tail`; progress-per-frame output must never reach the tool's stdout.
## kache's held floor makes its size cap unenforceable

kache restores artifacts into `target/` by reflink/hardlink/copy and counts every blob a live `target/` links as held; eviction can only reclaim private bytes, so removing merged worktrees is the release path. On this box lane targets' held bytes passed `local_max_size` (150 GiB) while the daemon logged "periodic GC: size pass not due" at INFO for twelve days; `kache stats` shows the split and `kache doctor` reports nothing about an unenforceable cap. `kache clean -y --cache` clears the index only; physical deletion follows the daemon's next GC, so restart it and let reconciliation run. Parallel lanes multiply all three terms; two lanes is the useful limit.
