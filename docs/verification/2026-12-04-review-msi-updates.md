# Review of the Windows Installer update path — 2026-12-04

## Scope

`crates/midnight-update` was last read in full on 24 November
([platform review](2026-11-24-review-platform.md)). Since then about 1,550 lines were
added, most of them the update of a copy that Windows Installer manages: `installer.rs`
and `installer_windows.rs` (new), the MSI download in `controller.rs`, and the callers in
`crates/midnight-explorer/src/updates.rs`. No review record covered them. This pass read
those files in full against main `b64c6e47`, for correctness, security across the UAC
boundary, threading, handle ownership and the documented flow
([updates](../developer/updates.md#windows-installer-copies)). It changed no code, and
ran nothing: the drive that holds the build output was full.

## Checked, no defect

- **Download and trust.** The signed `SHA256SUMS` and its signature are fetched first
  and verified against the release version (`trust::verify_sums`); the MSI downloads
  only when the list names it and is checked against its line (`open_checked`). The
  digest travels to the hand-off, which checks it again.
- **The pin.** The hand-off opens the MSI with read sharing only and its folder without
  delete sharing, both with `FILE_FLAG_OPEN_REPARSE_POINT`, refuses either when it is a
  reparse point, and checks the digest through the pinned handle from its start. Until
  `msiexec` exits, nothing can change, rename or delete the MSI or rename its folder, so
  the path that `msiexec` opens names the checked file.
- **Elevation.** A per-machine copy starts `msiexec.exe` from the system folder through
  `ShellExecuteExW` with `runas`, on its own STA thread that is joined; the elevated
  `msiexec` writes no log into the user's folders. A process of the same user gains
  nothing it could not get by starting `msiexec` itself, so the user-writable download
  folder is not a boundary.
- **Arguments.** `InstallRequest::from_arguments` takes absolute paths, a 64-digit hex
  digest, a known scope and a semantic version, and requires the `--` separator.
  `msiexec_command` quotes the package, the log and `INSTALLDIR`, refuses a `"` in them,
  strips trailing separators (a backslash before the closing quote would escape it) and
  keeps a drive root's backslash.
- **Product records.** `MsiGetProductInfoExW` grows its buffer on `ERROR_MORE_DATA`
  (three tries); `MsiEnumRelatedProductsW` stops at the first failure, at most 64
  products. Exactly one product of the `UpgradeCode`, in one context, must record the
  running folder and version.
- **Ownership.** The process handle from `SEE_MASK_NOCLOSEPROCESS` becomes an
  `OwnedHandle`; the instance lock and the pins live until `msiexec` has exited and are
  dropped before the relaunch, whose instance takes the lock.
- **Lock keys.** The start (`updates::at_start`) and the hand-off name the lock file
  from the same folder, the parent of `std::env::current_exe()`, lowercased without
  trailing separators.

## Fixed after this record: a start during an update

A copy started while an update holds the installation's exclusive lock did not get
the shared lock (`InstanceLock::acquire` returned `None`), and `updates::at_start` then
ran it anyway, without a lock. This holds for both updaters: the archive swap
(`install::InstanceLock`, seconds) and the MSI hand-off (`installer::InstanceLock`, for as
long as `msiexec` runs). The lock exists to keep copies out of a folder being replaced
(the hand-off's comment says so), and `docs/developer/updates.md` describes no other
behaviour. Such a copy runs the old executable while its folder is swapped or
reinstalled, may later load plugins of the new version, and for an MSI per-machine
installation makes Windows Installer report a needed restart (3010). The updater starts
the application itself when it ends, so the user's start is not needed.

The race is short and needs a start in that window. The owner chose to end such a
start at once, since the updater's relaunch follows. Both `acquire` functions now
return `Err(NoInstanceLock::Updating)` while an update holds the lock exclusively and
`Err(NoInstanceLock::Unavailable)` for a folder that no update replaces;
`updates::at_start` runs before any plugin loads and ends the start on `Updating`. The
tests `a_start_while_the_updater_holds_the_installation_learns_that_it_updates` (swap),
`the_hand_off_waits_for_every_running_copy_of_the_installation` (hand-off) and
`a_start_ends_only_while_an_update_holds_the_installation` (the start's decision) cover
it.
