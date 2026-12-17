# Linux archive extraction data flushes, 9 December 2026

The [earlier directory-sync change](2026-12-09-archive-extraction-flushes.md)
reduced open plus extract to a median 16.65 s. This follow-up used the same
`midnight-explorer-0.7.12-x86_64-unknown-linux-gnu.tar.gz` release package, installed
sandboxed worker, debug application Copy job and ext4 volume. Every run used a fresh
destination, full SHA-256 verification and Preserve times and attributes.

## Remaining time

Timers measured the application stages without system-call tracing. One representative
control completed in 16.69 s. Its measured parts were:

| Work | Seconds |
| --- | ---: |
| Open, decompress and index | 1.64 |
| 2,255 checked file-stage flushes | 6.91 |
| 2,255 checked parent-directory flushes | 3.27 |
| Source reads, destination writes and source hashing | 1.22 |
| Independent stage readback and destination hashing | 0.18 |
| Other backend work | 3.47 |

## Experiments and result

A full run with `fdatasync` in place of the stage's `fsync` took 16.81 s,
within the controls' spread. Preparing the next sibling with asynchronous
writeback alone made the directory flushes slower and did not improve the full
run. A two-file batch without waiting for the dirty pages took 16.24–17.49 s.
Waiting for the dirty pages before the two checked file flushes brought the full
run below 15 s.

The final path prepares at most one sibling of at most 64 KiB alongside a small
file in a staged compressed TAR. Linux uses `sync_file_range(WRITE | WAIT_AFTER)`
to prepare the writes. This operation does not supply the durability barrier.
Both stages still receive checked `fsync` calls and individual independent SHA-256
readback before publication. When the verified siblings reach the same retained
destination during the worker batch, one checked directory sync confirms both
names after their metadata is applied. [Linux writeback semantics](https://man7.org/linux/man-pages/man2/sync_file_range.2.html)

| Mode | Open + extract (s) | Median checked stage flush time | Directory flush calls per run |
| --- | --- | ---: | ---: |
| Previous path | 16.69, 16.52, 16.93 | 6.91 s | 2,255 |
| Paired writeback | 14.75, 14.93 | 4.35 s | 1,381 |

Median open plus extract fell from **16.69 s to 14.84 s**, about 11%. The checked
stage-flush times exclude the writeback preparation, whose cost is included in
the end-to-end times. Both modes issued all 2,255 stage flushes per run. Temporary
instrumentation was removed from the product sources after measurement.

A final uninstrumented build rechecked each read-ahead member's archive at EOF
and before publication. Its full runs took **14.51 s and 14.45 s**, with a
**15.87 s** run of the previous path between them.

Independent verification compared SHA-256 hashes of all 2,255 files and permission
bits and modification times of all 2,255 files and 1,195 folders with the TAR stream.
Every entry matched, including 13 executable files.
