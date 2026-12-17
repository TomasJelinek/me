# Replacing files on ReFS

Recorded on 14 December 2026, Windows 11 Enterprise 10.0.26200, on a 4 GB ReFS virtual
disk (`R:`, a VHDX attached as a fixed drive). A worktree of the repository on `R:`
held every test fixture, with the build output on NTFS (`D:`).

## Before

At `78257f33` (0.8.5) Copy and Move offered no Overwrite on ReFS: recoverable
replacement was advertised only for local fixed NTFS. With the fixtures on `R:`,
`midnight-platform-windows` had 419 tests passed and 84 failed, its integration tests
2 failed, and the engine's `operations_real_windows` 3 failed ("recoverable
replacement requires local fixed NTFS"; `conflict.can_replace` false)
([0.8.5 release record](2026-12-14-release-0.8.5.md#refs)).

## The change

- `transfer_recovery::supported_volume` (Copy, Move and the host's Rename) and the
  native plugin's `local_fixed_ntfs_or_refs` (its Rename) accept ReFS beside NTFS, still
  only on a fixed drive. Replacement relies on stable 128-bit file IDs, a rename within
  the volume that never replaces, and POSIX delete semantics; ReFS has all three, and
  with the gate open the tests below exercise each step on ReFS: capture of the
  original, publication, restoration after a failure or a cancellation, the recovery
  directory's cleanup, the Move capture of a protected parent and cross-volume Moves.
- Volume properties: `GetDiskSpaceInformationW` fails on ReFS with `0xD000000D`
  (STATUS_INVALID_PARAMETER, also at a folder of the volume), so the total size was
  missing. On a volume without quota support, which ReFS is, the total of
  `GetDiskFreeSpaceExW` is the volume's and is used instead, in the host and in the
  native plugin.
- Tests whose fixtures need NTFS features skip on other volumes with a note: the three
  compression tests (ReFS does not compress), the qualified-lookup refusal tests
  (lookups are qualified only on NTFS), and the denied junction alias (ReFS does not
  check a junction's own ACL when a path crosses it). The identity test compares the
  64-bit index with the low half of the 128-bit ID only on NTFS.

## Results

With the fixtures on ReFS:

- `cargo test -p midnight-platform-windows`: library 503 passed, 33 ignored, none
  failed; every integration test target passed. (The unit test of the accepted file
  system names, added afterwards, needs no volume.)
- `cargo test -p midnight-engine --test integration -- operations_real_windows`: 23
  passed, 5 ignored, none failed, including the Overwrite, Skip, Rename and Cancel
  conflict choices and the native Move replacement that keeps the displaced file.
- The cross-volume tests from `R:` to `D:` (`NATIVE_MOVE_OTHER_VOLUME_ROOT`):
  `native_move_cross_volume_reports_unchanged_namespace` and
  `native_directory_link_move_uses_the_stub_volume_and_leaves_cross_device_unchanged`
  passed.
- The native filesystem plugin's tests (fixtures in the worktree's
  `_build/goal/native-plugin/windows-fixtures` on `R:`): 69 passed, none failed,
  including its Rename recovery and Rename conflict tests.

On NTFS (`D:`) the same platform, engine and plugin tests passed, with the same counts,
and so did `cargo clippy -D warnings` of the platform crate and the plugin.

## Not verified

- The acceptance suite on a ReFS drive, and a Dev Drive (ReFS with its own filter
  policy).
- ReFS on a removable or network volume: replacement stays unavailable there, as on
  NTFS.
