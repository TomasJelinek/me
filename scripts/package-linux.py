#!/usr/bin/env python3
"""Linux packages of a finished release archive: .deb, .rpm, AppImage and Snap.

Reads the Linux release tar.gz that package-release.py wrote and never builds the
application. Every file comes from that archive, checked against its BUILD-INFO.json and
the executable's recorded authorization helper digest, so the packages cannot drift from
it. See docs/release-build.md, "Linux packages".
"""

import argparse
import dataclasses
import hashlib
import importlib.util
import io
import json
import mmap
import os
import re
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import time
import urllib.request
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[1]


def _load(name, file):
    spec = importlib.util.spec_from_file_location(name, ROOT / "scripts" / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


package_release = _load("package_release", "package-release.py")

TARGET = "x86_64-unknown-linux-gnu"
APPLICATION = package_release.APPLICATION
HELPER = "midnight-elevated-listing"
SANDBOX_INSTALLER = package_release.HTML_SANDBOX_INSTALLER
APP_ID = "io.github.TomasJelinek.MidnightExplorer"
PACKAGE = "midnight-explorer"
# The installation folder of the .deb and .rpm: root-owned, so that Retry with
# authorization accepts the helper there (SECURITY.md, helper checks on Linux).
PREFIX = "/opt/midnight-explorer"
# Beside the executable: the updater leaves a package-managed copy to its package manager
# (crates/midnight-update/src/install.rs, PACKAGE_MARKER).
MARKER = "package-manager.json"
DEFAULT_FORMATS = ("deb", "rpm", "appimage")
FORMATS = (*DEFAULT_FORMATS, "snap")
HOMEPAGE = package_release.SOURCE_REPOSITORY
# The Debian Maintainer and RPM Packager field: a name and a reachable address.
MAINTAINER = "Tomas Jelinek <midnight.explorer.tj@gmail.com>"
SUMMARY = "Two-panel desktop file manager"
DESCRIPTION = (
    "Midnight Explorer is a fast, keyboard-friendly two-panel file manager. It pairs two",
    "independent panels with tabs, internal viewers (text, source, Markdown, images, PDF",
    "and HTML), verified Copy and Move, archives browsed as folders, Find, comparison",
    "tools and checksums. Viewers, filesystems and thumbnailers are separate plugin",
    "packages that run isolated from the application.",
)
DESKTOP_ENTRY = ROOT / "packaging/linux" / f"{APP_ID}.desktop"
METAINFO = ROOT / "packaging/linux" / f"{APP_ID}.metainfo.xml"
ICON = ROOT / "assets/branding/midnight-explorer.png"
RUNTIME_NOTICES = ROOT / "packaging/linux/appimage-runtime"
SNAP_METADATA = ROOT / "packaging/linux/snap.yaml"

# Runtime dependencies: the application's desktop libraries, the HTML viewer's Chromium
# (CEF) libraries and the programs the application starts, as scripts/setup-linux.sh
# installs them to run the application (tests check that both lists agree). Most are
# opened at run time (winit, the Vulkan loader, CEF's NSS), so they are declared, not
# found in the executables. A Debian alternative names a library's package before the
# 64-bit time rename of Ubuntu 24.04 and Debian 13.
DEB_DEPENDS = (
    "libfontconfig1", "libfreetype6", "libxkbcommon0", "libxkbcommon-x11-0", "libx11-6",
    "libxcursor1", "libxi6", "libxrandr2", "libxcb1", "libwayland-client0", "libudev1",
    "libvulkan1", "xdg-utils", "libnss3", "libnspr4", "libasound2t64 | libasound2",
    "libatk1.0-0t64 | libatk1.0-0", "libatk-bridge2.0-0t64 | libatk-bridge2.0-0",
    "libatspi2.0-0t64 | libatspi2.0-0", "libcups2t64 | libcups2", "libdbus-1-3", "libdrm2",
    "libexpat1", "libgbm1", "libglib2.0-0t64 | libglib2.0-0", "libpango-1.0-0", "libcairo2",
    "libxcomposite1", "libxdamage1", "libxext6", "libxfixes3",
    # Retry with authorization starts its helper through polkit's pkexec.
    "pkexec | policykit-1",
)
# Network Neighborhood and mounted SMB shares (packaging/linux/README.txt).
DEB_RECOMMENDS = ("gvfs-backends", "gvfs-fuse", "wsdd")
RPM_SONAMES = (
    "libfontconfig.so.1", "libfreetype.so.6", "libxkbcommon.so.0", "libxkbcommon-x11.so.0",
    "libX11.so.6", "libXcursor.so.1", "libXi.so.6", "libXrandr.so.2", "libxcb.so.1",
    "libwayland-client.so.0", "libudev.so.1", "libvulkan.so.1", "libnss3.so",
    "libnssutil3.so", "libsmime3.so", "libnspr4.so", "libplc4.so", "libplds4.so",
    "libasound.so.2", "libatk-1.0.so.0", "libatk-bridge-2.0.so.0", "libatspi.so.0",
    "libcups.so.2", "libdbus-1.so.3", "libdrm.so.2", "libexpat.so.1", "libgbm.so.1",
    "libglib-2.0.so.0", "libgobject-2.0.so.0", "libgio-2.0.so.0", "libpango-1.0.so.0",
    "libcairo.so.2", "libXcomposite.so.1", "libXdamage.so.1", "libXext.so.6",
    "libXfixes.so.3",
)
# Programs by path where distributions name their packages differently (pkexec is in
# polkit on Fedora and openSUSE); hicolor-icon-theme owns the icon folders.
RPM_REQUIRES = (*(f"{name}()(64bit)" for name in RPM_SONAMES), "xdg-utils", "/usr/bin/pkexec",
                "hicolor-icon-theme")
RPM_RECOMMENDS = ("gvfs-smb", "gvfs-fuse", "wsdd")

# The Debian package of every library outside the payload that a payload ELF file names
# in DT_NEEDED. An unknown one stops packaging, so a new link dependency is declared.
GLIBC_SONAMES = ("libc.so.6", "libm.so.6", "libdl.so.2", "libpthread.so.0", "librt.so.1",
                 "ld-linux-x86-64.so.2", "libresolv.so.2", "libutil.so.1")
DEB_SONAMES = {
    **dict.fromkeys(GLIBC_SONAMES, "libc6"),
    "libgcc_s.so.1": "libgcc-s1",
    "libstdc++.so.6": "libstdc++6",
    "libz.so.1": "zlib1g",
    "libfontconfig.so.1": "libfontconfig1", "libfreetype.so.6": "libfreetype6",
    "libxkbcommon.so.0": "libxkbcommon0", "libxkbcommon-x11.so.0": "libxkbcommon-x11-0",
    "libX11.so.6": "libx11-6", "libX11-xcb.so.1": "libx11-xcb1", "libXcursor.so.1": "libxcursor1",
    "libXi.so.6": "libxi6", "libXrandr.so.2": "libxrandr2", "libxcb.so.1": "libxcb1",
    "libwayland-client.so.0": "libwayland-client0", "libudev.so.1": "libudev1",
    "libvulkan.so.1": "libvulkan1",
    "libnss3.so": "libnss3", "libnssutil3.so": "libnss3", "libsmime3.so": "libnss3",
    "libnspr4.so": "libnspr4", "libplc4.so": "libnspr4", "libplds4.so": "libnspr4",
    "libasound.so.2": "libasound2t64 | libasound2", "libatk-1.0.so.0": "libatk1.0-0t64 | libatk1.0-0",
    "libatk-bridge-2.0.so.0": "libatk-bridge2.0-0t64 | libatk-bridge2.0-0",
    "libatspi.so.0": "libatspi2.0-0t64 | libatspi2.0-0", "libcups.so.2": "libcups2t64 | libcups2",
    "libdbus-1.so.3": "libdbus-1-3", "libdrm.so.2": "libdrm2", "libexpat.so.1": "libexpat1",
    "libgbm.so.1": "libgbm1", "libglib-2.0.so.0": "libglib2.0-0t64 | libglib2.0-0",
    "libgobject-2.0.so.0": "libglib2.0-0t64 | libglib2.0-0",
    "libgio-2.0.so.0": "libglib2.0-0t64 | libglib2.0-0", "libpango-1.0.so.0": "libpango-1.0-0",
    "libcairo.so.2": "libcairo2", "libXcomposite.so.1": "libxcomposite1",
    "libXdamage.so.1": "libxdamage1", "libXext.so.6": "libxext6", "libXfixes.so.3": "libxfixes3",
}

# The AppImage type 2 runtime that begins every AppImage, and the corresponding source
# that releases publish beside it (packaging/linux/appimage-runtime/source.md).
APPIMAGE_RUNTIME = {
    "name": "runtime-x86_64-20251108",
    "url": "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
    "sha256": "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
}
APPIMAGE_RUNTIME_SOURCES = (
    {"name": "type2-runtime-dd6cebedcbddde9c82f89b011e8e1d40b6e43868.tar.gz",
     "url": "https://github.com/AppImage/type2-runtime/archive/dd6cebedcbddde9c82f89b011e8e1d40b6e43868.tar.gz",
     "sha256": "f5fec23be76e50e2445ed2d018bac49b367490fc483c62c4637e99ec705d27ba"},
    {"name": "fuse-3.15.0.tar.xz",
     "url": "https://github.com/libfuse/libfuse/releases/download/fuse-3.15.0/fuse-3.15.0.tar.xz",
     "sha256": "70589cfd5e1cff7ccd6ac91c86c01be340b227285c5e200baa284e401eea2ca0"},
    {"name": "squashfuse-0.5.2.tar.gz",
     "url": "https://github.com/vasi/squashfuse/archive/0.5.2.tar.gz",
     "sha256": "db0238c5981dabbd80ee09ae15387f390091668ca060a7bc38047912491443d3"},
)
TOOL_CACHE = ROOT / ".tools/appimage"
# rpmbuild in a container when the host has none (`--rpmbuild docker:IMAGE`).
RPMBUILD_IMAGE = "fedora:44"


def artifact_name(version, kind):
    """The file name of a package: the release archive's name with the format's suffix."""
    suffix = {"deb": "deb", "rpm": "rpm", "appimage": "AppImage", "snap": "snap"}[kind]
    return f"{PACKAGE}-{version}-{TARGET}.{suffix}"


def source_bundle_name(version):
    return f"{PACKAGE}-{version}-appimage-runtime-source.tar"


def check_version(version):
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?", version):
        raise ValueError(f"Expected a release version such as 0.6.7 or 1.0.0-rc.1: {version!r}")
    return version


def package_version(version):
    """The version in Debian and RPM: a pre-release sorts before its release with '~'."""
    return check_version(version).replace("-", "~")


# ---------------------------------------------------------------------------- release

@dataclasses.dataclass
class Release:
    folder: Path
    version: str
    info: dict
    mtime: int


def records(value):
    """Every object below `value` with a `path` and a `sha256` (BUILD-INFO file records)."""
    if isinstance(value, dict):
        if isinstance(value.get("path"), str) and isinstance(value.get("sha256"), str):
            yield value
        for item in value.values():
            yield from records(item)
    elif isinstance(value, list):
        for item in value:
            yield from records(item)


def extract_release(archive, destination, maximum=65536):
    """Extracts the release tar.gz below `destination`, refusing anything but its layout.

    The archive has one root folder named after it, folders of mode 0755 and regular files
    of mode 0755 or 0644 with portable names, as package-release.py writes it.
    """
    archive = Path(archive)
    match = re.fullmatch(rf"{PACKAGE}-(.+)-{re.escape(TARGET)}\.tar\.gz", archive.name)
    if not match:
        raise ValueError(f"Expected {PACKAGE}-VERSION-{TARGET}.tar.gz: {archive.name}")
    version = check_version(match.group(1))
    root = f"{PACKAGE}-{version}-{TARGET}"
    destination = Path(destination)
    destination.mkdir(parents=True)
    mtime = 0
    with tarfile.open(archive, "r:gz") as bundle:
        for count, member in enumerate(bundle, 1):
            if count > maximum:
                raise ValueError("Release archive entry limit exceeded")
            name = PurePosixPath(member.name)
            if name.is_absolute() or not name.parts or name.parts[0] != root:
                raise ValueError(f"Release archive entry outside {root}/: {member.name}")
            for part in name.parts:
                package_release.portable_component(part)
            target = destination.joinpath(*name.parts)
            mode = stat.S_IMODE(member.mode)
            if member.isdir():
                if mode != 0o755:
                    raise ValueError(f"Release folder mode {mode:o} is not 755: {member.name}")
                target.mkdir(mode=0o755, exist_ok=True)
                target.chmod(0o755)
            elif member.isfile():
                if mode not in (0o755, 0o644):
                    raise ValueError(f"Release file mode {mode:o} is not 755 or 644: {member.name}")
                target.parent.mkdir(parents=True, exist_ok=True)
                with bundle.extractfile(member) as source, target.open("xb") as output:
                    shutil.copyfileobj(source, output)
                target.chmod(mode)
                if name.parts[1:] == ("BUILD-INFO.json",):
                    mtime = int(member.mtime)
            else:
                raise ValueError(f"Release archive entry is not a file or folder: {member.name}")
    folder = destination / root
    if not folder.is_dir():
        raise ValueError(f"Release archive has no {root}/ folder")
    return folder, version, mtime


def check_release(folder, version, *, validate_modules=True):
    """BUILD-INFO.json names this version, target and executable, every file record matches,
    and the executable records the digest of the helper beside it."""
    info = json.loads((folder / "BUILD-INFO.json").read_text(encoding="utf-8"))
    if (info.get("version"), info.get("target"), info.get("binary")) != (version, TARGET, APPLICATION):
        raise ValueError("BUILD-INFO.json does not name this version, target and executable")
    if package_release.sha256_file(folder / APPLICATION) != info.get("binary_sha256"):
        raise ValueError("The executable's SHA-256 differs from BUILD-INFO.json")
    for record in records(info):
        path = folder.joinpath(*PurePosixPath(record["path"]).parts)
        if (not path.is_file() or package_release.sha256_file(path) != record["sha256"]
                or ("bytes" in record and path.stat().st_size != record["bytes"])):
            raise ValueError(f"Release file differs from BUILD-INFO.json: {record['path']}")
    package_release.check_authorization_helper_digest(folder / APPLICATION, folder / HELPER)
    if (folder / MARKER).exists():
        raise ValueError(f"A release archive never contains {MARKER}")
    if validate_modules:
        package_release.validate_runtime_installation(folder, TARGET)
    return info


def read_release(archive, work, *, validate_modules=True):
    folder, version, mtime = extract_release(archive, Path(work) / "release")
    info = check_release(folder, version, validate_modules=validate_modules)
    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    return Release(folder, version, info, int(epoch) if epoch else mtime)


# ---------------------------------------------------------------------------- payload

@dataclasses.dataclass(frozen=True)
class Entry:
    """One installed object: `path` is absolute (/opt/...) for the system packages and
    relative to the AppDir for the AppImage."""
    path: str
    kind: str  # "dir", "file" or "link"
    mode: int = 0o755
    source: Path | None = None
    data: bytes | None = None
    target: str | None = None

    def size(self):
        if self.kind != "file":
            return 0
        return len(self.data) if self.data is not None else self.source.stat().st_size

    def open(self):
        return io.BytesIO(self.data) if self.data is not None else self.source.open("rb")


def release_entries(release, prefix, exclude=()):
    """The release folder's files and folders below `prefix`, without BUILD-INFO.json (the
    updater swaps in place only a folder with it) and the names in `exclude`."""
    skip = {"BUILD-INFO.json", *exclude}
    entries = [Entry(prefix, "dir")]
    pending = [release.folder]
    while pending:
        folder = pending.pop()
        for path in sorted(folder.iterdir()):
            relative = path.relative_to(release.folder).as_posix()
            if relative in skip:
                continue
            metadata = path.lstat()
            install = f"{prefix}/{relative}"
            if stat.S_ISDIR(metadata.st_mode):
                entries.append(Entry(install, "dir"))
                pending.append(path)
            elif stat.S_ISREG(metadata.st_mode):
                entries.append(Entry(install, "file", stat.S_IMODE(metadata.st_mode), source=path))
            else:
                raise ValueError(f"Unexpected release entry: {path}")
    return entries


def marker(manager, version):
    return (json.dumps({"schema": 1, "manager": manager, "package": PACKAGE, "version": version},
                       indent=2) + "\n").encode()


def metainfo(version, mtime):
    """The AppStream metadata with this release's version and date."""
    text = METAINFO.read_text(encoding="utf-8")
    date = time.strftime("%Y-%m-%d", time.gmtime(mtime))
    release = (f'  <releases>\n    <release version="{version}" date="{date}">\n'
               f'      <url type="details">{HOMEPAGE}/releases/tag/v{version}</url>\n'
               f'    </release>\n  </releases>\n')
    if text.count("</component>") != 1 or "<releases>" in text:
        raise ValueError("Unexpected metainfo template")
    return text.replace("</component>", release + "</component>").encode()


def copyright_text(version):
    return (
        "Midnight Explorer\n"
        f"Source: {HOMEPAGE}/tree/v{version}\n\n"
        "Midnight Explorer and its plugins are licensed under the GNU General Public\n"
        "License, version 3 or (at your option) any later version, with no warranty; the\n"
        f"text is {PREFIX}/LICENSE. The released program combines Slint under its\n"
        "GPL-3.0-only option and is conveyed under GPL version 3.\n\n"
        f"Third-party components: {PREFIX}/THIRD-PARTY.txt and THIRD-PARTY.json, with the\n"
        f"original license texts in {PREFIX}/licenses.zip and each plugin's own notices.\n"
        "BUILD-INFO.json here records the packaged revision and the release's file hashes.\n"
    ).encode()


def system_payload(release, manager):
    """The .deb and .rpm contents: the release below /opt/midnight-explorer, the command in
    /usr/bin and the desktop integration files in /usr/share."""
    entries = release_entries(release, PREFIX)
    share = "/usr/share"
    doc = f"{share}/doc/{PACKAGE}"
    entries += [
        Entry(f"{PREFIX}/{MARKER}", "file", 0o644, data=marker(manager, release.version)),
        Entry(f"/usr/bin/{APPLICATION}", "link", 0o777, target=f"{PREFIX}/{APPLICATION}"),
        Entry(f"{share}/applications/{APP_ID}.desktop", "file", 0o644, source=DESKTOP_ENTRY),
        Entry(f"{share}/icons/hicolor/256x256/apps/{APP_ID}.png", "file", 0o644, source=ICON),
        Entry(f"{share}/metainfo/{APP_ID}.metainfo.xml", "file", 0o644,
              data=metainfo(release.version, release.mtime)),
        Entry(doc, "dir"),
        Entry(f"{doc}/copyright", "file", 0o644, data=copyright_text(release.version)),
        Entry(f"{doc}/BUILD-INFO.json", "file", 0o644, source=release.folder / "BUILD-INFO.json"),
    ]
    return with_parents(entries)


def appimage_payload(release):
    """The AppDir: the release below opt/midnight-explorer, started by AppRun.

    Without the authorization helper and the AppArmor installer: the image is mounted
    nosuid below a world-writable temporary folder for each start, where Retry with
    authorization and a fixed AppArmor path cannot apply.
    """
    prefix = f"opt/{PACKAGE}"
    entries = release_entries(release, prefix, exclude=(HELPER, SANDBOX_INSTALLER))
    entries += [
        Entry(f"{prefix}/{MARKER}", "file", 0o644, data=marker("appimage", release.version)),
        Entry("AppRun", "link", 0o777, target=f"{prefix}/{APPLICATION}"),
        Entry(f"{APP_ID}.desktop", "file", 0o644, source=DESKTOP_ENTRY),
        Entry(f"{APP_ID}.png", "file", 0o644, source=ICON),
        Entry(".DirIcon", "link", 0o777, target=f"{APP_ID}.png"),
        Entry(f"usr/share/applications/{APP_ID}.desktop", "file", 0o644, source=DESKTOP_ENTRY),
        Entry(f"usr/share/icons/hicolor/256x256/apps/{APP_ID}.png", "file", 0o644, source=ICON),
        Entry(f"usr/share/metainfo/{APP_ID}.appdata.xml", "file", 0o644,
              data=metainfo(release.version, release.mtime)),
        Entry(f"usr/share/doc/{PACKAGE}/BUILD-INFO.json", "file", 0o644,
              source=release.folder / "BUILD-INFO.json"),
    ]
    for notice in sorted(RUNTIME_NOTICES.iterdir()):
        entries.append(Entry(f"usr/share/doc/appimage-runtime/{notice.name}", "file", 0o644,
                             source=notice))
    return with_parents(entries)


def snap_payload(release):
    """The classic Snap uses the host desktop runtime, like the release archive."""
    prefix = PREFIX.lstrip("/")
    # The privileged helper and Chromium's AppArmor setup are qualified for other layouts.
    entries = release_entries(release, prefix, exclude=(
        HELPER, SANDBOX_INSTALLER, "viewers/midnight-viewer-html",
    ))
    metadata = SNAP_METADATA.read_text(encoding="utf-8").replace("@VERSION@", release.version)
    desktop = (DESKTOP_ENTRY.read_text(encoding="utf-8")
               .replace(f"TryExec={APPLICATION}\n", "")
               .replace(f"Icon={APP_ID}\n", "Icon=${SNAP}/meta/gui/icon.png\n"))
    entries += [
        Entry(f"{prefix}/{MARKER}", "file", 0o644, data=marker("snap", release.version)),
        Entry("meta/snap.yaml", "file", 0o644, data=metadata.encode()),
        Entry(f"meta/gui/{PACKAGE}.desktop", "file", 0o644, data=desktop.encode()),
        Entry("meta/gui/icon.png", "file", 0o644, source=ICON),
        Entry(f"usr/share/doc/{PACKAGE}/BUILD-INFO.json", "file", 0o644,
              source=release.folder / "BUILD-INFO.json"),
    ]
    return with_parents(entries)


def with_parents(entries):
    """`entries` with every missing parent folder (mode 0755), sorted so that a folder
    precedes its contents; a path given twice is refused."""
    paths = {}
    for entry in entries:
        if entry.path in paths:
            raise ValueError(f"Duplicate package path: {entry.path}")
        paths[entry.path] = entry
    for entry in list(paths.values()):
        for parent in PurePosixPath(entry.path).parents:
            if str(parent) in ("/", "."):
                continue
            existing = paths.setdefault(str(parent), Entry(str(parent), "dir"))
            if existing.kind != "dir":
                raise ValueError(f"Package path is both a file and a folder: {parent}")
    return sorted(paths.values(), key=lambda entry: PurePosixPath(entry.path).parts)


def materialize(entries, root):
    """Writes `entries` below the new folder `root` with exactly their modes."""
    root = Path(root)
    root.mkdir(mode=0o755)
    root.chmod(0o755)
    for entry in entries:
        path = root / entry.path.lstrip("/")
        if entry.kind == "dir":
            path.mkdir(mode=0o755)
            path.chmod(0o755)
        elif entry.kind == "link":
            path.symlink_to(entry.target)
        else:
            with entry.open() as source, path.open("xb") as output:
                shutil.copyfileobj(source, output)
            path.chmod(entry.mode)
    return root


# ------------------------------------------------------------------------ dependencies

def elf_dependencies(path):
    """(DT_SONAME, DT_NEEDED names, (library, version) needs) of a 64-bit little-endian ELF
    file, read from its section headers; None for any other file."""
    with path.open("rb") as stream:
        if stream.read(4) != b"\x7fELF":
            return None
        if path.stat().st_size < 64:
            raise ValueError(f"Truncated ELF file: {path}")
        with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as data:
            if data[4] != 2 or data[5] != 1:
                raise ValueError(f"Expected a 64-bit little-endian ELF file: {path}")
            offset, = struct.unpack_from("<Q", data, 0x28)
            size, count = struct.unpack_from("<HH", data, 0x3A)
            sections = [struct.unpack_from("<IIQQQQIIQQ", data, offset + size * index)
                        for index in range(count)]

            def string(table, position):
                start = sections[table][4] + position
                return data[start:data.find(b"\0", start)].decode("utf-8")

            soname, needed, versions = None, [], set()
            for _, kind, _, _, start, length, link, info, _, _ in sections:
                if kind == 6:  # SHT_DYNAMIC
                    for position in range(start, start + length, 16):
                        tag, value = struct.unpack_from("<qQ", data, position)
                        if tag == 0:
                            break
                        if tag == 1:
                            needed.append(string(link, value))
                        elif tag == 14:
                            soname = string(link, value)
                elif kind == 0x6FFFFFFE:  # SHT_GNU_verneed, `info` entries
                    position = start
                    for _ in range(info):
                        _, aux_count, file, aux, following = struct.unpack_from("<HHIII", data, position)
                        library = string(link, file)
                        entry = position + aux
                        for _ in range(aux_count):
                            _, _, _, name, step = struct.unpack_from("<IHHII", data, entry)
                            versions.add((library, string(link, name)))
                            if not step:
                                break
                            entry += step
                        if not following:
                            break
                        position += following
    return soname, needed, versions


def version_key(text):
    return tuple(int(part) for part in re.findall(r"\d+", text))


def scan_payload(entries):
    """The libraries outside the payload that its ELF files link and the newest glibc
    symbol version they need."""
    provided, needed, glibc = set(), set(), "2.2.5"
    for entry in entries:
        if entry.kind != "file" or entry.source is None:
            continue
        provided.add(PurePosixPath(entry.path).name)
        found = elf_dependencies(entry.source)
        if found is None:
            continue
        soname, names, versions = found
        if soname:
            provided.add(soname)
        needed.update(names)
        for library, version in versions:
            if library in GLIBC_SONAMES and version.startswith("GLIBC_") and version[6:7].isdigit():
                glibc = max(glibc, version[6:], key=version_key)
    external = needed - provided
    unknown = sorted(external - DEB_SONAMES.keys())
    if unknown:
        raise ValueError("Payload links libraries without a declared package (add them to "
                         "DEB_SONAMES and the RPM requirements): " + ", ".join(unknown))
    return sorted(external), glibc


def deb_depends(external, glibc):
    depends = [f"libc6 (>= {glibc})"]
    for name in external:
        package = DEB_SONAMES[name]
        if package != "libc6" and package not in depends:
            depends.append(package)
    for package in DEB_DEPENDS:
        if package not in depends:
            depends.append(package)
    return depends


def rpm_requires(external, glibc):
    requires = [f"libc.so.6(GLIBC_{glibc})(64bit)"]
    for name in external:
        capability = f"{name}()(64bit)"
        if capability not in requires:
            requires.append(capability)
    for capability in RPM_REQUIRES:
        if capability not in requires:
            requires.append(capability)
    return requires


# --------------------------------------------------------------------------------- deb

def tar_member(entry, name, mtime):
    info = tarfile.TarInfo(name)
    info.mtime = mtime
    info.uid = info.gid = 0
    info.uname = info.gname = "root"
    info.mode = entry.mode
    if entry.kind == "dir":
        info.type = tarfile.DIRTYPE
        info.name = name.rstrip("/") + "/"
    elif entry.kind == "link":
        info.type = tarfile.SYMTYPE
        info.linkname = entry.target
    else:
        info.size = entry.size()
    return info


def tar_xz(members, mtime):
    """A GNU tar compressed with xz: `members` are (entry, name) pairs."""
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:xz", format=tarfile.GNU_FORMAT, preset=6) as bundle:
        for entry, name in members:
            info = tar_member(entry, name, mtime)
            if entry.kind == "file":
                with entry.open() as source:
                    bundle.addfile(info, source)
            else:
                bundle.addfile(info)
    return buffer.getvalue()


def ar_archive(members, mtime):
    """A System V ar archive of (name, data) pairs, as dpkg reads it."""
    out = [b"!<arch>\n"]
    for name, data in members:
        header = (f"{name:<16}{mtime:<12}{0:<6}{0:<6}{'100644':<8}{len(data):<10}`\n").encode()
        if len(header) != 60:
            raise ValueError(f"ar header overflow: {name}")
        out += [header, data, b"\n" if len(data) % 2 else b""]
    return b"".join(out)


def deb_control(version, depends, installed_kib):
    lines = [
        f"Package: {PACKAGE}",
        f"Version: {package_version(version)}",
        "Architecture: amd64",
        f"Maintainer: {MAINTAINER}",
        f"Installed-Size: {installed_kib}",
        "Depends: " + ", ".join(depends),
        "Recommends: " + ", ".join(DEB_RECOMMENDS),
        "Section: utils",
        "Priority: optional",
        f"Homepage: {HOMEPAGE}",
        f"Description: {SUMMARY}",
        *(f" {line}" for line in DESCRIPTION),
    ]
    return ("\n".join(lines) + "\n").encode()


def write_deb(entries, version, depends, output, mtime):
    files = [entry for entry in entries if entry.kind == "file"]
    installed = sum((entry.size() + 1023) // 1024 for entry in files) + len(entries)
    sums = []
    for entry in files:
        with entry.open() as source:
            sums.append(f"{hashlib.file_digest(source, 'md5').hexdigest()}  {entry.path.lstrip('/')}\n")
    control_entries = [
        (Entry(".", "dir"), "./"),
        (Entry("control", "file", 0o644, data=deb_control(version, depends, installed)), "./control"),
        (Entry("md5sums", "file", 0o644, data="".join(sums).encode()), "./md5sums"),
    ]
    data = tar_xz([(Entry(".", "dir"), "./")] + [(entry, "." + entry.path) for entry in entries], mtime)
    control = tar_xz(control_entries, mtime)
    output.write_bytes(ar_archive([("debian-binary", b"2.0\n"), ("control.tar.xz", control),
                                   ("data.tar.xz", data)], mtime))


# --------------------------------------------------------------------------------- rpm

def rpm_spec(version, requires, entries, payload):
    """The spec that packages the prepared `payload` tree exactly: no build, no automatic
    dependencies (the bundled libraries are private), no stripping, no debug package
    and no rewriting of files (the release's hashes and CEF's runtime inventory hold)."""
    owned = sorted({entry.path for entry in entries
                    if entry.path in (PREFIX, f"/usr/share/doc/{PACKAGE}")
                    or (entry.kind != "dir" and not entry.path.startswith((PREFIX + "/",
                                                                           f"/usr/share/doc/{PACKAGE}/")))})
    for path in owned:
        if re.search(r"[\s%*?\[\]{}\\\"']", path):
            raise ValueError(f"Path cannot be named in a spec: {path}")
    lines = [
        "%global debug_package %{nil}",
        "%global __os_install_post %{nil}",
        "%global __spec_install_post %{nil}",
        "%global __arch_install_post %{nil}",
        "%global _build_id_links none",
        "%global _binary_payload w19T.zstdio",
        "%global source_date_epoch_from_changelog 0",
        "%global use_source_date_epoch_as_buildtime 1",
        "%global clamp_mtime_to_source_date_epoch 1",
        "%global _buildhost reproducible",
        f"Name: {PACKAGE}",
        f"Version: {package_version(version)}",
        "Release: 1",
        f"Summary: {SUMMARY}",
        "License: GPL-3.0-or-later",
        f"URL: {HOMEPAGE}",
        f"Packager: {MAINTAINER}",
        "BuildArch: x86_64",
        "AutoReqProv: no",
        *(f"Requires: {capability}" for capability in requires),
        *(f"Recommends: {name}" for name in RPM_RECOMMENDS),
        "",
        "%description",
        *DESCRIPTION,
        "",
        "%install",
        f"cp -a {payload}/. %{{buildroot}}/",
        "",
        "%files",
        "%defattr(-,root,root,-)",
        *owned,
        "",
    ]
    return "\n".join(lines)


def find_rpmbuild(choice):
    """`rpmbuild` on the host, or `docker:IMAGE` to run it in a container."""
    if choice and choice.startswith("docker:"):
        return choice
    found = shutil.which(choice or "rpmbuild")
    if found:
        return found
    raise ValueError("rpmbuild is not installed: install rpm-build (Fedora), rpm (Ubuntu) or "
                     f"pass --rpmbuild docker:{RPMBUILD_IMAGE}")


def write_rpm(entries, version, requires, output, mtime, work, rpmbuild):
    top = work / "rpm"
    for folder in ("SPECS", "RPMS", "BUILD", "BUILDROOT", "SOURCES", "SRPMS"):
        (top / folder).mkdir(parents=True)
    materialize(entries, top / "payload")
    inside = "/work" if rpmbuild.startswith("docker:") else str(top)
    spec = top / "SPECS" / f"{PACKAGE}.spec"
    spec.write_text(rpm_spec(version, requires, entries, f"{inside}/payload"), encoding="utf-8")
    command = ["rpmbuild", "-bb", "--define", f"_topdir {inside}", "--target", "x86_64",
               f"{inside}/SPECS/{PACKAGE}.spec"]
    environment = {**os.environ, "SOURCE_DATE_EPOCH": str(mtime)}
    if rpmbuild.startswith("docker:"):
        script = ("set -e; dnf -q -y install rpm-build >/dev/null; status=0; "
                  + " ".join(f"'{part}'" for part in command)
                  + f" || status=$?; chown -R {os.getuid()}:{os.getgid()} /work; exit $status")
        command = ["docker", "run", "--rm", "-e", f"SOURCE_DATE_EPOCH={mtime}",
                   "-v", f"{top}:/work", rpmbuild[len("docker:"):], "sh", "-c", script]
    else:
        command[0] = rpmbuild
    subprocess.run(command, check=True, env=environment)
    built = sorted((top / "RPMS").rglob("*.rpm"))
    if len(built) != 1:
        raise ValueError(f"rpmbuild produced {len(built)} packages")
    shutil.move(built[0], output)



# ---------------------------------------------------------------------------- AppImage

def fetch(item, cache=TOOL_CACHE):
    """A pinned download in the tool cache, checked against its SHA-256 at every use."""
    cache = package_release.real_directory(cache, "Tool cache") if cache.exists() else cache
    cache.mkdir(parents=True, exist_ok=True)
    path = cache / item["name"]
    if not path.exists():
        partial = path.with_name(path.name + ".part")
        request = urllib.request.Request(item["url"], headers={"User-Agent": "midnight-explorer-packaging"})
        with urllib.request.urlopen(request, timeout=120) as response, partial.open("wb") as output:
            shutil.copyfileobj(response, output)
        partial.replace(path)
    actual = package_release.sha256_file(path)
    if actual != item["sha256"]:
        raise ValueError(f"{path.name}: SHA-256 {actual}, expected {item['sha256']}; delete it to download again")
    return path


def write_appimage(entries, output, mtime, work, runtime, mksquashfs="mksquashfs"):
    work.mkdir(parents=True)
    appdir = materialize(entries, work / "AppDir")
    image = work / "payload.squashfs"
    subprocess.run([mksquashfs, str(appdir), str(image), "-root-owned", "-noappend", "-no-xattrs",
                    "-comp", "zstd", "-Xcompression-level", "19", "-b", "1M",
                    "-mkfs-time", str(mtime), "-all-time", str(mtime), "-quiet", "-no-progress"],
                   check=True)
    with output.open("xb") as target:
        for part in (runtime, image):
            with part.open("rb") as source:
                shutil.copyfileobj(source, target)
    output.chmod(0o755)


def write_source_bundle(output, sources, mtime):
    """The runtime's corresponding source archives and notices, in one uncompressed tar."""
    root = output.name.removesuffix(".tar")
    with tarfile.open(output, "x", format=tarfile.GNU_FORMAT) as bundle:
        items = [(path, path.name) for path in sources]
        items += [(path, f"notices/{path.name}") for path in sorted(RUNTIME_NOTICES.iterdir())]
        for path, name in items:
            entry = Entry(name, "file", 0o644, source=path)
            with entry.open() as source:
                bundle.addfile(tar_member(entry, f"{root}/{name}", mtime), source)


# ------------------------------------------------------------------------------ checks

def validate_metadata(entries, work):
    """desktop-file-validate and appstreamcli on the packaged files, where installed."""
    checks = []
    for entry in entries:
        if entry.path.endswith(".desktop"):
            checks.append(("desktop-file-validate", entry))
        elif entry.path.endswith((".metainfo.xml", ".appdata.xml")):
            checks.append(("appstreamcli", entry))
    folder = work / "metadata"
    folder.mkdir(exist_ok=True)
    for tool, entry in checks:
        if not shutil.which(tool):
            print(f"note: {tool} is not installed; {PurePosixPath(entry.path).name} not validated",
                  file=sys.stderr)
            continue
        copy = folder / PurePosixPath(entry.path).name
        with entry.open() as source:
            contents = source.read()
        if entry.path.startswith("meta/gui/"):
            # snapd expands ${SNAP} in the icon path before exporting the desktop entry.
            contents = contents.replace(b"\nIcon=${SNAP}/", f"\nIcon=/snap/{PACKAGE}/current/".encode())
        copy.write_bytes(contents)
        command = [tool, str(copy)] if tool != "appstreamcli" else [tool, "validate", "--no-net", str(copy)]
        subprocess.run(command, check=True, stdout=subprocess.DEVNULL)


# -------------------------------------------------------------------------------- main

def build(archive, formats, output, *, rpmbuild=None, keep_work=False, validate_modules=True,
          mksquashfs="mksquashfs"):
    archive = Path(archive).absolute()
    output = package_release.build_output(output or archive.parent, ROOT)
    output.mkdir(parents=True, exist_ok=True)
    match = re.fullmatch(rf"{PACKAGE}-(.+)-{re.escape(TARGET)}\.tar\.gz", archive.name)
    version = check_version(match.group(1)) if match else None
    if version is None:
        raise ValueError(f"Expected {PACKAGE}-VERSION-{TARGET}.tar.gz: {archive.name}")
    targets = {kind: output / artifact_name(version, kind) for kind in formats}
    if "appimage" in formats:
        targets["source"] = output / source_bundle_name(version)
    for path in targets.values():
        if path.exists():
            raise FileExistsError(path)
    if "rpm" in formats:
        rpmbuild = find_rpmbuild(rpmbuild)
    if "appimage" in formats and not shutil.which(mksquashfs):
        raise ValueError("mksquashfs is not installed: install squashfs-tools")
    if "snap" in formats and not (shutil.which("snap") and shutil.which("mksquashfs")):
        raise ValueError("Snap packaging requires snapd and squashfs-tools")
    work = output / f"linux-packages-{version}.work"
    if work.exists():
        shutil.rmtree(work)
    release = read_release(archive, work, validate_modules=validate_modules)
    written = []
    try:
        for kind in formats:
            if kind == "appimage":
                entries = appimage_payload(release)
            elif kind == "snap":
                entries = snap_payload(release)
            else:
                entries = system_payload(release, kind)
            validate_metadata(entries, work)
            if kind == "deb":
                external, glibc = scan_payload(entries)
                write_deb(entries, version, deb_depends(external, glibc), targets["deb"], release.mtime)
            elif kind == "rpm":
                external, glibc = scan_payload(entries)
                write_rpm(entries, version, rpm_requires(external, glibc), targets["rpm"],
                          release.mtime, work / "rpm-build", rpmbuild)
            elif kind == "appimage":
                runtime = fetch(APPIMAGE_RUNTIME)
                sources = [fetch(item, TOOL_CACHE / "src") for item in APPIMAGE_RUNTIME_SOURCES]
                write_appimage(entries, targets["appimage"], release.mtime, work / "appimage",
                               runtime, mksquashfs)
                write_source_bundle(targets["source"], sources, release.mtime)
                written.append(targets["source"])
            else:
                stage = materialize(entries, work / "snap")
                subprocess.run(["snap", "pack", f"--filename={targets[kind].name}",
                                str(stage), str(output)], check=True, stdout=subprocess.DEVNULL)
            written.append(targets[kind])
    except BaseException:
        # All or nothing: a refused or interrupted run leaves no package behind, so the
        # next run does not stop at an existing file.
        for path in targets.values():
            path.unlink(missing_ok=True)
        raise
    finally:
        if not keep_work:
            shutil.rmtree(work, ignore_errors=True)
    return written


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    make = commands.add_parser("build", help="Write the packages of a release archive")
    make.add_argument("--archive", type=Path, required=True,
                      help=f"the release's {PACKAGE}-VERSION-{TARGET}.tar.gz")
    make.add_argument("--formats", default=",".join(DEFAULT_FORMATS),
                      help="comma-separated: deb, rpm, appimage, snap (default: deb,rpm,appimage)")
    make.add_argument("--output", type=Path, help="folder below _build; default: the archive's")
    make.add_argument("--rpmbuild", help=f"rpmbuild program, or docker:IMAGE (such as docker:{RPMBUILD_IMAGE})")
    make.add_argument("--keep-work", action="store_true", help="keep the work folder for inspection")
    depends = commands.add_parser("depends", help="Print the declared runtime packages")
    depends.add_argument("--format", choices=("deb", "rpm"), required=True)
    args = parser.parse_args(argv)
    if args.command == "depends":
        if args.format == "deb":
            print(" ".join(package.split(" | ")[0] for package in DEB_DEPENDS))
        else:
            print(" ".join(RPM_REQUIRES))
        return 0
    if os.name == "nt":
        # The release is unpacked and its modes read back from the file system, which on
        # Windows keeps no Unix modes: the packages would carry wrong permissions.
        parser.error("Linux packages are built on Linux (Windows keeps no Unix file modes)")
    formats = tuple(dict.fromkeys(part.strip() for part in args.formats.split(",") if part.strip()))
    if not formats or set(formats) - set(FORMATS):
        parser.error(f"--formats takes {', '.join(FORMATS)}")
    for path in build(args.archive, formats, args.output, rpmbuild=args.rpmbuild,
                      keep_work=args.keep_work):
        print(path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
