"""The release's licenses.zip: reproducible, with a manifest the About dialog relies on."""
import importlib.util
import json
import os
import stat
import tempfile
import unittest
import zipfile
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "package_release", Path(__file__).resolve().parents[1] / "package-release.py")
packaging = importlib.util.module_from_spec(spec)
spec.loader.exec_module(packaging)

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def crate_package(name, directory, license):
    return {"name": name, "version": "0.1.0", "source": REGISTRY, "license": license,
            "manifest_path": str(directory / "Cargo.toml")}


class LicenseArchiveTests(unittest.TestCase):
    def setUp(self):
        temporary = Path(__file__).resolve().parents[2] / "_build" / "tmp"
        temporary.mkdir(parents=True, exist_ok=True)
        owner = tempfile.TemporaryDirectory(dir=temporary)
        self.addCleanup(owner.cleanup)
        self.root = Path(owner.name)
        self.rust_docs = self.root / "rust"
        self.rust_docs.mkdir()
        (self.rust_docs / "COPYRIGHT-library.html").write_text("Rust fixture", encoding="utf-8")
        self.zeta = self.root / "registry/zeta-0.1.0"
        (self.zeta / "LICENSES").mkdir(parents=True)
        (self.zeta / "LICENSE-MIT").write_text("Copyright (c) 2020 Zeta\n" * 50, encoding="utf-8")
        (self.zeta / "NOTICE").write_text("Zeta includes software by Example Corp.\n", encoding="utf-8")
        (self.zeta / "LICENSES/Apache-2.0.txt").write_text("Apache terms", encoding="utf-8")
        alpha = self.root / "registry/alpha-0.1.0"
        alpha.mkdir(parents=True)
        (alpha / "COPYING").write_text("Alpha terms", encoding="utf-8")
        self.metadata = {"packages": [
            {"name": "midnight-explorer", "version": "0.1.0", "source": None},
            crate_package("zeta", self.zeta, "MIT OR Apache-2.0"),
            crate_package("alpha", alpha, "MIT")]}
        self.tree = "midnight-explorer v0.1.0\nzeta v0.1.0\nalpha v0.1.0\n"

    def stage(self, name):
        stage = self.root / name
        stage.mkdir()
        packaging.add_notices(stage, self.metadata, self.tree, self.rust_docs, None, "1.99.1")
        return stage

    def test_the_archive_is_reproducible_sorted_deflated_and_timeless(self):
        first, second = self.stage("first"), self.stage("second")
        # Another modification time of an input changes nothing.
        os.utime(self.zeta / "LICENSE-MIT", (86400, 86400))
        third = self.stage("third")
        archive = (first / "licenses.zip").read_bytes()
        self.assertEqual(archive, (second / "licenses.zip").read_bytes())
        self.assertEqual(archive, (third / "licenses.zip").read_bytes())
        with zipfile.ZipFile(first / "licenses.zip") as bundle:
            self.assertIsNone(bundle.testzip())
            entries = bundle.infolist()
        names = [entry.filename for entry in entries]
        self.assertEqual(names[0], "MANIFEST.json")
        self.assertEqual(entries[0].compress_type, zipfile.ZIP_STORED)
        self.assertEqual(names[1:], sorted(names[1:]))
        for entry in entries:
            with self.subTest(entry=entry.filename):
                self.assertEqual(entry.date_time, (1980, 1, 1, 0, 0, 0))
                self.assertEqual(entry.external_attr >> 16, stat.S_IFREG | 0o644)
                self.assertFalse(entry.filename.startswith("/") or "\\" in entry.filename)
                self.assertNotIn("..", entry.filename.split("/"))
                if entry.filename != "MANIFEST.json":
                    self.assertEqual(entry.compress_type, zipfile.ZIP_DEFLATED)
        mit = entries[names.index("zeta-0.1.0/LICENSE-MIT")]
        self.assertLess(mit.compress_size, mit.file_size)

    def test_the_manifest_maps_every_entry_to_its_component_and_license(self):
        stage = self.stage("release")
        with zipfile.ZipFile(stage / "licenses.zip") as bundle:
            manifest = json.loads(bundle.read("MANIFEST.json"))
            entries = [name for name in bundle.namelist() if name != "MANIFEST.json"]
        self.assertEqual(manifest["format"], 1)
        components = {component["folder"]: component for component in manifest["components"]}
        self.assertEqual([component["folder"] for component in manifest["components"]], sorted(components))
        self.assertEqual(components["zeta-0.1.0"], {
            "folder": "zeta-0.1.0", "name": "zeta", "version": "0.1.0", "license": "MIT OR Apache-2.0",
            "files": ["zeta-0.1.0/LICENSE-MIT", "zeta-0.1.0/LICENSES/Apache-2.0.txt",
                      "zeta-0.1.0/NOTICE"]})
        self.assertEqual(components["alpha-0.1.0"]["files"], ["alpha-0.1.0/COPYING"])
        self.assertEqual((components["rust"]["name"], components["rust"]["version"]),
                         ("Rust standard library", "1.99.1"))
        self.assertEqual(components["rust"]["files"], ["rust/COPYRIGHT-library.html"])
        self.assertEqual(sorted(folder for folder in components if folder.startswith("themes/")),
                         ["themes/catppuccin", "themes/folke", "themes/joshdick", "themes/rose-pine"])
        self.assertEqual(components["themes/folke"]["license"], "Apache-2.0")
        listed = [name for component in components.values() for name in component["files"]]
        self.assertEqual(sorted(listed), sorted(entries))
        for folder, component in components.items():
            for name in component["files"]:
                self.assertTrue(name.startswith(folder + "/"), name)

    def test_notice_files_stay_readable_outside_the_archive(self):
        stage = self.stage("release")
        notice = (stage / "THIRD-PARTY.txt").read_text(encoding="utf-8")
        self.assertIn("==== zeta-0.1.0/NOTICE ====\n\nZeta includes software by Example Corp.\n", notice)
        self.assertNotIn("Alpha terms", notice)
        self.assertIn("licenses.zip", notice)
        with zipfile.ZipFile(stage / "licenses.zip") as bundle:
            self.assertIn(b"Example Corp.", bundle.read("zeta-0.1.0/NOTICE"))
        self.assertEqual(sorted(path.name for path in stage.iterdir()),
                         ["THIRD-PARTY.json", "THIRD-PARTY.txt", "licenses.zip"])

    def test_without_notice_files_the_notice_has_no_attribution_section(self):
        (self.zeta / "NOTICE").unlink()
        notice = (self.stage("release") / "THIRD-PARTY.txt").read_text(encoding="utf-8")
        self.assertNotIn("====", notice)
        self.assertIn("see the LICENSE file", notice)

    def test_two_inputs_with_one_archive_name_are_refused(self):
        (self.zeta / "LICENSE_MIT.md").write_text("one", encoding="utf-8")
        (self.zeta / "license-mit.md").write_text("two", encoding="utf-8")
        # Both become license-mit.md (packaged_name).
        with self.assertRaisesRegex(ValueError, "share the archive name"):
            self.stage("release")
        self.assertFalse((self.root / "release/licenses.zip").exists())

    def test_names_that_differ_only_in_case_are_refused(self):
        # Extracted on Windows, Zeta-0.1.0/LICENSE-MIT would replace zeta-0.1.0/LICENSE-MIT.
        archive = packaging.LicenseArchive()
        license = (self.zeta / "LICENSE-MIT", self.zeta)
        archive.add("zeta-0.1.0", "zeta", "0.1.0", "MIT", [license])
        with self.assertRaisesRegex(ValueError, "share the archive name Zeta-0.1.0/LICENSE-MIT"):
            archive.add("Zeta-0.1.0", "Zeta", "0.1.0", "MIT", [license])


class PluginLicenseArchiveTests(unittest.TestCase):
    """Each plugin package's notices/ and licenses/ folders become its own licenses.zip."""

    def setUp(self):
        temporary = Path(__file__).resolve().parents[2] / "_build" / "tmp"
        temporary.mkdir(parents=True, exist_ok=True)
        owner = tempfile.TemporaryDirectory(dir=temporary)
        self.addCleanup(owner.cleanup)
        self.root = Path(owner.name)
        self.package = self.root / "input/viewer"
        files = {
            "viewer.dll": "library",
            "third-party.md": "Notices are in licenses.zip",
            "notices/.midnight-generated": "marker",
            "notices/zeta-1.0.0/LICENSE-MIT": "Zeta terms\n" * 40,
            "notices/alpha-2.0.0/LICENSE": "Alpha terms",
            "notices/hayro-0.9.0/upstream-notice.md": "Includes Apache PDFBox",
            "notices/worker/THIRD-PARTY.txt": "Licenses are under licenses/",
            "notices/worker/readme.md": "The worker",
            "notices/worker/LICENSE": "GPL",
            "notices/ffmpeg-9.0.2/ffmpeg-9.0.2.tar.xz": "corresponding source",
            "licenses/rust/COPYRIGHT-library.html": "Rust terms",
        }
        for name, text in files.items():
            (self.package / name).parent.mkdir(parents=True, exist_ok=True)
            (self.package / name).write_text(text, encoding="utf-8")

    def copy(self, stage_name="stage"):
        stage = self.root / stage_name
        files = packaging.plain_tree(self.package)
        records, digest = packaging.copy_worker_files(stage, self.package, Path("viewers/viewer"),
                                                      files, {self.package / "viewer.dll"})
        return stage / "viewers/viewer", records, digest

    def test_license_texts_are_packed_and_notices_and_sources_stay_plain(self):
        staged, records, _ = self.copy()
        with zipfile.ZipFile(staged / "licenses.zip") as archive:
            self.assertEqual(archive.namelist(), ["licenses/rust/COPYRIGHT-library.html",
                                                  "notices/alpha-2.0.0/LICENSE",
                                                  "notices/worker/LICENSE",
                                                  "notices/zeta-1.0.0/LICENSE-MIT"])
            self.assertEqual(archive.read("notices/alpha-2.0.0/LICENSE"), b"Alpha terms")
            for entry in archive.infolist():
                self.assertEqual(entry.date_time, (1980, 1, 1, 0, 0, 0))
                self.assertEqual(entry.compress_type, zipfile.ZIP_DEFLATED)
                self.assertEqual(entry.external_attr >> 16, stat.S_IFREG | 0o644)
        plain = sorted(path.relative_to(staged).as_posix()
                       for path in staged.rglob("*") if path.is_file())
        self.assertEqual(plain, ["licenses.zip", "notices/ffmpeg-9.0.2/ffmpeg-9.0.2.tar.xz",
                                 "notices/hayro-0.9.0/upstream-notice.md",
                                 "notices/worker/THIRD-PARTY.txt", "notices/worker/readme.md",
                                 "third-party.md",
                                 "viewer.dll"])
        self.assertEqual([record["path"] for record in records],
                         ["viewers/viewer/" + name for name in plain])
        self.assertEqual([record["path"] for record in records if record["executable"]],
                         ["viewers/viewer/viewer.dll"])

    def test_packaged_readme_links_and_html_inventory_describe_the_final_bytes(self):
        revision = "a" * 40
        original = (b"[terms](THIRD_PARTY.md) [guide](../../docs/developer/WEB_VIEWER_API.md#links) "
                    b"[example](https://example.org) `[code](unchanged.md)`")
        (self.package / "readme.md").write_bytes(original)
        before = packaging.plain_tree(self.package)
        files = [{"path": path.relative_to(self.package).as_posix(), "bytes": path.stat().st_size,
                  "sha256": packaging.sha256_file(path)} for path in before]
        (self.package / "runtime-files.json").write_text(json.dumps({"files": files}), encoding="utf-8")
        prefix = Path("viewers/viewer")
        stage = self.root / "stage"
        records, _ = packaging.copy_worker_files(
            stage, self.package, prefix, packaging.plain_tree(self.package), set(),
            project="midnight-viewer-html", revision=revision)
        packaged = stage / prefix
        readme = packaged / "readme.md"
        self.assertEqual(readme.read_bytes(), original.replace(b"THIRD_PARTY.md", b"third-party.md")
                         .replace(b"../../", f"{packaging.SOURCE_REPOSITORY}/blob/{revision}/".encode()))
        self.assertEqual((self.package / "readme.md").read_bytes(), original)
        self.assertEqual((packaged / "notices/worker/readme.md").read_bytes(),
                         (self.package / "notices/worker/readme.md").read_bytes())
        runtime = json.loads((packaged / "runtime-files.json").read_bytes())
        self.assertEqual({entry["path"] for entry in runtime["files"]},
                         {path.relative_to(packaged).as_posix() for path in packaging.plain_tree(packaged)
                          if path.name != "runtime-files.json"})
        for entry in runtime["files"]:
            path = packaged / entry["path"]
            self.assertEqual(entry["bytes"], path.stat().st_size)
            self.assertEqual(entry["sha256"], packaging.sha256_file(path))
        for record in records:
            self.assertEqual(record["sha256"], packaging.sha256_file(stage / record["path"]))

    def test_the_plugin_archive_and_digest_are_reproducible(self):
        first, _, first_digest = self.copy("first")
        second, _, second_digest = self.copy("second")
        self.assertEqual((first / "licenses.zip").read_bytes(), (second / "licenses.zip").read_bytes())
        self.assertEqual(first_digest, second_digest)

    def test_a_package_without_license_folders_gets_no_archive(self):
        for folder in ("notices", "licenses"):
            for path in sorted((self.package / folder).rglob("*"), reverse=True):
                path.rmdir() if path.is_dir() else path.unlink()
            (self.package / folder).rmdir()
        staged, records, _ = self.copy()
        self.assertFalse((staged / "licenses.zip").exists())
        self.assertEqual(len(records), 2)

    def test_a_package_with_its_own_archive_and_license_folders_is_refused(self):
        (self.package / "licenses.zip").write_bytes(b"PK\x05\x06" + bytes(18))
        with self.assertRaisesRegex(ValueError, "both licenses.zip"):
            packaging.plugin_license_plan(self.package, packaging.plain_tree(self.package))
        with self.assertRaisesRegex(ValueError, "both licenses.zip"):
            self.copy()
        # Refused before a file is staged.
        self.assertFalse((self.root / "stage").exists())


if __name__ == "__main__":
    unittest.main()
