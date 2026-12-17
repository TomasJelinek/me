# Transfer dialog options

The F5 Copy and F6 Move dialogs capture their source selection and destination
before confirmation. Navigation, sorting or a clipboard change cannot replace that
captured input. The default preserves times and attributes with independent
destination verification.

## Preserve times and attributes

“Preserve times and attributes” is a per-dialog check box, offered for every Copy and
Move (native items, archive members, inline-tree and clipboard captures) of any size.
It starts as Options › General › File operations › **Preserve times and attributes in
Copy and Move** says, on by default; changing it in one dialog changes only that job.
It is saved as `copy_preserve_metadata` (settings schema 43,
[settings files](../settings-files.md)). It replaces the former “Preserve exact modified
time” check box, which was limited to 64 regular files and never saved, so a settings
file of an earlier schema starts with the new option on.

A checked option maps to `TransferMetadataPolicy::PreserveTimesAndAttributes`
(`Command::EnqueueTransferWithMetadata`, `CopyOptionsRequest`, `CapturedTransferRequest`
or `ArchiveCopyRequest::metadata`). The backend carries it as the job's frozen
`preserve` choice (`CopyInput::preserve`, `Job::set_preserve_metadata`); it has no root
bound and no preflight, so a selection of up to 1,000,000 items streams as without it
([selection sizes](transfers.md#selection-sizes)). What it preserves, in which order and
with which limits is in [preserved times and attributes](transfers.md#preserved-times-and-attributes).
Pasting copied files and drag and drop, which have no dialog, copy content only;
pasting cut files opens the Move dialog, which offers the option.

The option starts checked unless Options saves a different starting choice. Clearing
it in one dialog copies that job without preserving times and attributes.

## Required modified time

`TransferMetadataPolicy::RequireModifiedTime` remains an engine contract that the dialog
no longer offers: at most 64 distinct native regular-file roots
(`MAX_REQUIRED_METADATA_ROOTS`; more are refused before any source is captured with
`REQUIRED_METADATA_ROOTS_REFUSAL`, for a Copy and a Move alike, never copied
content-only instead), each pinned and staged before anything is copied, and an
unsupported precision fails the file instead of rounding. Archive members are refused.
See [required modified time](transfers.md#required-modified-time).

## Destination verification

**Verify entire copied file with SHA-256 (recommended)** is checked by default in
the Copy and Move dialogs, including Copy out of an archive. Clearing it switches
to exact length and sample checks. Files up to 192 KiB are compared in full. An
admitted transfer keeps its verification policy for the whole job. The next dialog
starts with the last admitted choice. See
[verification and ownership](transfers.md#verification-and-ownership).

## Other choices

The dialog's Links choice is described in [links](transfers.md#links-in-copy-and-move);
“Wait for earlier transfers” maps to `TransferStartPolicy::WaitForEarlier`. Queue
refusal retains the current draft and its choices for retry.

Move removes each source only after that file's successful content proof; earlier
completed moves remain after a later failure or cancel. Failure before that file's
temporary staging leaves its original name. Every pre-deletion failure/cancel after
staging attempts to restore the original name without replacing a new winner.
Successful Move leaves no retained source copy or staging directory. An exceptional
failed restore or cleanup reports its exact temporary location in Jobs. **Keep replaced files
for recovery** applies to the displaced destination only. It never keeps a copy of
the moved source. See [native transfer guarantees](transfers.md).

## Extended attributes, permissions and streams

Two more per-dialog check boxes start cleared in every Copy/Move dialog (not archive
members) and are not remembered: **Copy extended attributes and permissions** and, on
Windows, **Ignore alternate data streams** (`TransferExtras`, carried by
`MetadataTransferRequest` and `CapturedTransferRequest`; a dialog with either set sends
the metadata request even without preserved times). Paste and drag and drop use the
defaults: streams are copied, extended metadata is not, and a file whose data the copy
cannot keep is asked about first
([data a copy would leave behind](transfers.md#data-a-copy-would-leave-behind)).

Provider metadata is not preserved; Windows named streams are copied with the data,
independent of the option
([Move](transfers.md#bounded-ordinary-move)) ([current limits](transfers.md#current-limits-and-next-stage)).
