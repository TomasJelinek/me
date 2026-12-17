"""The MSVC FFmpeg prefix helper: developer environment, tool order and prefix reuse."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location(
    "build_ffmpeg_msvc", Path(__file__).resolve().parents[1] / "build-ffmpeg-msvc.py")
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)
REPOSITORY = helper.REPOSITORY


def developer_environment(root, version="14.44.35207"):
    binaries = root / "VC" / "bin" / "Hostx64" / "x64"
    binaries.mkdir(parents=True)
    for tool in ("cl.exe", "link.exe", "lib.exe"):
        (binaries / tool).write_bytes(b"")
    return {"VCToolsInstallDir": str(root / "VC"), "VCToolsVersion": version + "\n",
            "PATH": ";".join(["C:/Windows/system32", "C:/Program Files/Git/usr/bin"])}


class DeveloperEnvironment(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)

    def tearDown(self):
        self.temporary.cleanup()

    def test_the_msvc_tools_come_from_vcvarsall(self):
        environ = developer_environment(self.root)
        binaries, version = helper.msvc_tools(environ)
        self.assertEqual(version, "14.44.35207")
        self.assertEqual(binaries, self.root / "VC" / "bin" / "Hostx64" / "x64")
        with self.assertRaisesRegex(ValueError, "developer environment"):
            helper.msvc_tools({"PATH": ""})
        (binaries / "link.exe").unlink()
        with self.assertRaisesRegex(ValueError, "link.exe"):
            helper.msvc_tools(environ)

    def test_msvc_link_and_msys_tools_precede_the_rest_of_path(self):
        environ = developer_environment(self.root)
        binaries, _ = helper.msvc_tools(environ)
        bash = Path("C:/msys64/usr/bin/bash.exe")
        environment = helper.bash_environment(environ, binaries, bash)
        entries = environment["PATH"].split(";")
        self.assertEqual(entries[:2], [str(binaries), str(bash.parent)])
        self.assertEqual(entries[2:], environ["PATH"].split(";"))
        self.assertTrue(int(environment["MIDNIGHT_NATIVE_JOBS"]) >= 1)
        self.assertEqual(helper.bash_environment({**environ, "MIDNIGHT_NATIVE_JOBS": "3"}, binaries,
                                                 bash)["MIDNIGHT_NATIVE_JOBS"], "3")

    def test_a_gpg_daemon_holding_its_home_folder_does_not_fail_the_check(self):
        module = helper.load_ffmpeg_module()
        with module.tempfile.TemporaryDirectory(dir=self.root) as folder:
            self.assertTrue(Path(folder).is_dir())
        self.assertIn("ignore_cleanup_errors", module.tempfile.TemporaryDirectory.keywords)


class Build(unittest.TestCase):
    def setUp(self):
        builds = REPOSITORY / "_build"
        builds.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=builds)
        self.root = Path(self.temporary.name)
        self.environ = developer_environment(self.root / "tools")
        self.bash = self.root / "bash.exe"
        self.bash.write_bytes(b"")

    def tearDown(self):
        self.temporary.cleanup()

    def build(self, module, version="14.44.35207"):
        environ = {**self.environ, "VCToolsVersion": version}
        with mock.patch.object(helper, "load_ffmpeg_module", return_value=module), \
                mock.patch.object(helper.subprocess, "run") as run:
            result = helper.build(self.root / "ffmpeg", self.bash, environ=environ)
        return result, run

    def fake_module(self):
        module = helper.load_ffmpeg_module()
        archive = self.root / "ffmpeg-9.0.2.tar.xz"
        archive.write_bytes(b"source")
        module.download_cache = lambda path: self.root / "cache"
        module.fetch_artifact = lambda path, url, maximum, offline=False: archive
        module.verify_release = mock.Mock()
        module.extract_source = mock.Mock(return_value=self.root / "ffmpeg" / "source" / "ffmpeg-9.0.2")
        module.validate_prefix = mock.Mock(return_value=[])
        module.artifact_hashes = lambda paths, prefix: {"bin/avcodec-63.dll": "0" * 64}
        return module, archive

    def test_the_verified_source_is_built_for_msvc_and_reused_while_its_recipe_holds(self):
        module, archive = self.fake_module()
        result, run = self.build(module)
        module.verify_release.assert_called_once()
        command, options = run.call_args.args[0], run.call_args.kwargs
        self.assertEqual(command[0], str(self.bash))
        self.assertTrue(command[1].endswith("scripts/build-media-ffmpeg.sh"))
        self.assertEqual(command[-1], "msvc")
        self.assertEqual(command[-2], (self.root / "ffmpeg" / "prefix").as_posix())
        self.assertTrue(options["env"]["PATH"].startswith(str(Path(self.environ["VCToolsInstallDir"]))))
        self.assertEqual(result, {"prefix": str(self.root / "ffmpeg" / "prefix"),
                                  "source_archive": str(archive), "msvc": "14.44.35207"})
        receipt = json.loads((self.root / "ffmpeg" / "verified-build.json").read_text(encoding="utf-8"))
        self.assertEqual(receipt["recipe"]["msvc"], "14.44.35207")
        self.assertEqual(receipt["recipe"]["platform"], "win32")
        _, run = self.build(module)
        run.assert_not_called()
        # Other MSVC tools build the prefix again.
        _, run = self.build(module, "14.50.35717")
        run.assert_called_once()


if __name__ == "__main__":
    unittest.main()
