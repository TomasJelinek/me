# Linux archive extraction flushes, 9 December 2026

The workload was the `midnight-explorer-0.7.12-x86_64-unknown-linux-gnu.tar.gz`
release package. A headless debug application probe opened the installed sandboxed
archive worker and ran the ordinary Copy job on ext4 with full SHA-256 verification
and Preserve times and attributes enabled. The archive had 2,255 files and 1,195
directories. Each run used a new destination on the same volume.

## Profile

A full-run `strace -f -T -yy` traced `fsync`, `fdatasync`, `syncfs`,
`linkat`, `mkdirat`, `fchmod`, `fchmodat` and `utimensat`. The untraced control
took 20.27 s (1.64 s to open and 18.62 s to copy). In the trace, 2,255 stage
flushes spent 6.93 s in the kernel and 2,255 destination directory flushes spent
6.24 s. The traced chmod, timestamp, link and directory creation calls together
spent under 0.18 s. Tracing increased wall time, so syscall durations served to
locate the bottleneck and untraced runs served to compare throughput.

## Change and paired measurements

The Copy worker can hold one pending directory flush after a no-replace
publication inside an archive folder. It lets the next sibling's data flush run
first. Every stage is still synced and independently read back before publication.
The previous file's directory is explicitly synced before the previous file is
counted, at the end of the worker batch at the latest.

The same instrumented build ran each mode three times in interleaved order.
Instrumentation timed the native flush calls and printed aggregate counters
once per run. It was removed from the product sources after measurement.

| Mode | Open + extract, all runs (s) | Median open + extract | Median extract | Median directory flush time |
| --- | --- | ---: | ---: | ---: |
| Immediate directory flush | 20.48, 20.18, 19.67 | 20.18 s | 18.51 s | 6.15 s |
| Deferred directory flush | 16.95, 16.31, 16.65 | 16.65 s | 14.94 s | 3.29 s |

The full run was 17.5% faster. Both modes issued 2,255 stage flushes and 2,255
directory flushes on every run. In the deferred runs, 1,039 to 1,056 directory
flushes completed in under 0.5 ms, compared with zero in the controls. This is
consistent with ext4's next data flush committing a journal transaction that also
contains the previous file's link.

An independent check compared every extracted file's SHA-256 and every file and
directory's permission bits and modification time against the TAR stream. All
entries matched, including all 13 executable files.
