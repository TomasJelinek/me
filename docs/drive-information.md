# Drive information

**Ctrl+F1** or **Ctrl+L** opens **Drive information** for the volume that holds the
active panel's folder. Inside an archive the dialog names the **Archive container**,
the native archive file, and describes the volume that holds it; it never describes
the archive as a disk. In a Network Neighborhood location it asks you to open a
shared folder first.

## What the dialog shows

- The folder (or archive container), the volume or mount that holds it, the volume
  label when there is one, the filesystem name and a native source or identifier: the
  volume serial number on Windows, the mount source on Linux.
- **Total**, **Used**, **Free on filesystem** and **Available to you**, each in exact
  bytes in your number format and in readable units. Used is total minus the
  filesystem's free space, never total minus what your quota leaves you.
- **Storage**: Local solid-state storage, Rotational storage, Local storage (media
  type unknown), Network filesystem, or Unavailable. Storage is never assumed to be an
  SSD: a disk attached to the machine whose media type cannot be proven (a virtual
  machine's disk, a USB disk) shows "Local storage (media type unknown)", and storage
  that cannot be shown to be local shows "Unavailable".
- **Read-only filesystem**, when the system reports it. It describes the filesystem or
  mount and does not mean that you can write every folder on it.
- **Reported filesystem properties**, only those the system reports: on Windows, for
  example, case handling, Unicode names, access-control lists, compression, sparse
  files, named streams, hard links, reparse points, encryption and quotas; on Linux,
  the mount restrictions (no execution, no set-user-ID, no device files), never
  properties guessed from a filesystem name.
- A field that cannot be read shows "Unavailable", and the reasons are listed at the
  end; a zero reading stays zero. One failed field does not hide the others.

The values are live readings, not a snapshot that later operations rely on. **Copy
details** copies the report; the dialog can be scrolled and resized.

## How the query works

The native filesystem package answers on a backend worker, one query at a time. A
newer request replaces a waiting one and cancels the running one cooperatively; a
system call that is already blocked cannot be interrupted. A reply is shown only
while it still belongs to the same panel, folder, archive and dialog: a late reply
never replaces newer information or reopens a dialog you closed. Paths keep their
exact native form and are never rebuilt from display text.

- **Windows** queries the volume's root with dynamic buffers and without the
  system's removable-media error dialogs. It reads the filesystem name, label, serial
  number and property flags. The total comes from
  [GetDiskSpaceInformationW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getdiskspaceinformationw),
  which is not limited by your quota;
  [GetDiskFreeSpaceExW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getdiskfreespaceexw)
  supplies the filesystem's free bytes and the bytes available to you. Its
  quota-limited "total" is never shown as the volume's capacity: when the real total
  cannot be read, Total and Used stay unavailable.
- **Linux** holds an `O_PATH` descriptor (it opens no file content), reads capacity
  and mount restrictions with `fstatvfs`, and finds the mount by the held object's
  `statx` mount ID in `/proc/self/mountinfo` (read up to 1 MiB), so bind mounts and
  different spellings of a mount path are told apart. The held descriptor keeps that ID
  from being reused; the device is not compared, since a Btrfs subvolume's objects
  report a device of their own. The label comes from the device's udev record, when
  there is one; a Btrfs subvolume's device has none, so it shows no label. The storage
  class is discarded if the path no longer names the held mount by the time it is known.

## When drives come and go

The drive dropdown and the drive bar follow the system: a USB stick or card that gets
a drive letter or is mounted, a mapped network drive, a `subst` letter, an unmount or
a removal shows in both panels' drive bars and dropdowns without a refresh, normally
within a few tens of milliseconds of the system's notice.

- **Windows.** A hidden window of the application receives the system's
  `WM_DEVICECHANGE` broadcasts of volume arrival and removal and the shell's drive
  and media notifications (`SHCNE_DRIVEADD`, `SHCNE_DRIVEREMOVED`,
  `SHCNE_MEDIAINSERTED`, `SHCNE_MEDIAREMOVED`). The system sends its broadcast to
  every top-level window in turn, so another program's slow window can delay it (it
  arrived 45 to 620 ms after a `subst` command); the same window therefore compares
  the session's drive letters (`GetLogicalDrives`, which reads no drive) every
  250 ms and reports a change at once.
- **Linux.** A thread waits in `poll` for the kernel's `POLLPRI` notice on
  `/proc/self/mountinfo`, which every mount and unmount in the application's mount
  namespace raises, including udisks' automounts of removable media. Locations
  opened through GVfs are folders of one FUSE mount and raise none: the list is read
  again after a panel opens one, and the periodic refresh finds the others.
- **Both.** A notice only asks for the list again. Listing the drives reads the drive
  letters or the mount table, never a drive, on a backend worker; up to one listing
  runs and one waits, however many notices arrive. A list equal to the one shown is
  not sent to the window. A new drive is shown at once; its name and free space are
  read afterwards, two drives at a time, so a slow or disconnected drive never holds
  up the list. A notice also reads again the name and free space of drives whose
  last read failed, such as a card reader that was empty. Every 45 seconds the list
  is read again in case a notice was missed, and each drive's name and free space
  are read again.
- **A panel on a removed drive** reads its folder again at once. The folder no longer
  opens, so the panel goes to the nearest parent folder that opens, or to the system
  drive (Windows) or `/` (Linux), and says why, as for any folder that disappears. A
  folder listed with authorization is not read again on its own: it stays until
  Refresh or another navigation.

## The drive list on Linux

The drive dropdown and the drive bar show `/`, Home and useful mounted storage: local
volumes, removable media, network shares, FUSE mounts of the user and the locations
opened through GVfs. The list comes from `/proc/self/mountinfo` on a backend worker;
the native filesystem package and the application apply the same filter:

- Left out: snap images, namespaces, portals, kernel and tracing filesystems,
  container layers, and mounts under `/dev`, `/proc`, `/sys`, `/boot`, `/efi`,
  `/snap`, `/var/lib/snapd`, `/var/lib/docker`, `/var/lib/containers`, `/tmp`,
  `/var/tmp` and `/run`.
- Kept below `/run`: `/run/media`, and mounts at or below
  `/run/user/<numeric user ID>/gvfs` other than the GVfs FUSE bridge itself.
- The GVfs FUSE bridge is left out; the native filesystem package lists the
  locations it holds instead (see below). The application's own list, which the
  window uses only until the package's list arrives, does not read the bridge.
- A mount of a subfolder of a block device is a second view of a drive already
  listed and is left out, which also hides deliberate bind mounts of local folders;
  Btrfs and bcachefs subvolumes stay listed. A bind mount of a whole filesystem may
  appear twice, because the mount table does not distinguish it.

The filter changes only the choices offered: a folder left out, the bridge included,
can still be typed in the path bar, browsed and described with Ctrl+F1.

### Locations opened through GVfs

GVfs, the desktop's virtual filesystem, mounts each location it opens (from the file
manager, with `gio mount` or from Network Neighborhood) as a folder of one FUSE mount,
the GVfs FUSE bridge at `/run/user/<numeric user ID>/gvfs`. The bridge holds nothing
else and is empty while nothing is mounted, so it is not listed. Each of its folders
is listed as a drive instead, named after its location:

| Location | Folder in the bridge, for example | Drive name |
| --- | --- | --- |
| SMB share | `smb-share:server=nas,share=data` | data on nas |
| SFTP, FTP, WebDAV or another host | `sftp:host=example.com,port=2222` | example.com |
| NFS export | `nfs:host=server,prefix=%2Fexport%2Fdata` | data on server |
| AFP volume | `afp-volume:host=server,volume=Shared` | Shared on server |
| Phone or camera (MTP, PTP) | `mtp:host=Vendor_Phone_1A2B3C` | Vendor Phone 1A2B3C |
| Online account drive | its type, then `host=example.com,user=name` | name@example.com |
| Archive | `archive:host=` and the archive's escaped address | the archive's file name |

A folder name without this form keeps its raw text. A drive name is display text
only; the drive is its folder's path. Locations that would share a name add what their
folder names tell apart, the user, the domain and the port: two SFTP mounts of
`example.com` as different users show **example.com (alice)** and **example.com
(bob)**. Like every drive name it is shortened beyond 16 columns, and names that are
still equal take folders of their paths ([drive names](#drive-names)). The location's
full name, with the user, domain and port its folder name has, is also its volume
name, read from the same folder name without asking the location: a shortened name is
spelled out in the tooltip and the drive dropdown.

A location of a network protocol (SMB, SFTP, FTP, WebDAV, NFS, AFP or an online
account) shows the network icon; phones, cameras, archives and discs show the drive
icon. The icon is chosen from the folder's name and the mount table only. It does not
change the storage class: Drive information still reports a location's storage as
Unavailable, and the panel keeps the location's own drive selected.

Building the list reads only the names of the bridge's folders, at most 256, on the
same backend worker; it never opens or examines a location, whose details come from
its backend and may be slow or offline. The GVfs FUSE daemon answers that read from
memory, without its backends. Should the daemon itself stop answering, for example
when every one of its threads waits for an offline location, the drive list is not
refreshed until it answers again. The free space of each location is read later, like
that of every drive, on the separately bounded workers for drive details, and that
read reaches its backend; its volume name comes from its folder name. A bridge that
cannot be read, such as another user's, adds no drives, and a filesystem mounted at
the bridge's path makes that path an ordinary drive. GVfs mounts do not change the
mount table, so a location that appears or disappears shows in the list when the list
is read again: at start, every 45 seconds and right after a share opens from Network
Neighborhood. Locations are ordered among the other drives by their names
([drive names](#drive-names)).

### Drive names

The drive bar and the drive dropdown name each drive instead of showing its whole mount
path. The name is chosen on the same backend worker that lists the drives, by the
native filesystem package and the application alike, the same way for every drive,
GVfs locations included:

- `/` stays `/`, and Home stays Home.
- A location opened through GVfs shows its location's name, as listed above
  (**data on nas**).
- A filesystem with a label shows the label (`/media/<user>/USB` labelled `Backup` is
  **Backup**). The label comes from the device's udev record, found by the device
  number in `/proc/self/mountinfo`; neither the mounted filesystem nor a stalled
  network share is touched for it. A label of only spaces counts as none.
- Any other mount shows its own folder: `/mnt/data` is **data**.
- A name longer than 16 columns keeps its first 8 and last 7 columns around `…`
  (`3f2a9c1e…e4f5a6b` for a folder named by a UUID); East Asian wide characters take
  two columns, and a letter keeps its accents.
- Drives that would show the same name take folders from the end of their paths, one
  at a time, until every name differs: two sticks labelled `USB` at
  `/media/<user>/USB` and `/media/<user>/USB1` show **USB** and **USB1**;
  `/mnt/backup/data` and `/srv/data` show **backup/data** and **srv/data**. Only when
  every shorter form is taken, or a name is still shared after 8 folders, does it show
  the whole path, without its leading `/`.
- Control characters and bytes that are not UTF-8 show escaped (`\t`, `\xFF`).

The root comes first; the other drives follow in the order of their names. Hovering a
drive shows its name, its whole mount path and its free space. When the name is the
volume's label shortened (or a GVfs location's name), the tooltip and the drive
dropdown give the whole label instead, once the drive's details are read with its free
space; the drive bar keeps the short name. A volume label that the name does not show
gets a line of its own. The dropdown row's accessible description and the drive
button's accessible name carry the tooltip's text, so the keyboard and screen readers
get the path too. Choosing a drive, the path bar and every other navigation use the
whole path; Windows keeps its drive letters.

## Dated records

Salamander's drive information dialog (`CDriveInfo` in `src/dialogs3.cpp`) was a
reference for the kinds of information only; no source or assets were copied. The
dated [verification record](verification/2026-11-08-drive-information.md) lists the
tests and fixtures. The [GVfs drive list record](verification/2026-11-25-gvfs-drive-list.md)
covers the drives of locations opened through GVfs, and the
[drive names record](verification/2026-11-25-linux-drive-names.md) the names.
