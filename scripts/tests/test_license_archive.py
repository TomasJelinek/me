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
                         ["THIRD-PARTY.json", "THIRD-PARTY.txt", "licenses.zip", "theme-provenance.md"])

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


if __name__ == "__main__":
    unittest.main()
