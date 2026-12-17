# Disk operations

**Options → General → Disk operations → Disk I/O concurrency** sets how many
participating background disk operations may run at the same time, for example
folder-size calculations and copies.

| Choice | Behavior |
| --- | --- |
| Automatic (4), the default | Up to four at a time. |
| Manual: 1 to Manual: 32 | That many at most; a job may use fewer, or keep a stricter limit of its own. |

The new value takes effect when **OK** saves it successfully. **Cancel** and a
failed save leave the active limit unchanged.

## What the limit covers

- **Folder sizes, checksums, file comparisons, previews, the image and video viewers
  and other bulk reads.** Their reads run in parallel only on storage proven to be a
  local SSD. On a rotational
  disk, on network or unknown storage, and on a local disk whose media type cannot be
  proven (a virtual machine's disk, a USB disk), each read runs alone: no other
  participating disk work runs beside it.
- **Copy and Move.** Up to that many transfers do their disk work at the same time
  when they use different files and folders; each transfer copies one file at a time.
  A transfer of more than 64 selected items counts as using the whole folders it copies
  from and into: where another transfer changes one of those folders, one of the two
  waits for the other.
  A transfer that is paused, or waiting for your decision or for another transfer,
  holds no slot. A running transfer lets waiting reads go first at its next step, so
  they wait for at most one step of it, never for the whole transfer.
- **Find, Compare directories and the folder tree's all-levels expansion.** Find lists
  folders and reads file contents on as many threads as the limit allows (at most one
  per processor) when every starting folder is on a local SSD, and on one of each
  elsewhere; each folder batch, file read and duplicate check takes a slot. Compare
  directories lists each side's folders and reads file pairs the same way. Ctrl+click on
  a tree expander lists every level below it one folder at a time, each listing taking a
  slot; a folder you expand yourself lists at once.
- **Copy and Move's pre-scan,** which counts the source for the progress totals, runs
  inside the transfer's own slot.
- **Not covered:** the plugins' own I/O (archives, Network Neighborhood) keeps its own
  budgets. The limit is not a total thread count and does not size the CPU pools that
  decode or hash.

## Changing the limit

- Lowering it lets disk calls already running finish; new calls wait until they fit
  the new limit.
- Raising it does not add workers to a folder-size calculation, search or comparison
  already running; the next one uses the higher limit.
- More concurrency can use more memory.

## Keep replaced files for recovery

By default, Midnight Explorer removes the old file after a successful replacement.
To keep it, open **Options → General → Disk operations**, select **Keep replaced
files for recovery** and choose **OK**. When you confirm a replacement, Midnight
Explorer keeps the previous file in a private folder. This is usually a
`.midnight-recovery-…` folder beside the new file. On Linux a same-filesystem
Move or Rename can leave it in a `.midnight-move-…` folder in the source directory.
Check the completion notice or job details for its location.

This setting applies to Copy, Move, Rename and New empty file. It also covers
saving a copy from the viewer, saving Custom Command output or a checksum file,
exporting your settings, and both **Replace** and **Append** in
[Make File List](make-file-list.md). If you choose **Replace all**, the same
recovery setting applies to the remaining replacements in that job.

Turning the option off leaves existing recovery folders untouched. Even with it
off, a failed or uncertain replacement can leave files for recovery. Check the
reported location before removing that folder.

See the [developer contract](developer/disk-operations.md) for scheduling and
persistence details, or return to the [documentation map](README.md).
