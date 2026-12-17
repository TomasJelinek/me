Midnight Explorer 0.8.6 - Linux x86-64 preview

Extract the archive with tar, then run ./midnight-explorer in a graphical desktop
session. Keep the viewers, filesystems and thumbnailers folders beside
midnight-explorer. The thumbnailers
folder includes both image/video helpers and their required runtime and notices.
Prefer a folder that only you (or root) can change; if Retry with authorization says
that other accounts can change the installation folder, run the chmod go-w command that
the message names. If other accounts can write
to the extracted folder (group/other-writable modes, or a Windows drive mounted with
permissive drvfs modes), the application still works and says so once: "Secure
this folder" removes the group and other write permissions from the files you own,
and "Move to my profile..." copies the complete installation to
$XDG_DATA_HOME/midnight-explorer/app (by default ~/.local/share/midnight-explorer/app),
verifies it and offers to restart from the copy. Plugins are still refused when a
file belongs to another account or a symbolic link leads out of the folder.
Built on Ubuntu 24.04 / glibc 2.39. Requires GNU/glibc, not Alpine/musl.
Rust is not needed to run the application.

Ubuntu 24.04 / Mint 22 runtime packages:
  sudo apt install libfontconfig1 libfreetype6 libxkbcommon0 libxkbcommon-x11-0 \
    libx11-6 libxcursor1 libxi6 libxrandr2 libxcb1 libwayland-client0 libudev1 \
    libvulkan1 xdg-utils xterm
Use the graphics driver and Vulkan implementation supplied for your hardware.
Ubuntu 23.10+ / Mint 22 deny Chromium's sandbox the user namespaces it needs. When
the HTML viewer reports this, choose Install... in its notice: once an administrator
authorizes it, it installs an AppArmor profile that lets this installation's HTML
viewer use them (see system-requirements.md). Never run a script from a folder that you
own, such as this extracted one, with sudo: any program you run could have replaced
it. To install the profile by hand, install system-wide first (below) and run the copy
that only root can change. The permission serves one installation at a time:
installing it for another installation moves it there, and the HTML viewer of the
previous one stops working until it is installed for that one again.
The HTML viewer's Chromium (CEF) runtime also loads common desktop libraries
(NSS/NSPR, ALSA, ATK/AT-SPI, CUPS, D-Bus, GBM/DRM, Expat, GLib, Pango/Cairo, X11/XCB
and X11 extensions). When one is missing, the HTML viewer names the missing libraries
and the command that installs them. Minimal systems may additionally need:
  sudo apt install libnss3 libnspr4 libasound2t64 libatk1.0-0t64 libatk-bridge2.0-0t64 \
    libatspi2.0-0t64 libcups2t64 libdbus-1-3 libdrm2 libexpat1 libgbm1 libglib2.0-0t64 \
    libpango-1.0-0 libcairo2 libxcomposite1 libxdamage1 libxext6 libxfixes3

Local network discovery and mounted SMB share browsing additionally need:
  sudo apt install gvfs-backends gvfs-fuse wsdd
The wsdd helper discovers Windows computers. Allow time for discovery, then
refresh Network Neighborhood. A known server can be entered as smb://server/.

Example:
  ./midnight-explorer --left "$HOME" --right /tmp

Dragging files between applications offers Copy only. Hold the button for at
least 0.4 seconds when dragging out. External dragging is on by default under
X11, XWayland and GNOME Wayland (including Ubuntu). On native Wayland, start
with MIDNIGHT_WAYLAND_DND=0 to disable it or MIDNIGHT_WAYLAND_DND=1 to enable
it on other desktops.

--software is a diagnostic fallback with known bitmap-emoji limitations.
System fonts must cover the displayed scripts.
Fedora 44+ and openSUSE Leap 16/Tumbleweed are compatibility targets, but this
preview has not been qualified on their native desktops. See system-requirements.md.

Desktop launcher and dock icon: at each start, Midnight Explorer makes sure that
$XDG_DATA_HOME/applications (by default ~/.local/share/applications) holds its desktop
entry, io.github.TomasJelinek.MidnightExplorer.desktop, naming this executable by its
full path, and that the icon theme there has its icon. The dock, the application grid
and window switchers then show the Midnight Explorer icon (a window that was already
open when the entry was first written may need the next start). An entry that still
starts an existing copy by its full path is kept (one that names the program without
a folder is rewritten), a system-wide entry of that name is left as it is,
and another program's file of that name is never replaced. MIDNIGHT_DESKTOP_ENTRY=0
turns this off. After moving or deleting the copy that the launcher starts, start
the copy you keep once.

Optional per-user desktop installation from the extracted folder (umask 022 keeps
the new folders writable by you only; with a umask of 0002 they would be group-writable,
and plugins and Retry with authorization are then refused):
  umask 022
  install -Dm755 midnight-explorer "$HOME/.local/bin/midnight-explorer"
  mkdir -p "$HOME/.local/bin/viewers" "$HOME/.local/bin/filesystems" "$HOME/.local/bin/thumbnailers"
  cp -R viewers/. "$HOME/.local/bin/viewers/"
  cp -R filesystems/. "$HOME/.local/bin/filesystems/"
  cp -R thumbnailers/. "$HOME/.local/bin/thumbnailers/"
Then start "$HOME/.local/bin/midnight-explorer" once, so that the launcher starts
this copy (see Desktop launcher above). On Ubuntu
23.10+ / Mint 22, that copy's HTML viewer needs the sandbox permission for itself: use
Install... in its notice. Any program you run can replace files below your home folder,
and with the permission a program placed at the viewer's path there can use user
namespaces too, so prefer the system-wide installation below on shared computers.

Retry with authorization for a folder you cannot open runs the included
midnight-elevated-listing as root through pkexec and the desktop's polkit agent.
It is used only from an installation that only root can change (root-owned, not
group- or world-writable, not on a nosuid mount). In the per-user installation above
or the extracted folder, the message for a denied folder offers no retry and
states this requirement. Earlier packages' application (then named me) used the
included helper
from a folder you own, where any program running as you could replace it: replace
an earlier extracted package with this one, or at least delete its
midnight-elevated-listing. System-wide installation from the extracted folder:
  sudo install -d -m 755 /opt/midnight-explorer
  sudo cp -R . /opt/midnight-explorer/
Then run /opt/midnight-explorer/midnight-explorer once for the desktop launcher. On Ubuntu
23.10+ / Mint 22, use Install... in the HTML viewer's notice, or run the root-owned copy
of the script (this moves the sandbox permission to this installation):
  sudo /opt/midnight-explorer/install-html-viewer-apparmor.sh

Packages: the release also has a .deb (Ubuntu, Mint, Debian), an .rpm (Fedora,
openSUSE) and an AppImage with these files. The .deb and .rpm install them into
/opt/midnight-explorer with the runtime packages, the midnight-explorer command and a
menu entry (sudo apt install ./FILE.deb, sudo dnf install ./FILE.rpm); the package
manager updates and removes that copy. The AppImage runs without installing but
offers no Retry with authorization.

Settings:$XDG_CONFIG_HOME/midnight-explorer/preferences.json, normally
$HOME/.config/midnight-explorer/preferences.json.

Check for updates (toolbar and About) asks GitHub for a newer release. Startup
checks wait 20 hours after a successful check. Options > General > Updates turns
them off. For an extracted copy in a folder you can change, Download and install
verifies the archive against the checksums signed with the project's release key.
Restart now applies the update and restores this version if the new one does not
start. An extracted copy that only root can change offers the release page instead.
See security.md (Update check).

Releases up to 0.5.0 named the executable me. Settings stay where they were;
install the desktop entry again as above and delete an earlier per-user copy,
such as "$HOME/.local/bin/me".
See feature-status.md, keyboard-shortcuts.md and security.md for capabilities/limits.
The complete distribution includes all six viewers (text/hex, source, Markdown,
image, PDF and Chromium HTML), native/network/archive filesystems and both
image/video thumbnailers. Keep their complete runtimes, sources and notices.
F3 selects the internal viewer for the captured file.
Alt+F3 forces basic text; Ctrl+F searches; Space advances to the next captured
panel file; Escape closes the viewer. Selection/copy is limited to the loaded page.
F4 opens the external editor configured in Options > Editors. Options > Plugins
lists installed packages; enabling/disabling a package takes effect after restart.
License: GNU General Public License, version 3 or (at your option) any later
version, with no warranty; see LICENSE.
The plugins are licensed under the same terms.
Source of this release (its tagged commit; BUILD-INFO.json names the revision):
https://github.com/TomasJelinek/me/tree/v0.8.6
Releases: https://github.com/TomasJelinek/me/releases
THIRD-PARTY.json and THIRD-PARTY.txt beside the executable name every dependency
and its license, and THIRD-PARTY.txt holds their NOTICE texts; licenses.zip holds
their original license texts, which the About dialog's Licenses tab shows.
