"""The release packages built on GitHub: file set, manifest, archive checks and fetch."""
import hashlib
import importlib.util
import io
import json
import shutil
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest import mock
import zipfile

spec = importlib.util.spec_from_file_location(
    "release_build_artifact", Path(__file__).resolve().parents[1] / "release-build-artifact.py")
artifact = importlib.util.module_from_spec(spec)
spec.loader.exec_module(artifact)
REPOSITORY = artifact.REPOSITORY
VERSION = "0.9.0"
REVISION = "a" * 40
WINDOWS = f"midnight-explorer-{VERSION}-x86_64-pc-windows-msvc"
LINUX = f"midnight-explorer-{VERSION}-x86_64-unknown-linux-gnu"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def build_info(target, binary, binary_data, helper, helper_data, revision=REVISION, extra=()):
    return {"version": VERSION, "target": target, "revision": revision, "profile": "release",
            "rust": "1.99.1", "binary": binary, "binary_sha256": sha(binary_data),
            "authorization_helper": {"path": helper, "bytes": len(helper_data),
                                     "sha256": sha(helper_data), "executable": True},
            "viewer_plugins": [{"files": list(extra)}]}


def write_zip(path, files):
    root = artifact.archive_root(path)
    with zipfile.ZipFile(path, "w") as bundle:
        for name, data in files.items():
            bundle.writestr(f"{root}/{name}", data)


def write_tar(path, files, modes=None, owner=0):
    root = artifact.archive_root(path)
    modes = modes or {}
    with tarfile.open(path, "w:gz") as bundle:
        folder = tarfile.TarInfo(root)
        folder.type, folder.mode = tarfile.DIRTYPE, 0o755
        bundle.addfile(folder)
        for name, data in files.items():
            entry = tarfile.TarInfo(f"{root}/{name}")
            entry.size, entry.mode, entry.uid, entry.gid = len(data), modes.get(name, 0o644), owner, owner
            bundle.addfile(entry, io.BytesIO(data))


def windows_files(revision=REVISION, binary=b"MZ explorer", helper=b"MZ helper"):
    info = build_info("x86_64-pc-windows-msvc", "midnight-explorer.exe", binary,
                      "midnight-elevated-listing.exe", helper, revision)
    return {"midnight-explorer.exe": binary, "midnight-elevated-listing.exe": helper,
            "BUILD-INFO.json": json.dumps(info).encode()}


def linux_files(revision=REVISION, binary=b"\x7fELF explorer", helper=b"\x7fELF helper"):
    plugin = b"plugin"
    record = {"path": "viewers/basic/libviewer.so", "bytes": len(plugin), "sha256": sha(plugin),
              "executable": False}
    info = build_info("x86_64-unknown-linux-gnu", "midnight-explorer", binary,
                      "midnight-elevated-listing", helper, revision, [record])
    return {"midnight-explorer": binary, "midnight-elevated-listing": helper,
            "viewers/basic/libviewer.so": plugin, "BUILD-INFO.json": json.dumps(info).encode()}


LINUX_MODES = {"midnight-explorer": 0o755, "midnight-elevated-listing": 0o755}


def release_folder(folder, revision=REVISION):
    for name in artifact.release_names(VERSION):
        if name.endswith(".zip"):
            write_zip(folder / name, windows_files(revision))
        elif name.endswith(".tar.gz"):
            write_tar(folder / name, linux_files(revision), LINUX_MODES)
        else:
            (folder / name).write_bytes(name.encode())


class Names(unittest.TestCase):
    def test_the_seven_files_in_sha256sums_order(self):
        self.assertEqual(artifact.release_names("0.8.1"), [
            "midnight-explorer-0.8.1-appimage-runtime-source.tar",
            "midnight-explorer-0.8.1-x86_64-pc-windows-msvc.msi",
            "midnight-explorer-0.8.1-x86_64-pc-windows-msvc.zip",
            "midnight-explorer-0.8.1-x86_64-unknown-linux-gnu.AppImage",
            "midnight-explorer-0.8.1-x86_64-unknown-linux-gnu.deb",
            "midnight-explorer-0.8.1-x86_64-unknown-linux-gnu.rpm",
            "midnight-explorer-0.8.1-x86_64-unknown-linux-gnu.tar.gz"])

    def test_artifact_name_needs_a_version_and_a_full_revision(self):
        self.assertEqual(artifact.artifact_name("0.8.1", REVISION), f"release-packages-0.8.1-{REVISION}")
        for version, revision in (("0.8", REVISION), ("0.8.1", "abc"), ("0.8.1/x", REVISION)):
            with self.assertRaises(artifact.ReleaseError):
                artifact.artifact_name(version, revision)
        self.assertEqual(artifact.tag_version("v1.2.3-rc.1"), "1.2.3-rc.1")
        with self.assertRaises(artifact.ReleaseError):
            artifact.tag_version("1.2.3")


class Manifest(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.folder = Path(self.temporary.name)

    def tearDown(self):
        self.temporary.cleanup()

    def test_manifest_records_every_file_and_the_revision(self):
        release_folder(self.folder)
        manifest = artifact.write_manifest(self.folder, VERSION, REVISION, f"v{VERSION}", "run-url")
        written = json.loads((self.folder / artifact.MANIFEST).read_text(encoding="utf-8"))
        self.assertEqual(written, manifest)
        self.assertEqual([entry["name"] for entry in manifest["files"]], artifact.release_names(VERSION))
        for entry in manifest["files"]:
            self.assertEqual(entry["sha256"], sha((self.folder / entry["name"]).read_bytes()))
        self.assertEqual(artifact.read_manifest(self.folder / artifact.MANIFEST, VERSION, REVISION), manifest)
        with self.assertRaises(artifact.ReleaseError):
            artifact.read_manifest(self.folder / artifact.MANIFEST, VERSION, "b" * 40)
        with self.assertRaises(artifact.ReleaseError):
            artifact.write_manifest(self.folder, VERSION, REVISION)

    def test_a_package_of_another_revision_a_missing_or_extra_file_or_wrong_tag_is_refused(self):
        release_folder(self.folder, "b" * 40)
        with self.assertRaisesRegex(artifact.ReleaseError, "revision"):
            artifact.write_manifest(self.folder, VERSION, REVISION)
        for path in self.folder.iterdir():
            path.unlink()
        release_folder(self.folder)
        with self.assertRaisesRegex(artifact.ReleaseError, "does not name"):
            artifact.write_manifest(self.folder, VERSION, REVISION, "v0.9.1")
        (self.folder / "SHA256SUMS").write_text("x", encoding="ascii")
        with self.assertRaisesRegex(artifact.ReleaseError, "exactly"):
            artifact.write_manifest(self.folder, VERSION, REVISION)
        (self.folder / "SHA256SUMS").unlink()
        (self.folder / f"{LINUX}.rpm").unlink()
        with self.assertRaisesRegex(artifact.ReleaseError, "exactly"):
            artifact.write_manifest(self.folder, VERSION, REVISION)

    def test_a_file_changed_after_the_manifest_is_refused(self):
        release_folder(self.folder)
        manifest = artifact.write_manifest(self.folder, VERSION, REVISION)
        artifact.verify_against_manifest(self.folder, manifest)
        (self.folder / f"{LINUX}.deb").write_bytes(b"other")
        with self.assertRaisesRegex(artifact.ReleaseError, "differs"):
            artifact.verify_against_manifest(self.folder, manifest)


class ArchiveChecks(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        self.build = self.root / "build"
        self.build.mkdir()

    def tearDown(self):
        self.temporary.cleanup()

    def install_tested(self, files):
        for name in files:
            if name.startswith("midnight-"):
                (self.build / name).write_bytes(files[name])

    def test_a_packaged_tar_and_zip_of_the_tested_build_pass(self):
        files = linux_files()
        self.install_tested(files)
        write_tar(self.root / f"{LINUX}.tar.gz", files, LINUX_MODES)
        summary = artifact.check_archive(self.root / f"{LINUX}.tar.gz", self.build)
        self.assertEqual(summary["files"], 4)
        self.assertEqual(summary["executable_records"], 1)
        files = windows_files()
        self.install_tested(files)
        write_zip(self.root / f"{WINDOWS}.zip", files)
        self.assertEqual(artifact.check_archive(self.root / f"{WINDOWS}.zip", self.build)["files"], 3)

    def test_modes_owners_debug_files_and_untested_binaries_are_refused(self):
        files = linux_files()
        self.install_tested(files)
        cases = {
            "mode": (files, {**LINUX_MODES, "viewers/basic/libviewer.so": 0o664}, 0),
            "owned": (files, LINUX_MODES, 1000),
            "against its record": (files, {**LINUX_MODES, "viewers/basic/libviewer.so": 0o755}, 0),
            "debug": ({**files, "midnight-explorer.debug": b"x"}, LINUX_MODES, 0),
            "not executable": (files, {"midnight-explorer": 0o755}, 0),
        }
        for message, (content, modes, owner) in cases.items():
            with self.subTest(message):
                path = self.root / f"{LINUX}.tar.gz"
                write_tar(path, content, modes, owner)
                with self.assertRaisesRegex(artifact.ReleaseError, message):
                    artifact.check_archive(path, self.build)
                path.unlink()
        (self.build / "midnight-explorer").write_bytes(b"\x7fELF rebuilt")
        write_tar(self.root / f"{LINUX}.tar.gz", files, LINUX_MODES)
        with self.assertRaisesRegex(artifact.ReleaseError, "differs from the tested"):
            artifact.check_archive(self.root / f"{LINUX}.tar.gz", self.build)

    def test_zip_paths_outside_the_release_folder_and_pdbs_are_refused(self):
        files = windows_files()
        self.install_tested(files)
        path = self.root / f"{WINDOWS}.zip"
        write_zip(path, {**files, "midnight-explorer.pdb": b"x"})
        with self.assertRaisesRegex(artifact.ReleaseError, "debug"):
            artifact.check_archive(path, self.build)
        path.unlink()
        write_zip(path, files)
        with zipfile.ZipFile(path, "a") as bundle:
            bundle.writestr("other/readme.txt", b"x")
        with self.assertRaisesRegex(artifact.ReleaseError, "outside"):
            artifact.check_archive(path, self.build)


class Fetch(unittest.TestCase):
    def setUp(self):
        builds = REPOSITORY / "_build"
        builds.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=builds)
        self.root = Path(self.temporary.name)

    def tearDown(self):
        self.temporary.cleanup()

    def artifact_zip(self, revision=REVISION, extra=None):
        folder = self.root / "made"
        folder.mkdir()
        release_folder(folder, revision)
        artifact.write_manifest(folder, VERSION, revision)
        path = self.root / "artifact.zip"
        with zipfile.ZipFile(path, "w") as bundle:
            for entry in sorted(folder.iterdir()):
                bundle.write(entry, entry.name)
            if extra:
                bundle.writestr(extra, b"x")
        return path

    def run_fetch(self, archive, run=None, digest=None, artifacts=None):
        run = run or {"id": 7, "path": artifact.WORKFLOW, "conclusion": "success",
                      "repository": {"full_name": "owner/repo"}, "html_url": "url"}
        listing = {"artifacts": artifacts or [{
            "id": 9, "name": artifact.artifact_name(VERSION, REVISION), "expired": False,
            "size_in_bytes": archive.stat().st_size, "created_at": "2026-12-10T00:00:00Z",
            "digest": "sha256:" + (digest or artifact.digest(archive)), "workflow_run": {"id": 7}}]}

        def gh_json(*arguments):
            return listing if any("actions/artifacts" in argument for argument in arguments) else run

        real_run = artifact.run

        def fake_run(command, **options):
            if command[0] == "gh":
                options["stdout"].write(archive.read_bytes())
                return None
            return real_run(command, **options)

        output = self.root / "releases" / f"v{VERSION}"
        with mock.patch.object(artifact, "local_tag_revision", return_value=REVISION), \
                mock.patch.object(artifact, "remote_tag_revision", return_value=REVISION), \
                mock.patch.object(artifact, "gh_json", side_effect=gh_json), \
                mock.patch.object(artifact, "run", side_effect=fake_run):
            artifact.fetch(f"v{VERSION}", "owner/repo", output=output, out=io.StringIO())
        return output

    def test_fetch_checks_the_artifact_and_writes_sha256sums(self):
        output = self.run_fetch(self.artifact_zip())
        self.assertEqual(sorted(path.name for path in output.iterdir()),
                         sorted(artifact.release_names(VERSION) + ["SHA256SUMS"]))
        manifest = json.loads(output.with_name(f"v{VERSION}.{artifact.MANIFEST}").read_text(encoding="utf-8"))
        self.assertEqual((output / "SHA256SUMS").read_text(encoding="ascii").splitlines(),
                         [f"{entry['sha256']}  {entry['name']}" for entry in manifest["files"]])
        self.assertEqual([path.name for path in output.parent.iterdir() if path.name.startswith(".")], [])

    def test_fetch_refuses_another_revision_a_bad_digest_a_failed_run_and_extra_files(self):
        cases = [("built from", {"archive": dict(revision="b" * 40)}),
                 ("digest", {"digest": "0" * 64}),
                 ("did not succeed", {"run": {"id": 7, "path": artifact.WORKFLOW, "conclusion": "failure",
                                              "repository": {"full_name": "owner/repo"}}}),
                 ("not the release-packages", {"run": {"id": 7, "path": ".github/workflows/ci.yml",
                                                       "conclusion": "success",
                                                       "repository": {"full_name": "owner/repo"}}}),
                 ("exactly", {"archive": dict(extra="nested/file")})]
        for message, case in cases:
            with self.subTest(message):
                try:
                    archive = self.artifact_zip(**case.get("archive", {}))
                    with self.assertRaisesRegex(artifact.ReleaseError, message):
                        self.run_fetch(archive, case.get("run"), case.get("digest"))
                    self.assertFalse((self.root / "releases" / f"v{VERSION}").exists())
                    releases = self.root / "releases"
                    self.assertEqual(list(releases.iterdir()) if releases.exists() else [], [])
                finally:
                    shutil.rmtree(self.root / "made", ignore_errors=True)
                    (self.root / "artifact.zip").unlink(missing_ok=True)

    def test_the_newest_unexpired_artifact_of_the_name_is_taken(self):
        name = artifact.artifact_name(VERSION, REVISION)
        artifacts = [{"id": 1, "name": name, "expired": False, "created_at": "2026-12-01", "workflow_run": {"id": 1}},
                     {"id": 2, "name": name, "expired": True, "created_at": "2026-12-03", "workflow_run": {"id": 2}},
                     {"id": 3, "name": name, "expired": False, "created_at": "2026-12-02", "workflow_run": {"id": 3}},
                     {"id": 4, "name": name + "x", "expired": False, "created_at": "2026-12-04", "workflow_run": {"id": 4}}]
        self.assertEqual(artifact.choose_artifact(artifacts, name)["id"], 3)
        self.assertEqual(artifact.choose_artifact(artifacts, name, 1)["id"], 1)
        with self.assertRaisesRegex(artifact.ReleaseError, "No unexpired"):
            artifact.choose_artifact(artifacts, name, 2)

    def test_the_output_must_be_a_new_folder_below_build(self):
        with self.assertRaisesRegex(artifact.ReleaseError, "below"):
            artifact.output_folder(REPOSITORY / "docs" / "v1", "v1")
        with self.assertRaisesRegex(artifact.ReleaseError, "exists"):
            artifact.output_folder(self.root, "v1")
        self.assertEqual(artifact.output_folder(None, "v1"), (REPOSITORY / "_build/releases/v1").resolve())


if __name__ == "__main__":
    unittest.main()
