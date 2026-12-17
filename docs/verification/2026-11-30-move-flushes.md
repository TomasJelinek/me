# Linux Move flushes — 30 November 2026

A Move from another volume flushed the disk six times per moved file, against two per
copied file (MOVE-FSYNC-01). Three of the flushes were removed and the removal's own flush
now runs after the private stage is gone
([Move flushes on Linux](../developer/transfers.md#move-flushes-on-linux)). This record
gives the flushes before and after, and the time of a Move of 1,000 small files.

## Method

- Machine: Linux 7.0 (x86-64), Intel Core Ultra 9 285K (24 logical processors), one NVMe
  drive with ext4 on LVM; toolchain 1.99.1; the `release` profile. No compiler ran during
  the measured runs.
- Harness: `measure_transfer` in `crates/midnight-engine/src/copy_streamed_tests.rs`
  ([manual measurements](../developer/test-execution.md#manual-measurements-probes-and-traces)),
  the whole application path (copy actor, admission, namespace claim), with
  `MIDNIGHT_STREAMED_INTENT=move` and `MIDNIGHT_STREAMED_ITEMS=1000`: 1,000 files of 16
  bytes, selected one by one, moved from a folder of the ext4 drive
  (`MIDNIGHT_STREAMED_DIR`) to a bind mount of another folder of the same drive
  (`MIDNIGHT_STREAMED_MOVE_TO`). A bind mount is another volume to a Move (the volume is
  the mount), so the Move copies, verifies and removes each file, with both volumes'
  flushes on one real disk. The mount is made without root in a private mount namespace,
  and the test runs in a nested user namespace that maps the current user to itself, so
  ownership and read leases are as for the user:

  ```sh
  unshare -rm sh -c 'mount --bind "$DST_REAL" "$DST" &&
    exec unshare -U --map-user="$UID" --map-group="$GID" env \
      MIDNIGHT_STREAMED_INTENT=move MIDNIGHT_STREAMED_ITEMS=1000 \
      MIDNIGHT_STREAMED_DIR="$SRC" MIDNIGHT_STREAMED_MOVE_TO="$DST" \
      "$TEST_BINARY" streamed::measure_transfer --ignored --nocapture --test-threads 1'
  ```

- Flushes: the same runs under `strace -f -c -e trace=fsync,fdatasync,sync_file_range,syncfs`
  (which slows them, so their times are not used); and `strace -f -y` of a three-file run
  for the order of the flushes and namespace changes of each file.
- "Before" is the working tree before the change; "after" is the change. Before and after
  were measured alternately; times are of runs without `strace`.

## Results

Flushes of one moved file, in order:

| Flush | Before | After |
| --- | --- | --- |
| The copy's data (unnamed stage) | Yes | Yes |
| The destination folder, after the copy got its name | Yes | Yes |
| The private stage, after the capture renamed the source into it | Yes | No |
| The source folder, after the capture | Yes | No |
| The private stage, after the unlink | Yes | No (only a stage that cannot be removed) |
| The source folder, after the stage's removal | Yes | Yes (the removal's confirmation) |

| Measurement | Before | After |
| --- | --- | --- |
| `fsync` calls, 1,000 moved files (every run) | 6,000 | 3,000 |
| Time for 1,000 files (runs) | 19.5, 20.3, 17.6, 18.1, 18.2 s | 10.2, 12.9, 10.4 s |
| Median time per file | 18.2 ms | 10.4 ms |
| `fsync` calls of the engine test `a_streamed_move_across_volumes_removes_each_source_only_after_its_verified_copy` (388 moved files) | 2,334 | 1,170 |
| That test's time, release (runs) | 4.88, 4.85, 5.24 s | 3.08, 3.13, 3.01 s |

No other system call of the trace changed: each file is still staged, published, taken
into its own `.midnight-move-*` stage, unlinked there, and the stage removed, in that
order. The remaining source-side flush could be shared by several files through the job's
durability round; that is left open (MOVE-FSYNC-01 in the
[backlog](../implementation-backlog.md)).
