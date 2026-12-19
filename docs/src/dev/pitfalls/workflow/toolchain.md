# Toolchain and environment
## Python frame parsing

In `(b1<<8)|b2+0x7f00`, `+` binds tighter than `|`. The literals-header size-field bit width is easy to misremember, and `sort -rn` mixed in kernel symbols. Check an analysis tool's field definitions against a known-correct decoder before writing it.

- Background task output should not go through tail or head in pipes. Persist full output to disk, then grep.
- Gungraun comparisons need explicit baselines: pass `--save-baseline=X` and `--baseline=X`, because the default "No change" compares the run against itself. Baseline names reject `-`, so use `_`.
## Lane counts in gated tests

The 2026-10-24 paranoid run caught `parallel_fill_matches_serial` invoking `fill_parallel`, whose `debug_assert!(lanes > 1)` gated on `parallel_fill_lanes()` (3 at `available_parallelism() >= 6`, else 1). The 4-vCPU CI runner failed the assert while 6-core dev boxes passed. `std::thread::scope` needs runnable threads, so a core count alone is insufficient; the lane count parameter makes the path exercisable on a small box, and machine thresholds stay in production dispatch.
## 32-bit cross targets catch two whole-crate patterns

The 2026-10-26 i686 job caught an address-layout literal that only fits 64-bit `usize` (`hugepage`'s `HINT_BASE`, `overflowing_literals`) and a helper compiled everywhere whose callers sit in `x86_64` cfg blocks (dead-code warnings). Address constants need one cfg arm per pointer width; a helper's cfg must match its narrowest caller. The same job's 190 test failures traced to `product_u64 as usize >> (64 - log)`: on 32-bit the cast truncates first and the shift crosses the type width, so paranoid overflow checks panic in every search loop. Shift in u64, cast afterwards; lookalikes that shift in u32 or u64 before casting (`opt`, `pre_split`, gate probe) are width-independent.

## Running the i686 suite locally without cross

A plain local loop needs zig and the nix 32-bit glibc. Build with a wrapper as `CC_i686_unknown_linux_gnu` and `CARGO_TARGET_I686_UNKNOWN_LINUX_GNU_LINKER` that strips `-m32` and `--target=…` and execs `zig cc -target x86-linux-gnu` (zig rejects `i686`). zig's synthesized glibc links but cannot run; use the real loader from `pkgsi686Linux.glibc` as `CARGO_TARGET_I686_UNKNOWN_LINUX_GNU_RUNNER="<store>/lib/ld-linux.so.2 --library-path <store>/lib"`. Run with `--test-threads=1`: parallel encoder-window tests overflow the 3 GiB address space. The nix 32-bit gcc links directly without zig and runs natively (or under qemu-i386); with its wrapper's `cc` on PATH, cargo links host build scripts as elf32 and dies on the first proc-macro, so pin `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER` back to 64-bit. An address-space OOM is not reproducible under qemu-i386: qemu-user hands nearly the full 4 GiB while CI runs natively in the 3 GiB user half. `deep_band_open_stream_past_the_buffer_cap` (512 MiB allocation on top of pooled residue) passed under qemu and aborted natively; it is `#[cfg_attr(target_pointer_width = "32", ignore)]` like the hugepage and parity arms.

## Running the s390x suite under qemu-user

The big-endian loop reuses the zig wrapper with `-target s390x-linux-gnu`; zig's synthesized glibc segfaults under qemu-user even when it links, so use the real s390x `libc6` deb from Ubuntu ports, unpacked under `usr/lib/s390x-linux-gnu` and handed as `qemu-s390x -L <sysroot>`. qemu-user executes threads correctly, so default test parallelism stands and the full lib suite drops 362 s serial to 88 s; the i686 single-thread rule is about 3 GiB address space, not emulation. The 2026-11-02 run confirmed the pipe trap: errors piped through `rg` left `$?` reporting the filter's status, and the stale host-endian binary ran and produced a wrong conclusion. After every cross build check the test binary's mtime before running it.

## Members cannot override an inherited dep's default-features

`{ workspace = true, default-features = false }` is a hard error on newer cargo (`default-features = false` cannot override workspace defaults) while older nightlies accept it, so the host build stays green until CI stable moves. List wanted features explicitly; when the list equals workspace defaults, dropping the flag changes nothing.

## Reference ABI numbers move with the build target

The 2026-11-02 ffi-c run failed all ten compress-side estimate checks 8 bytes below pinned expectations while the dev host passed. Expectations embed the reference's `sizeof(ZSTD_CCtx)`, which depends on target: x86-64-v3 or newer defines `__BMI2__`, `DYNAMIC_BMI2` turns off, the `bmi2` field disappears and the struct shrinks by 8. The ubuntu-26.04 runner's gcc defaults to a BMI2 baseline while the dev host defaults to plain x86-64. `ZSTD_DCtx`'s padding absorbs the loss, so DCtx and dictionary estimates matched. `tests/run-c.sh` builds the reference static lib itself at `MOREFLAGS=-march=x86-64`; trusting a prebuilt `libzstd.a` couples the parity gate to the local toolchain default.

## Kernel sweep tests must gate on host detection

The 2026-11-05/07 workspace runs died half a second into the lib suite with `SIGILL` and no failing test: `nt_kernels_reproduce_bytes_individually` swept every compiled NT-copy kernel (including `nt_avx512`) without `is_x86_feature_detected!`; EPYC x86-64-v3 runners trap on the first EVEX instruction. A sweep calling a `#[target_feature]` kernel directly must gate on the same detection dispatch uses. Reproduce via `qemu-x86_64 -cpu EPYC-Milan <test-binary> <filter>`.

## Tests reading a process-global switch must hold its serializer

The 2026-11-07 paranoid run failed `opt_feed_arming_caps_at_the_buffer` on the 4-vCPU runner while dev boxes passed: the verdict reads `OPT_FEED_ARMED`, which `opt_serial_ldm_feed_pledged_stream_matches_bulk` stands down under `FEED_TEST_SWITCH` while compressing a 17 MiB fixture; the arming test took no lock and read during the switch-off window. Any test whose expectation depends on a test-global takes the same mutex the mutating tests use for its whole body.

## cfg(unix) stubs silently degrade Windows behavior

`dict_input_is_refused` failed only on Windows: the dict=input identity check behind `#[cfg(unix)]` used `(dev, ino)` while the `#[cfg(not(unix))]` twin returned `None`, so Windows degraded to path comparison and a hard-linked input passed through. Windows' stat identity is the `BY_HANDLE_FILE_INFORMATION` volume serial plus 64-bit file index; because std accessors are unstable, the CLI opens the handle itself (`OpenMode::access_mode(0)` plus `FILE_FLAG_BACKUP_SEMANTICS`) and reads through windows-sys. Reference zstd 1.6.0 compares names only, so this goes beyond upstream for the shared test suite. `cargo check -p zstdx-cli --all-targets --target x86_64-pc-windows-msvc` compiles the whole graph and serves as the pre-CI gate for `cfg(windows)` arms. The same sweep caught `strerror` printing Rust's FormatMessageW text where the reference prints CRT strerror(3) texts; mapping `io::ErrorKind` to the CRT vocabulary keeps diagnostics byte-identical, and three never-run tests assert those literals.

## Gungraun 0.20 macros on stable-channel rustc

The 2026-12-08 s390x cross build failed compiling only the decode bench with `E0425: cannot find value __arg` at each `#[library_benchmark]`, with an error count moving between identical runs. gungraun 0.20.0's macro emitted a perf harness that misresolved on stable/beta (1.100.1, 1.101.0-beta.5 verified) while every nightly from 1.100.0 and `RUSTC_BOOTSTRAP=1` built clean. The dev host's global `RUSTC_BOOTSTRAP=1` masks it locally; check a suspect macro failure on a toolchain without that variable before blaming the target. gungraun 0.20.1 builds all five benches clean on stable 1.100.1, so the pin moved to 0.20.1, and runner/lib versions stay matched.

## A literal inBuffer size past its buffer faults by heap layout

`load_dictionary_stage_and_stickiness` aborted on Windows at the first `ZSTD_compressStream2` with `0xc0000005` while Linux passed. The test declared `zin.size = 8192` over a 5096-byte payload; the streaming core ingests the whole declared size, reading 3 KB past the Vec. Whether that lands in mapped memory is allocator layout, so a green local run proves nothing for an overread. Every `ZSTD_inBuffer`/`ZSTD_outBuffer` site derives its size from the backing buffer (`payload.len().min(chunk)`), and size literals are worth auditing when a test first runs on another platform.
