"""The Linux packages (.deb, .rpm, AppImage) of a release archive: scripts/package-linux.py."""
import hashlib
import importlib.util
import io
import json
import os
import re
import shutil
import struct
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("package_linux", ROOT / "scripts/package-linux.py")
linux = importlib.util.module_from_spec(spec)
spec.loader.exec_module(linux)

VERSION = "0.6.7"
TARGET = linux.TARGET
RELEASE_ROOT = f"midnight-explorer-{VERSION}-{TARGET}"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def elf(needed=(), soname=None, versions=()):
    """A minimal 64-bit little-endian ELF image with a dynamic section and version needs:
    `versions` is (library, [version names])."""
    strings = bytearray(b"\0")
    offsets = {}

    def name(text):
        if text not in offsets:
            offsets[text] = len(strings)
            strings.extend(text.encode() + b"\0")
        return offsets[text]

    dynamic = b"".join(struct.pack("<qQ", 1, name(library)) for library in needed)
    if soname:
        dynamic += struct.pack("<qQ", 14, name(soname))
    dynamic += struct.pack("<qQ", 0, 0)
    verneed = bytearray()
    for index, (library, names) in enumerate(versions):
        last = index == len(versions) - 1
        size = 16 + 16 * len(names)
        verneed += struct.pack("<HHIII", 1, len(names), name(library), 16, 0 if last else size)
        for position, version in enumerate(names):
            verneed += struct.pack("<IHHII", 0, 0, position + 2, name(version),
                                   0 if position == len(names) - 1 else 16)
    data_start = 64
    blobs = [bytes(strings), dynamic, bytes(verneed)]
    offsets_in_file, position = [], data_start
    for blob in blobs:
        offsets_in_file.append(position)
        position += len(blob)
    section_offset = position
    header = bytearray(64)
    header[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<Q", header, 0x28, section_offset)
    struct.pack_into("<HHH", header, 0x3A, 64, 4, 0)
    section = struct.Struct("<IIQQQQIIQQ")
    sections = [section.pack(0, 0, 0, 0, 0, 0, 0, 0, 0, 0),
                section.pack(0, 3, 0, 0, offsets_in_file[0], len(blobs[0]), 0, 0, 1, 0),
                section.pack(0, 6, 0, 0, offsets_in_file[1], len(blobs[1]), 1, 0, 8, 16),
                section.pack(0, 0x6FFFFFFE, 0, 0, offsets_in_file[2], len(blobs[2]), 1,
                             len(versions), 4, 0)]
    return bytes(header) + b"".join(blobs) + b"".join(sections)


def release_files(executable=None, helper=b"helper", extra=None):
    """The files of a small release folder: (path, data, mode)."""
    executable = executable or elf(["libc.so.6", "libgcc_s.so.1"],
                                   versions=[("libc.so.6", ["GLIBC_2.34", "GLIBC_2.39"])])
    executable += f"MIDNIGHT_AUTHORIZATION_HELPER_SHA256={sha256(helper)};".encode()
    viewer = elf(["libc.so.6", "libbundled.so"], soname="libviewer.so")
    files = [("midnight-explorer", executable, 0o755), ("midnight-elevated-listing", helper, 0o755),
             ("install-html-viewer-apparmor.sh", b"#!/usr/bin/env bash\n", 0o755),
             ("README.txt", b"readme\n", 0o644), ("LICENSE", b"GPL\n", 0o644),
             ("viewers/basic/libviewer.so", viewer, 0o644),
             ("viewers/basic/libbundled.so", elf(soname="libbundled.so"), 0o644),
             ("viewers/basic/third-party.md", b"notices\n", 0o644),
             *(extra or [])]
    info = {"version": VERSION, "target": TARGET, "binary": "midnight-explorer",
            "binary_sha256": sha256(executable),
            "authorization_helper": {"path": "midnight-elevated-listing", "bytes": len(helper),
                                     "sha256": sha256(helper), "executable": True},
            "viewer_plugins": [{"id": "basic", "files": [
                {"path": path, "bytes": len(data), "sha256": sha256(data), "executable": False}
                for path, data, _ in files if path.startswith("viewers/")]}]}
    files.append(("BUILD-INFO.json", json.dumps(info, indent=2).encode(), 0o644))
    return files


def write_archive(path, files, root=RELEASE_ROOT, folder_mode=0o755, link=None):
    with tarfile.open(path, "x:gz") as bundle:
        folders = {root}
        for name, _, _ in files:
            parts = name.split("/")[:-1]
            for index in range(len(parts)):
                folders.add("/".join([root, *parts[:index + 1]]))
        for folder in sorted(folders):
            info = tarfile.TarInfo(folder)
            info.type, info.mode, info.mtime = tarfile.DIRTYPE, folder_mode, 1_700_000_000
            bundle.addfile(info)
        for name, data, mode in files:
            info = tarfile.TarInfo(f"{root}/{name}")
            info.size, info.mode, info.mtime = len(data), mode, 1_700_000_000
            bundle.addfile(info, io.BytesIO(data))
        if link:
            info = tarfile.TarInfo(f"{root}/{link}")
            info.type, info.linkname, info.mode = tarfile.SYMTYPE, "/etc/passwd", 0o777
            bundle.addfile(info)
    return path


class Workspace(unittest.TestCase):
    def setUp(self):
        build = ROOT / "_build"
        build.mkdir(exist_ok=True)
        self.folder = Path(tempfile.mkdtemp(prefix="package-linux-test-", dir=build))
        self.addCleanup(shutil.rmtree, self.folder, True)

    def release(self, files=None, **options):
        archive = self.folder / f"{RELEASE_ROOT}.tar.gz"
        return write_archive(archive, files or release_files(), **options)

    def read(self, archive=None):
        return linux.read_release(archive or self.release(), self.folder / "work", validate_modules=False)


class DependencyListTests(unittest.TestCase):
    def setup_linux(self):
        return (ROOT / "scripts/setup-linux.sh").read_text(encoding="utf-8")

    def test_deb_depends_are_the_runtime_packages_that_setup_installs(self):
        text = self.setup_linux()
        runtime = text.split("# Package names of Ubuntu 24.04", 1)[1].split(";;", 1)[0]
        installed = set(re.findall(r"\b(lib[\w.+-]+|xdg-utils)\b", runtime))
        declared = {package.split(" | ")[0] for package in linux.DEB_DEPENDS}
        self.assertEqual(declared - {"pkexec"}, installed)
        for alternative in linux.DEB_DEPENDS:
            for package in alternative.split(" | "):
                self.assertRegex(package, r"^[a-z0-9][a-z0-9.+-]+$")

    def test_rpm_requires_are_the_runtime_capabilities_that_setup_installs(self):
        text = self.setup_linux()
        block = text.split("rpm_runtime='", 1)[1].split("'", 1)[0]
        capabilities = set(block.split())
        self.assertEqual({f"{name}()(64bit)" for name in linux.RPM_SONAMES}, capabilities)
        self.assertTrue(capabilities <= set(linux.RPM_REQUIRES))
        self.assertIn("/usr/bin/pkexec", linux.RPM_REQUIRES)
        self.assertIn("xdg-utils", linux.RPM_REQUIRES)

    def test_every_declared_soname_has_a_debian_package(self):
        self.assertTrue(set(linux.RPM_SONAMES) <= linux.DEB_SONAMES.keys())

    def test_depends_command_prints_one_installable_name_each(self):
        output = io.StringIO()
        from contextlib import redirect_stdout
        with redirect_stdout(output):
            linux.main(["depends", "--format", "deb"])
        self.assertNotIn("|", output.getvalue())
        self.assertIn("libnss3", output.getvalue().split())


class ElfTests(unittest.TestCase):
    def test_dynamic_section_and_version_needs_are_read(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "image"
            path.write_bytes(elf(["libc.so.6", "libfoo.so.1"], soname="libbar.so",
                                 versions=[("libc.so.6", ["GLIBC_2.34", "GLIBC_2.39"]),
                                           ("libm.so.6", ["GLIBC_2.29"])]))
            soname, needed, versions = linux.elf_dependencies(path)
            self.assertEqual(soname, "libbar.so")
            self.assertEqual(needed, ["libc.so.6", "libfoo.so.1"])
            self.assertEqual(versions, {("libc.so.6", "GLIBC_2.34"), ("libc.so.6", "GLIBC_2.39"),
                                        ("libm.so.6", "GLIBC_2.29")})
            path.write_bytes(b"#!/bin/sh\n")
            self.assertIsNone(linux.elf_dependencies(path))
            path.write_bytes(b"\x7fELF\x01\x01" + bytes(80))
            with self.assertRaises(ValueError):
                linux.elf_dependencies(path)

    def test_scan_needs_a_package_for_every_external_library_and_finds_the_newest_glibc(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            (folder / "app").write_bytes(elf(["libc.so.6", "libnss3.so", "libprivate.so"],
                                             versions=[("libc.so.6", ["GLIBC_2.9", "GLIBC_2.17"])]))
            (folder / "libprivate.so").write_bytes(elf(["libm.so.6"], soname="libprivate.so",
                                                       versions=[("libm.so.6", ["GLIBC_2.29"])]))
            entries = [linux.Entry(f"/opt/x/{name}", "file", 0o755, source=folder / name)
                       for name in ("app", "libprivate.so")]
            external, glibc = linux.scan_payload(entries)
            self.assertEqual(external, ["libc.so.6", "libm.so.6", "libnss3.so"])
            self.assertEqual(glibc, "2.29")
            depends = linux.deb_depends(external, glibc)
            self.assertEqual(depends[0], "libc6 (>= 2.29)")
            self.assertEqual(depends.count("libnss3"), 1)
            requires = linux.rpm_requires(external, glibc)
            self.assertEqual(requires[0], "libc.so.6(GLIBC_2.29)(64bit)")
            self.assertIn("libnss3.so()(64bit)", requires)
            (folder / "app").write_bytes(elf(["libunknown.so.7"]))
            with self.assertRaisesRegex(ValueError, "libunknown.so.7"):
                linux.scan_payload(entries)


class VersionTests(unittest.TestCase):
    def test_pre_releases_sort_before_their_release(self):
        self.assertEqual(linux.package_version("0.6.7"), "0.6.7")
        self.assertEqual(linux.package_version("1.0.0-rc.1"), "1.0.0~rc.1")
        for bad in ("0.6", "0.6.7+build", "0.6.7-", "v0.6.7", "0.6.7 "):
            with self.subTest(version=bad), self.assertRaises(ValueError):
                linux.package_version(bad)

    def test_artifacts_are_named_like_the_release_archive(self):
        self.assertEqual(linux.artifact_name("0.6.7", "deb"),
                         "midnight-explorer-0.6.7-x86_64-unknown-linux-gnu.deb")
        self.assertEqual(linux.artifact_name("0.6.7", "appimage"),
                         "midnight-explorer-0.6.7-x86_64-unknown-linux-gnu.AppImage")
        self.assertEqual(linux.source_bundle_name("0.6.7"),
                         "midnight-explorer-0.6.7-appimage-runtime-source.tar")


class ReleaseTests(Workspace):
    @unittest.skipIf(os.name == "nt", "Unix file modes: the packages are built on Linux")
    def test_a_release_is_read_and_checked_against_its_build_info(self):
        release = self.read()
        self.assertEqual(release.version, VERSION)
        self.assertEqual(release.mtime, 1_700_000_000)
        self.assertEqual((release.folder / "midnight-explorer").stat().st_mode & 0o777, 0o755)
        self.assertEqual((release.folder / "README.txt").stat().st_mode & 0o777, 0o644)

    def test_links_odd_modes_foreign_roots_and_markers_are_refused(self):
        cases = {
            "link": dict(link="evil"),
            "folder mode": dict(folder_mode=0o775),
            "root": dict(root="other"),
        }
        for label, options in cases.items():
            with self.subTest(label):
                archive = self.folder / label / f"{RELEASE_ROOT}.tar.gz"
                archive.parent.mkdir()
                write_archive(archive, release_files(), **options)
                with self.assertRaises(ValueError):
                    linux.read_release(archive, self.folder / label / "work", validate_modules=False)
        for label, files in {
            "file mode": [(name, data, 0o664 if name == "README.txt" else mode)
                          for name, data, mode in release_files()],
            "marker": release_files(extra=[("package-manager.json", b"{}", 0o644)]),
        }.items():
            with self.subTest(label):
                archive = self.folder / label / f"{RELEASE_ROOT}.tar.gz"
                archive.parent.mkdir()
                write_archive(archive, files)
                with self.assertRaises(ValueError):
                    linux.read_release(archive, self.folder / label / "work", validate_modules=False)

    def test_changed_files_and_another_helper_are_refused(self):
        files = release_files()
        changed = [(name, data + b"x" if name.endswith("libviewer.so") else data, mode)
                   for name, data, mode in files]
        other_helper = [(name, b"other" if name == "midnight-elevated-listing" else data, mode)
                        for name, data, mode in files]
        for label, variant in (("module", changed), ("helper", other_helper)):
            with self.subTest(label):
                archive = self.folder / label / f"{RELEASE_ROOT}.tar.gz"
                archive.parent.mkdir()
                write_archive(archive, variant)
                with self.assertRaises(ValueError):
                    linux.read_release(archive, self.folder / label / "work", validate_modules=False)


class PayloadTests(Workspace):
    @unittest.skipIf(os.name == "nt", "Unix file modes: the packages are built on Linux")
    def test_system_packages_install_below_opt_with_desktop_integration(self):
        release = self.read()
        entries = linux.system_payload(release, "deb")
        paths = {entry.path: entry for entry in entries}
        prefix = linux.PREFIX
        self.assertEqual(paths[f"{prefix}/midnight-explorer"].mode, 0o755)
        self.assertEqual(paths[f"{prefix}/midnight-elevated-listing"].mode, 0o755)
        self.assertEqual(paths[f"{prefix}/README.txt"].mode, 0o644)
        self.assertNotIn(f"{prefix}/BUILD-INFO.json", paths)
        self.assertEqual(paths[f"/usr/share/doc/midnight-explorer/BUILD-INFO.json"].source,
                         release.folder / "BUILD-INFO.json")
        link = paths["/usr/bin/midnight-explorer"]
        self.assertEqual((link.kind, link.target), ("link", f"{prefix}/midnight-explorer"))
        marker = json.loads(paths[f"{prefix}/package-manager.json"].data)
        self.assertEqual(marker, {"schema": 1, "manager": "deb", "package": "midnight-explorer",
                                  "version": VERSION})
        for name in (f"/usr/share/applications/{linux.APP_ID}.desktop",
                     f"/usr/share/icons/hicolor/256x256/apps/{linux.APP_ID}.png",
                     f"/usr/share/metainfo/{linux.APP_ID}.metainfo.xml",
                     "/usr/share/doc/midnight-explorer/copyright"):
            self.assertEqual(paths[name].mode, 0o644, name)
        self.assertIn(f'<release version="{VERSION}" date="2023-11-14">',
                      paths[f"/usr/share/metainfo/{linux.APP_ID}.metainfo.xml"].data.decode())
        # Every folder, the shared ones included, is 0755, and precedes its contents.
        for index, entry in enumerate(entries):
            if entry.kind == "dir":
                self.assertEqual(entry.mode, 0o755, entry.path)
            parent = str(Path(entry.path).parent)
            if parent != "/":
                self.assertLess([e.path for e in entries].index(parent), index, entry.path)
        self.assertIn("/opt", paths)

    def test_the_appimage_has_no_authorization_helper_or_apparmor_installer(self):
        release = self.read()
        paths = {entry.path: entry for entry in linux.appimage_payload(release)}
        self.assertIn("opt/midnight-explorer/midnight-explorer", paths)
        self.assertNotIn("opt/midnight-explorer/midnight-elevated-listing", paths)
        self.assertNotIn("opt/midnight-explorer/install-html-viewer-apparmor.sh", paths)
        self.assertEqual(paths["AppRun"].target, "opt/midnight-explorer/midnight-explorer")
        self.assertEqual(paths[".DirIcon"].target, f"{linux.APP_ID}.png")
        self.assertIn(f"{linux.APP_ID}.desktop", paths)
        self.assertEqual(json.loads(paths["opt/midnight-explorer/package-manager.json"].data)["manager"],
                         "appimage")
        notices = {path for path in paths if path.startswith("usr/share/doc/appimage-runtime/")}
        self.assertIn("usr/share/doc/appimage-runtime/libfuse-LGPL2.txt", notices)
        self.assertIn("usr/share/doc/appimage-runtime/source.md", notices)

    @unittest.skipIf(os.name == "nt", "Unix file modes: the packages are built on Linux")
    def test_snap_payload_has_branded_metadata_and_preserves_the_native_application(self):
        release = self.read(self.release(release_files(extra=[
            ("viewers/midnight-viewer-html/viewer.json", b"{}", 0o644),
        ])))
        paths = {entry.path: entry for entry in linux.snap_payload(release)}
        prefix = "opt/midnight-explorer"
        self.assertEqual(paths[f"{prefix}/midnight-explorer"].mode, 0o755)
        self.assertIn(f"{prefix}/viewers/basic/libviewer.so", paths)
        self.assertNotIn(f"{prefix}/viewers/midnight-viewer-html", paths)
        self.assertNotIn(f"{prefix}/midnight-elevated-listing", paths)
        self.assertNotIn(f"{prefix}/install-html-viewer-apparmor.sh", paths)
        self.assertEqual(json.loads(paths[f"{prefix}/package-manager.json"].data)["manager"], "snap")
        self.assertIn("usr/share/doc/midnight-explorer/BUILD-INFO.json", paths)
        with paths["meta/snap.yaml"].open() as source:
            metadata = source.read().decode()
        self.assertIn("title: Midnight Explorer\n", metadata)
        self.assertIn(f"version: '{VERSION}'\n", metadata)
        self.assertIn("confinement: classic\n", metadata)
        self.assertIn(f"command: {prefix}/midnight-explorer\n", metadata)
        self.assertIn("MIDNIGHT_DESKTOP_ENTRY: '0'\n", metadata)
        with paths["meta/gui/midnight-explorer.desktop"].open() as source:
            entry = source.read().decode()
        self.assertIn("Name=Midnight Explorer\n", entry)
        self.assertIn("Exec=midnight-explorer\n", entry)
        self.assertIn("Icon=${SNAP}/meta/gui/icon.png\n", entry)
        self.assertNotIn("TryExec=", entry)
        self.assertEqual(paths["meta/gui/icon.png"].source.read_bytes(), linux.ICON.read_bytes())

    @unittest.skipUnless(shutil.which("snap") and shutil.which("unsquashfs")
                         and shutil.which("mksquashfs"), "Snap packaging tools are unavailable")
    def test_build_writes_a_snap_with_readable_metadata(self):
        archive = self.release()
        output = self.folder / "out"
        snap, = linux.build(archive, ("snap",), output, validate_modules=False)
        self.assertEqual(snap.name, f"{RELEASE_ROOT}.snap")
        metadata = subprocess.check_output(["unsquashfs", "-cat", str(snap), "meta/snap.yaml"],
                                           text=True)
        self.assertIn("name: midnight-explorer\n", metadata)
        self.assertIn("title: Midnight Explorer\n", metadata)
        self.assertFalse((output / f"linux-packages-{VERSION}.work").exists())

    @unittest.skipIf(os.name == "nt", "Unix file modes: the packages are built on Linux")
    def test_materialized_trees_keep_exact_modes_whatever_the_umask(self):
        release = self.read()
        root = linux.materialize(linux.appimage_payload(release), self.folder / "AppDir")
        self.assertEqual(root.stat().st_mode & 0o777, 0o755)
        self.assertEqual((root / "opt/midnight-explorer/viewers").stat().st_mode & 0o777, 0o755)
        self.assertEqual((root / "opt/midnight-explorer/midnight-explorer").stat().st_mode & 0o777, 0o755)
        self.assertEqual((root / "opt/midnight-explorer/LICENSE").stat().st_mode & 0o777, 0o644)
        self.assertTrue((root / "AppRun").is_symlink())
        self.assertTrue((root / "AppRun").resolve().is_file())

    def test_duplicate_paths_are_refused(self):
        entry = linux.Entry("/opt/x", "file", 0o644, data=b"")
        with self.assertRaises(ValueError):
            linux.with_parents([entry, entry])

    def test_rpm_spec_packages_the_tree_unchanged_and_owns_only_its_paths(self):
        release = self.read()
        entries = linux.system_payload(release, "rpm")
        spec_text = linux.rpm_spec(VERSION, linux.rpm_requires(["libc.so.6"], "2.39"), entries, "/w/payload")
        files = spec_text.split("%files\n", 1)[1].split()
        self.assertEqual(files, ["%defattr(-,root,root,-)", linux.PREFIX,
                                 "/usr/bin/midnight-explorer",
                                 f"/usr/share/applications/{linux.APP_ID}.desktop",
                                 "/usr/share/doc/midnight-explorer",
                                 f"/usr/share/icons/hicolor/256x256/apps/{linux.APP_ID}.png",
                                 f"/usr/share/metainfo/{linux.APP_ID}.metainfo.xml"])
        for line in ("AutoReqProv: no", "%global __os_install_post %{nil}",
                     "%global debug_package %{nil}", "Requires: libc.so.6(GLIBC_2.39)(64bit)",
                     "Requires: /usr/bin/pkexec", "Version: 0.6.7", "cp -a /w/payload/. %{buildroot}/"):
            self.assertIn(line + "\n", spec_text)


class DebTests(Workspace):
    def unpack(self, path):
        data = path.read_bytes()
        self.assertTrue(data.startswith(b"!<arch>\n"))
        members, position = {}, 8
        while position < len(data):
            header = data[position:position + 60]
            name, size = header[:16].decode().strip(), int(header[48:58])
            self.assertEqual(header[58:60], b"`\n")
            members[name] = data[position + 60:position + 60 + size]
            position += 60 + size + size % 2
        self.assertEqual(list(members), ["debian-binary", "control.tar.xz", "data.tar.xz"])
        self.assertEqual(members["debian-binary"], b"2.0\n")
        return members

    @unittest.skipIf(os.name == "nt", "Unix file modes: the packages are built on Linux")
    def test_the_deb_holds_the_release_root_owned_with_its_modes_and_checksums(self):
        archive = self.release()
        output = self.folder / "out"
        written = linux.build(archive, ("deb",), output, validate_modules=False)
        deb = output / linux.artifact_name(VERSION, "deb")
        self.assertEqual(written, [deb])
        self.assertFalse((output / f"linux-packages-{VERSION}.work").exists())
        members = self.unpack(deb)
        with tarfile.open(fileobj=io.BytesIO(members["control.tar.xz"])) as control:
            text = control.extractfile("./control").read().decode()
            sums = control.extractfile("./md5sums").read().decode()
        self.assertIn("Package: midnight-explorer\nVersion: 0.6.7\nArchitecture: amd64\n", text)
        depends = text.split("Depends: ", 1)[1].split("\n", 1)[0].split(", ")
        self.assertEqual(depends[0], "libc6 (>= 2.39)")
        self.assertIn("libgcc-s1", depends)
        self.assertIn("pkexec | policykit-1", depends)
        self.assertNotIn("libbundled", text)
        with tarfile.open(fileobj=io.BytesIO(members["data.tar.xz"])) as data:
            entries = {member.name: member for member in data.getmembers()}
            for member in entries.values():
                self.assertEqual((member.uid, member.gid, member.uname, member.gname), (0, 0, "root", "root"))
                self.assertEqual(member.mtime, 1_700_000_000)
                if member.isdir():
                    self.assertEqual(member.mode, 0o755, member.name)
            self.assertEqual(entries["./opt/midnight-explorer/midnight-explorer"].mode, 0o755)
            self.assertEqual(entries["./opt/midnight-explorer/LICENSE"].mode, 0o644)
            self.assertEqual(entries["./usr/bin/midnight-explorer"].linkname,
                             "/opt/midnight-explorer/midnight-explorer")
            self.assertNotIn("./opt/midnight-explorer/BUILD-INFO.json", entries)
            for line in sums.splitlines():
                digest, path = line.split("  ", 1)
                self.assertEqual(hashlib.md5(data.extractfile("./" + path).read()).hexdigest(), digest)
            self.assertEqual(len(sums.splitlines()), sum(member.isfile() for member in entries.values()))
        if shutil.which("dpkg-deb"):
            info = subprocess.run(["dpkg-deb", "--info", str(deb)], capture_output=True, text=True, check=True)
            self.assertIn("Package: midnight-explorer", info.stdout)
            contents = subprocess.run(["dpkg-deb", "--contents", str(deb)], capture_output=True,
                                      text=True, check=True).stdout
            self.assertRegex(contents, r"-rwxr-xr-x root/root .* \./opt/midnight-explorer/midnight-explorer\n")
        with self.assertRaises(FileExistsError):
            linux.build(archive, ("deb",), output, validate_modules=False)

    def test_output_outside_build_is_refused(self):
        # A fixed path outside every checkout: the system temporary folder may itself lie
        # inside `_build` (validation sets TMPDIR to `_build/tmp`).
        with self.assertRaises(ValueError):
            linux.build(self.release(), ("deb",), Path("/midnight-explorer-not-a-build-folder"),
                        validate_modules=False)


class AppImageToolTests(Workspace):
    def test_a_download_with_another_digest_is_refused(self):
        cache = self.folder / "cache"
        source = self.folder / "runtime"
        source.write_bytes(b"runtime")
        item = {"name": "runtime", "url": source.as_uri(), "sha256": sha256(b"runtime")}
        self.assertEqual(linux.fetch(item, cache).read_bytes(), b"runtime")
        (cache / "runtime").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            linux.fetch(item, cache)

    def test_the_source_bundle_holds_the_sources_and_notices(self):
        sources = []
        for name in ("a.tar.gz", "b.tar.xz"):
            path = self.folder / name
            path.write_bytes(name.encode())
            sources.append(path)
        bundle = self.folder / linux.source_bundle_name(VERSION)
        linux.write_source_bundle(bundle, sources, 1_700_000_000)
        with tarfile.open(bundle) as archive:
            names = archive.getnames()
        root = f"midnight-explorer-{VERSION}-appimage-runtime-source"
        self.assertIn(f"{root}/a.tar.gz", names)
        self.assertIn(f"{root}/notices/libfuse-LGPL2.txt", names)

    def test_pinned_runtime_notices_name_the_pinned_downloads(self):
        text = (linux.RUNTIME_NOTICES / "source.md").read_text(encoding="utf-8")
        self.assertIn(linux.APPIMAGE_RUNTIME["sha256"], text)
        self.assertIn(linux.APPIMAGE_RUNTIME["url"], text)
        for item in linux.APPIMAGE_RUNTIME_SOURCES[1:]:
            self.assertIn(item["sha256"], text)
        for name in ("type2-runtime-LICENSE", "musl-COPYRIGHT", "libfuse-LGPL2.txt",
                     "squashfuse-LICENSE", "zstd-LICENSE", "zlib-LICENSE", "mimalloc-LICENSE"):
            self.assertTrue((linux.RUNTIME_NOTICES / name).is_file(), name)


class MetadataTests(unittest.TestCase):
    def test_metainfo_and_desktop_entry_share_the_application_id(self):
        text = linux.metainfo("1.2.3", 0).decode()
        self.assertIn(f"<id>{linux.APP_ID}</id>", text)
        self.assertIn(f'<launchable type="desktop-id">{linux.APP_ID}.desktop</launchable>', text)
        self.assertIn('<release version="1.2.3" date="1970-01-01">', text)
        entry = linux.DESKTOP_ENTRY.read_text(encoding="utf-8")
        self.assertIn(f"StartupWMClass={linux.APP_ID}\n", entry)
        self.assertIn(f"Icon={linux.APP_ID}\n", entry)


if __name__ == "__main__":
    unittest.main()
