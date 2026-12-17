# Independent native Windows filesystem

This separate Cargo workspace builds `midnight_filesystem_native_windows.dll`.
It depends on the public filesystem API/SDK and pinned MIT-licensed Windows
bindings; no application/private crate is linked. Retain `THIRD-PARTY.md` (named
`third-party.md` in the package) in distributed packages.

```powershell
$env:CARGO_TARGET_DIR = "$PWD/_build/native-filesystems/windows"
./scripts/cargo.ps1 test --locked --offline --manifest-path plugins/midnight-filesystem-native-windows/Cargo.toml
./scripts/cargo.ps1 build --locked --offline --release --manifest-path plugins/midnight-filesystem-native-windows/Cargo.toml
```

Tests include actual restricted DLL loading, callback origin, native selected
bytes, raw unpaired-surrogate names, long paths, trailing-dot/space siblings,
cancellation and stale content revisions. Junction fixtures are created
in-process; no shell is spawned. `plugin.toml` describes the `filesystem-native`
package (ABI 1, minimum host minor 4). The application loads it from
`filesystems/native.windows/` beside its executable and browses and reads local
files only through it, with no built-in fallback when the package is absent or
incompatible. `scripts/build-native-filesystem.ps1` builds and installs it.

Listing/read/stat/volumes/storage-space, optional raw labels/rich volume
information and optional prepared same-parent Rename are provided. Each call
suppresses the system's modal "no disk" dialog on its own thread while it runs
(`quiet_media` in `src/adapter.rs`): an empty card reader or optical drive, or a
medium removed mid-call, fails the call instead of blocking it on a dialog. The
process error mode, which programs the application starts inherit, is unchanged.
Listing rows come from the enumeration's cached data; a failing enumeration (lost share,
removed volume) fails the listing instead of skipping rows. Volume information
names roots as Win32 does (`C:\`, `\\server\share\`); volume GUID roots and roots
Win32 would normalize keep their verbatim form. Physical storage classification
requires positive single-device, nonremovable ATA/SATA/NVMe and seek-penalty
evidence. Another single-extent disk of a fixed or removable drive on a local bus
(a virtual or cloud machine's disk, a USB, SD, SCSI, SAS or RAID disk) is `Local`
(ABI minor 4; the package requires host minor 4); file-backed virtual disks,
Storage Spaces, software-defined buses and multi-extent volumes remain Unknown,
iSCSI and Fibre Channel disks Network. Rich capacity keeps actual filesystem
total/free distinct from caller quotas. Reads are live metadata-validated regular
files, not snapshots: content is opened once, and each validation checks the
current name through an attribute-only handle (no data access, sharing conflict
or content scan). Cloud data placeholders are readable when their retained handle
reports a member of the Windows Cloud reparse-tag family without the
name-surrogate bit. The provider opens the reparse point itself and checks its
handle type/tag; symlinks, junctions, devices, directories and unrelated reparse
providers (for example Data Deduplication) remain refused. WOF/CompactOS files
do not expose a reparse point to applications and read as ordinary files.
Identity, length and write/change revision checks still apply before/after reads.
The optional `cloud_content` resident acceptance test requires one explicitly
selected, already resident PNG through `MIDNIGHT_CLOUD_TEST_FILE`; normal tests
also cover stale name replacement and junction refusal without cloud access.

Prepared Rename pins the selected entry and its parent before a name is chosen.
No-replace renames the retained handle relative to the retained parent; a
case-only change of the same entry is allowed. A recoverable replacement of an
existing regular file is offered only on local fixed NTFS or ReFS (the drive type is that
of the volume holding the folder, also one mounted at a folder) and keeps the
displaced target in a protected `.midnight-recovery-*` directory beside it,
reported as a recovery receipt. Results report `durability_confirmed: false`. See
[protocol](../../filesystem-api/native-plugin-protocol.md) for bounds and explicit
unsupported namespaces. Watching and other mutations are outside this ABI.
