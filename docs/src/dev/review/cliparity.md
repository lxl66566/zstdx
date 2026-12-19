# CLI parity

This page records the comparison of `zstdx` command line behavior with zstd v1.5.7: argument semantics, exit codes, diagnostics, the self-contained modes `-l`, `-b`, `--train`, `--patch-from`, `--adapt` and size flags, and the closeout pass-through work. Reference: `zstdcli.c`, `fileio.c`, `dibio.c` and `benchzstd.c` in `/root/programs/fork/zstd/programs`.

## Method

A scratch differential harness ran matched invocations of `zstd` and `zstdx` in mirrored sandboxes over text, binary, empty, zero and random payloads, multi-frame, skippable-prefix, dictionary, w30, corrupted, truncated, magic4 and badmagic streams, and 20 trainer samples plus a reference-trained dict. It compared exit code, stdout, stderr with only `zstdx: ` normalized to `zstd: `, and artifacts. `.zst` outputs were decode-compared; everything else byte-wise. Two case sets ran: 57 compression, decompression and flag cases, and 58 for list, bench, train, patch, adapt, size and collect. The casefile shape is `NAME :: COMMAND` lines with `$ZSTD` bound per side, sandbox copy, exit/stdout/normalized-stderr/file-set compare, and per-file sha1 plus decode-compare of `.zst` files.

## Flag semantics

`--rm` and `-k` follow last-flag-wins through a raw-argv scan, because clap occurrence indices count default values. `--ignore-errors` is a hard parser rejection in 1.5.7. `--filelist -` has no stdin form, so a separated value is an error and `=-` is a literal path. Value flags reject a following `-` entry with `command cannot be separated...` or `missing command argument`.

Every clap parse failure answers with one zstd-style line and exit 1: unknown words, bad values, a missing `=` and flag conflicts. Clap previously printed usage and exited 2 for all but `UnknownArgument`. The interceptor is `clap_diagnostic` in main. A value error on the NEXT_UINT32/NEXT_TSIZE family (size, threads, maxdict, dictID flags) answers with zstd's suffix-rule line `error: only numeric values with optional suffixes K, KB, KiB, M, MB, MiB are allowed `; everything else answers `Incorrect parameter: <word as spelled>`, with `--adapt=bogus` verbatim and the bare flag for conflicts. Only `-B` exists in zstd 1.5.7 and `--split=64K` is an unknown argument there; the long alias is removed.

## Exit codes and diagnostics

A missing dictionary or patch reference matched the message but exited 1 where zstd exits 31 through fileio's EXM_THROW error number. The `Exit` enum threads the code and `Diagnostic` carries it. A pledged-size mismatch reports `error 11 : Src size is incorrect ` and exits 11 through `Error::PledgedSizeMismatch`. A compression input equal to the dictionary declines per input with `cannot use X as an input file and dictionary `, exit 1, using path equality or stat identity (unix dev+ino, Windows volume serial + file index; hard links match), compression only, after fileio.c's UTIL_isSameFileStat guard; other inputs still process and decode modes have no guard.

Stdin yields its bytes once: a second stdin input cannot rewind, and fileio's read pool answers `error 37 : Read error ` with exit 37 after the first pass wrote its frame. Summary suppression keys on an explicit `-` input, so `zstdx - -` prints only the error line. `--long` below 10 and above 31 (`ZSTD_WINDOWLOG_MAX_64`) reports `error 11 : Parameter is out of bound ` and exits 11 in every mode; the earlier silent clamp of `--long=32+` produced rc 0. Values 28..31 sit inside libzstd's range but above this engine's ceiling and clamp to 27 silently. `--long=0` is zstdcli.c's unset. In decode modes `--long=N` is zstdcli.c's memLimit derivation: without `-M` the decode window cap becomes 2^N bytes.

The stdin name in every diagnostic is the literal `/*stdin*\ ` from fileio's stdinmark. Zero bytes read gives `unexpected end of file`; 1 to 3 bytes give `unknown header`. A `STDIN_NAME` const and `CountingReader` feed `read_bytes` into `decode_failure_lines`. Decode failures map to zstd error-name lines for checksum, content-size, dictionary mismatch, premature end and unsupported format, plus the FIO window help block. Diagnostics cover the dictionary stat line `error 31 : Stat failed...`, unknown suffix, overwrite prompt including the `-q` decline, can't-stat, is-a-directory and not-regular-file collection diagnostics, and the `.tzst` to `.tar` name change.

The `-l` frame walk mirrors `FIO_analyzeFrames`: a position cursor with fseek semantics over an 18-byte header window (`ZSTD_FRAMEHEADERSIZE_MAX`). A block-body skip may land past EOF and the landing position decides the category: the next block-header read fails as `Error while reading block header`, a truncated checksum read fails as `Error: could not read checksum` with `usesCheck` already set (the row shows XXH64), and a frame ending past EOF without checksum reports `File ... is truncated` at the seeked position. The header window must hold 6 bytes (`ZSTD_FRAMEHEADERSIZE_MIN`); a shorter tail is the not-zstd incomplete-frame path, and a header that cannot complete blanks Uncompressed and Ratio because `ZSTD_getFrameContentSize` runs before validation. The fabricated zero-size rows on truncated inputs are gone.

## Self-contained modes and pass-through

`--train` was a feature-gated stub; `dict_builder` is now a default feature of `zstdx-cli`, and the trained dict is byte-identical to ZDICT's. Sample counts below 5 match dibio.c's `Error 14 : nb of samples too low` and exit 14. A bench run with missing files matches benchzstd.c's bare `Error loading files`, no prefix, name or trailing newline, exit 15, carried by `BenchFailure::Load` for stat, open and read failures in `gather_files` and `load_corpus`.

Closeout pass-through landed 2026-10-23. `--pass-through` and `--no-pass-through` exist, plus fileio's default, which arms when `-f` is given and the destination is stdout. The decode path is fileio's frame loop: peek the next magic, discard skippable frames, and decode one data frame per `single_frame` decoder chained over the peeked bytes. Bad magic, 1 to 3-byte tails, and trailing garbage after decoded frames copy through and exit 0. The empty source and non-frame input without pass-through fail with the same lines. A 20-case differential against system zstd 1.5.7 confirmed stdout, normalized stderr and exit codes equal.

The frame loop surfaced a stream-API bug: `read::Decoder::single_frame` consulted its flag only after `init_next_frame` parsed the next frame's header, so a drained single-frame read left the source 6 or more bytes past the frame boundary and the staged bytes died. The fix is in `stream/read.rs`, pinned by a crate test. Skippable-only streams now exit 0 with empty output like zstd; a skippable frame truncated mid-content maps to `Read error (39) : premature end`. Foreign-format refusals were added for gzip, xz, lzma and lz4 magics before the pass-through arm, matching fileio's per-format lines byte for byte, for example `gzip file cannot be uncompressed (zstd compiled without HAVE_ZLIB) -- ignored`.

Train-basic stderr landed: DiB_train's level-2 small-corpus pair reports `!  Warning : data size of samples too small...` with total sample bytes and a 128 KiB per-file cap below 8 times maxdict. `COVER_warnOnSmallCorpus`'s level-1 line reports `TrainOutcome.dmers` (fastCover's `ctx.nbDmers`), byte-identical on a shared corpus at 15545 dmers. `-q` keeps the level-1 line, `-qq` silences both. The `Loading ...`, `Trying N different sets of parameters` and `k=50` progress block stays accepted as a renderer-class difference.

The encoder ratio gap was attributed and is not a defect. A level-3 size sweep over json, text and skewed at 64K to 32M plus plain source text at 316K and 1M reads -0.44 to +0.21% around parity. The CLI review's +0.045% text cell sits inside the dfast row's near-tie band, with json 32 MiB ST at +0.18% and the 09-12 ladder's dfast rows at +0.2 to +0.3%.

## Flag surface audit (R75)

The audit compared every flag zstd 1.5.7 accepts against the zstdx parser, probing the system zstd 1.5.7 binary and reading `zstdcli.c`, `fileio.c` and `util.c`. The checkout at `/root/programs/fork/zstd` is 1.6.0-dev, so flags gained after 1.5.7 (`--patch-apply`, `--jobsize`, `--split`, `--priority=` forms beyond `rt`) stay in the unknown-flag path here, matching 1.5.7's `Incorrect parameter`.

Implemented this round:

| Flag | Behavior |
|---|---|
| `-C` | Short form of `--check`. |
| `--no-dictID` | Omit the header Dictionary_ID through `EncoderOptions::include_dictid(false)`. Dictionary stays in effect; inert in decode modes. |
| `--[no-]content-size` | `--no-content-size` moves size into the input-shape hint, so the row still sizes to the source. A suppressed `--stream-size` pledge is validated by a CLI read counter, keeping error-11. |
| `--exclude-compressed` | fileio per-input skip against the verbatim 98-suffix `compressedFileExtensions` table, compression only, silent, exit 0. |
| `--memlimit`, `--memlimit-decompress` | Aliases of `--memory`. |
| `--output-dir-flat=DIR` | Output names relocate under DIR, which must exist; missing one fails with `FIO_openDstFile`'s `zstd: <dst>: <strerror>` line, now covering every destination-open failure. |
| `--auto-threads={physical,logical}` | Selects the `-T0` basis. Physical is default and counts distinct `/proc/cpuinfo` (physical id, core id) pairs like `UTIL_countPhysicalCores`, announced at `-v` with `Note: N physical core(s) detected`. |
| `-n`, `--[no-]asyncio`, `--[no-]mmap-dict`, `--format=zstd` | Identity flags accepted by the reference with identical observable behavior; they parse and change nothing. `--format` rejects other values as `Incorrect parameter`, matching a zstd built without zlib/lzma/lz4. |
| `-V`, `-h`, `-H`, `--help` | Answered during an argv scan before clap at the verbosity seen so far: `-q -V` prints the bare version, `-V -v` adds `*** supports: zstd`. Text is zstdx's own. |
| repeated value flags | zstdcli.c overwrites each variable, so the last occurrence wins. `normalize_args` drops earlier occurrences with their separated value, covering `-D a -D b`, `-T4 -T8`, `-o a -o b`. |
| empty expansion | Explicit inputs expanding to nothing (empty directories under `-r`) decline with `please provide correct input file(s) or non-empty directories -- ignored ` at display level 1 and exit 0, like zstdcli.c's post-expansion check. |
| `-D` with `--patch-from` | zstdcli.c's `error : can't use -D and --patch-from=# at the same time ` line, exit 1. |

Rejected loudly with `zstdx: <flag> is not supported: <reason>`, exit 1, reasons in `unsupported_flag`: `--rsyncable` (no rsync-friendly splitting; unconditional divergence since the engine has no rsyncable mode at any thread count, while the reference errors only with `--single-thread`); `--[no-]compress-literals` (literal entropy mode is per block); `--[no-]row-match-finder` (matchfinder selection is per level row); `--target-compressed-block-size=#` (no block-size target); `--zstd=PARAMS`, `--max`; `--trace=FILE`, `--trace-file-stat`; `--show-default-cparams`; `--priority=rt`; `-s#`, `-S`, `-p`, `-P#`; `--fake-{stdin,stdout,stderr}-is-console`; `--output-dir-mirror=DIR` (mirrored trees need walk-relative path tracking, fileio work rather than engine work).

Still out deliberately: `--sparse`/`--no-sparse`, `--ignore-errors`, `--dictID=`, `--train-cover`, `--train-fastcover`, `--train-legacy`. The 1.6.0-dev-only flags stay unknown arguments, byte-matching 1.5.7.

Accepted deviations: `-V` prints zstdx's own banner and version instead of claiming zstd's provenance; `-h` and `-H` print the single clap help text; extra spellings zstd 1.5.7 lacks (`--file`, `--dict`, `--recursive`) were removed and fall into `Incorrect parameter`; a separated `-M 512K`, `-T 4`, `-e 5`, `-i 1` or `-B 1M` is consumed by clap while zstd's inline-only `readU32FromChar` reads 0 and treats the value as a file name; `--memlimit-decompress=1M` is a plain alias where the reference's prefix match makes it unreachable; `-T` defaults to 1 where the reference auto-sizes to physical cores, because default threads change frame bytes, while `-T0` resolves the basis like the reference; decode with `-T>1` stays silent where zstd warns `decompression does not support multi-threading` because MT decode is real; a trailing-slash directory argument collapses the double slash that zstd's strcat walk produces. At small source sizes with a dictionary attached, our frame header picks single-segment off while libzstd picks it on, so dict frames differ in header layout there; plain and `--no-content-size` frames are byte-identical, and both forms decode identically both ways. That header pinning is engine work under item 21a.

## Collection, console, deviations, tests

The `-r` walk is pre-order depth-first in readdir order like `UTIL_prepareFileList`: a subdirectory's files process at its own entry position in subdirectory readdir order. Collection diagnostics (`can't stat`, `is a directory`, `is not a regular file`, directory read errors) are display-level-1 lines and vanish at `-qq`, keeping exit 1. The overwrite prompt runs only for an existing regular file, so `-o <dir>` falls through to `zstdx: <dir>: Is a directory` like `FIO_openDstFile`. The same-file refusal line prints through `format!`. A bare `-b` carries the default level and frees the next entry, because zstd reads `-b`'s value inline only. The tracing fmt layer disables ANSI when stderr is not a terminal. Display line endings follow CRT text mode: on Windows every stdout and stderr line expands `\n` to `\r\n` through the `display` module (`outln!`/`errln!`, bench's flushed OUTPUT path, and a `MakeWriter` wrap of the tracing writer); on unix bytes are unchanged, and tests read through `stderr_text`/`stdout_text`.

Accepted deviations: `-l` with `-v`/`-vv` would print zstd's banner and at `-vv` a machine-dependent thread line; `--progress` at `-q` forces zstd's summary and raw carriage-return progress drawing where our indicatif bytes differ; the bench progress redraw differs in one spinner glyph (`|` against `/`) and number-width spacing, timing-dependent even between zstd runs; after the Incorrect-parameter line, zstd prints its usage block at displayLevel 2+, while our clap usage differs by construction.

The final differential before closeout landed at cases1 57/57 and cases2 50/58, with 8 residual divergences under the accepted deviations above. `b-decode` passed on rerun, confirming the spinner difference is timing-flaky. `cargo test -p zstdx-cli` is green with 131 tests, 52 unit and 79 integration. Pins were updated for long9, long28 and stream-size exit codes and messages, `--split` rejection, partial-magic `unknown header`, bench smoke `Exit::Success`, and train's dibio-shaped report. The closeout adds pass-through unit tests and a small-corpus warning test for both lines and `-q`/`-qq` layering. Decode walls are unchanged in a CLI A/B on json, text and skewed at zst3 and zst19 within 1 ms. `parity --cases 4000` stays clean.

## Commits

- f0ddd5b0 cli: align flag semantics and stderr formats with zstd v1.5.7
- 75bbb083 cli: zstd exit codes, stdin diagnostics, --train default, unknown-flag and --split rejection
- 1e3bcb2 stream: single_frame stops at the frame boundary
- 1bec87f cli: pass-through mode, frame-loop decode, foreign-format refusals
- b9a1f1a cli,dict: --train small-corpus warnings at zstd parity
