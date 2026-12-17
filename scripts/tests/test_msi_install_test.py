"""The MSI installation test (scripts/test-msi-install.py): its plan, arguments and checks.

The installations themselves run only on CI's disposable Windows runner; these tests cover
the logic that decides what to run and whether a result passes, and, on Windows, the
release-shaped stand-in ZIP, the two MSIs it prepares, the dry-run plan and the dialog
driver of the full-UI scenario on the real ScopeDlg (in a session that installs nothing).
"""
import contextlib
import hashlib
import importlib.util
import io
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest import mock
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
spec = importlib.util.spec_from_file_location("msi_install_test", ROOT / "scripts/test-msi-install.py")
msi_test = importlib.util.module_from_spec(spec)
spec.loader.exec_module(msi_test)

ENVIRONMENT = {"LOCALAPPDATA": r"C:\Users\me\AppData\Local", "APPDATA": r"C:\Users\me\AppData\Roaming",
               "ProgramW6432": r"C:\Program Files", "ProgramData": r"C:\ProgramData",
               "USERPROFILE": r"C:\Users\me", "SystemDrive": "C:"}


def shell_link(target=None, working=None, arguments=None, environment_target=None):
    """A minimal [MS-SHLLINK] file: LinkInfo with a Unicode local path, Unicode strings."""
    flags = 0x80
    body = b""
    if target:
        flags |= 0x2
        base = target.encode("utf-16-le") + b"\0\0"
        header = 0x24
        ansi_base = header
        ansi_suffix = ansi_base + 1
        unicode_base = ansi_suffix + 1
        unicode_suffix = unicode_base + len(base)
        info = struct.pack("<9I", 0, header, 0x1, 0, ansi_base, 0, ansi_suffix, unicode_base, unicode_suffix)
        info += b"\0" + b"\0" + base + b"\0\0"
        body += struct.pack("<I", len(info)) + info[4:]
    for flag, text in ((0x10, working), (0x20, arguments)):
        if text is not None:
            flags |= flag
            body += struct.pack("<H", len(text)) + text.encode("utf-16-le")
    if environment_target:
        wide = environment_target.encode("utf-16-le").ljust(520, b"\0")
        body += struct.pack("<2I", 0x314, 0xA0000001) + b"\0" * 260 + wide
    body += struct.pack("<I", 0)
    header = struct.pack("<I16sI", 0x4C, b"\0" * 16, flags) + b"\0" * (76 - 24)
    return header + body


class Logic(unittest.TestCase):
    def test_refuses_to_change_a_machine_that_is_not_declared_disposable(self):
        with self.assertRaisesRegex(msi_test.Failure, "--disposable-machine"):
            msi_test.refuse_unless_disposable(False, dry_run=False)
        msi_test.refuse_unless_disposable(True, dry_run=False)
        msi_test.refuse_unless_disposable(False, dry_run=True)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as raised:
            msi_test.main(["run", "--work", str(ROOT / "_build" / "never-made")], out=io.StringIO())
        self.assertIn("--disposable-machine", str(raised.exception))

    def test_upgrades_from_the_published_msis_older_than_the_workspace(self):
        self.assertEqual(msi_test.previous_versions("0.6.2"), ["0.6.1"])
        self.assertEqual(msi_test.previous_versions("0.6.4"), ["0.6.1", "0.6.2", "0.6.3"])
        self.assertEqual(msi_test.previous_versions("0.6.5"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4"])
        self.assertEqual(msi_test.previous_versions("0.6.6"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5"])
        self.assertEqual(msi_test.previous_versions("0.6.7"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6"])
        self.assertEqual(msi_test.previous_versions("0.7.0"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7"])
        self.assertEqual(msi_test.previous_versions("0.7.1"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0"])
        self.assertEqual(msi_test.previous_versions("0.7.2"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1"])
        self.assertEqual(msi_test.previous_versions("0.7.3"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2"])
        self.assertEqual(msi_test.previous_versions("0.7.4"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3"])
        self.assertEqual(msi_test.previous_versions("0.7.5"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4"])
        self.assertEqual(msi_test.previous_versions("0.7.6"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5"])
        self.assertEqual(msi_test.previous_versions("0.7.7"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6"])
        self.assertEqual(msi_test.previous_versions("0.7.8"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7"])
        self.assertEqual(msi_test.previous_versions("0.7.9"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8"])
        self.assertEqual(msi_test.previous_versions("0.7.10"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8", "0.7.9"])
        self.assertEqual(msi_test.previous_versions("0.7.11"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8", "0.7.9", "0.7.10"])
        self.assertEqual(msi_test.previous_versions("0.7.12"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8", "0.7.9", "0.7.10", "0.7.11"])
        self.assertEqual(msi_test.previous_versions("0.7.14"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8", "0.7.9", "0.7.10", "0.7.11", "0.7.12", "0.7.13"])
        self.assertEqual(msi_test.previous_versions("0.8.0"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8", "0.7.9", "0.7.10", "0.7.11", "0.7.12", "0.7.13"])
        self.assertEqual(msi_test.previous_versions("0.8.1"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8", "0.7.9", "0.7.10", "0.7.11", "0.7.12", "0.7.13", "0.8.0"])
        self.assertEqual(msi_test.previous_versions("0.8.2"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8", "0.7.9", "0.7.10", "0.7.11", "0.7.12", "0.7.13", "0.8.0", "0.8.1"])
        self.assertEqual(msi_test.previous_versions("0.8.3"), ["0.6.1", "0.6.2", "0.6.3", "0.6.4", "0.6.5", "0.6.6", "0.6.7", "0.7.0", "0.7.1", "0.7.2", "0.7.3", "0.7.4", "0.7.5", "0.7.6", "0.7.7", "0.7.8", "0.7.9", "0.7.10", "0.7.11", "0.7.12", "0.7.13", "0.8.0", "0.8.1", "0.8.2"])
        self.assertEqual(msi_test.previous_versions("0.6.1"), [])
        self.assertLess(msi_test.parse_version(msi_test.OLDER_VERSION), (0, 6, 1))

    def test_msis_of_the_same_authoring_share_a_fingerprint_whatever_their_payload_and_version(self):
        def package(version, files, code, extra=()):
            return {
                "Property": [("ProductCode", code), ("ProductVersion", version), ("UpgradeCode", "{U}"),
                             ("ARPURLINFOABOUT", f"https://example.invalid/tree/v{version}")],
                "Upgrade": [("{U}", None, version, None, 1, None, "ME_UPGRADE_DETECTED")],
                "Feature": [("Complete", None, "Midnight Explorer", f"Midnight Explorer {version}", 1, 1)],
                "Component": [("MainExecutable", "{M}", "RootFolder", 260, None, "MainExecutable")]
                + [(f"c{index:032x}", f"{{C{index}}}", "RootFolder", 260, None, f"f{index:032x}") for index in files],
                "File": [("MainExecutable", "MainExecutable", "midnight-explorer.exe", 1000 + len(files), None, None,
                          512, 1)] + [(f"f{index:032x}", f"c{index:032x}", f"file{index}", 10, None, None, 512,
                                       index + 2) for index in files],
                "FeatureComponents": [("Complete", f"c{index:032x}") for index in files],
                "Media": [(1, len(files) + 1, None, "#payload.cab", None, None)],
                "CustomAction": [("SetUserInstallFolder", 51, "INSTALLDIR", "[LocalAppDataFolder]Programs")]
                + list(extra),
            }

        first = msi_test.installer_fingerprint(package("0.7.6", range(3), "{A}"), "0.7.6")
        self.assertEqual(msi_test.installer_fingerprint(package("0.7.13", range(1, 5), "{B}"), "0.7.13"), first)
        self.assertNotEqual(msi_test.installer_fingerprint(
            package("0.7.13", range(3), "{B}", [("SetMachineContext", 51, "ALLUSERS", "1")]), "0.7.13"), first)
        # Only the package's own version is written as <version>.
        self.assertNotEqual(msi_test.installer_fingerprint(package("0.7.13", range(3), "{B}"), "0.7.1"),
                            msi_test.installer_fingerprint(package("0.7.1", range(3), "{B}"), "0.7.1"))

    def test_the_upgrade_is_tested_over_the_newest_msi_of_each_generation_shared_by_shards(self):
        fingerprints = {"0.6.1": "a", "0.6.2": "b", "0.6.4": "c", "0.7.5": "c", "0.7.6": "d", "0.7.10": "d",
                        "0.7.13": "d"}
        groups = msi_test.generations(fingerprints)
        self.assertEqual(groups, [["0.6.1"], ["0.6.2"], ["0.6.4", "0.7.5"], ["0.7.6", "0.7.10", "0.7.13"]])
        self.assertEqual(msi_test.upgraded_from(groups), ["0.6.1", "0.6.2", "0.7.5", "0.7.13"])
        shards = [msi_test.upgraded_from(groups, (index, 3)) for index in (1, 2, 3)]
        self.assertEqual(shards, [["0.6.1", "0.7.13"], ["0.6.2"], ["0.7.5"]])
        self.assertEqual(msi_test.describe_generations(groups), "0.6.1; 0.6.2; 0.6.4 to 0.7.5; 0.7.6 to 0.7.13")
        self.assertEqual(msi_test.parse_shard("2/3"), (2, 3))
        for text in ("0/3", "4/3", "1", "a/b"):
            with self.assertRaises(msi_test.argparse.ArgumentTypeError):
                msi_test.parse_shard(text)

    def test_the_generations_must_list_exactly_the_published_msis_before_the_release(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / msi_test.GENERATIONS_FILE
            with self.assertRaisesRegex(msi_test.Failure, "run `previous` first"):
                msi_test.published_generations(folder, "0.6.4")
            self.assertEqual(msi_test.published_generations(folder, "0.6.4", dry_run=True),
                             [["0.6.1"], ["0.6.2"], ["0.6.3"]])
            path.write_text(json.dumps({"generations": [{"versions": ["0.6.1"]}, {"versions": ["0.6.2"]}]}),
                            encoding="utf-8")
            with self.assertRaisesRegex(msi_test.Failure, "not the published MSIs older than 0.6.4"):
                msi_test.published_generations(folder, "0.6.4")
            path.write_text(json.dumps({"generations": [{"versions": ["0.6.1"]}, {"versions": ["0.6.2", "0.6.3"]}]}),
                            encoding="utf-8")
            self.assertEqual(msi_test.published_generations(folder, "0.6.4"), [["0.6.1"], ["0.6.2", "0.6.3"]])

    def test_previous_can_keep_only_the_msis_used_for_upgrade_tests(self):
        temporary = ROOT / "_build" / "tmp"
        temporary.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=temporary) as folder:
            folder = Path(folder)
            seed, key_id = bytes(32), b"msi-test"
            signing = msi_test._load("release_signing", "release-signing.py")
            signing.PUBLIC_KEY = folder / "test.pub"
            signing.PUBLIC_KEY.write_text(signing.public_key_text(seed, key_id), encoding="ascii")

            def download(command, **_):
                version = command[3].removeprefix("v")
                output = Path(command[command.index("--dir") + 1])
                filename = command[command.index("--pattern") + 1]
                authoring = b"A" if version in ("0.6.1", "0.6.2") else b"B"
                (output / filename).write_bytes(authoring)
                sums = f"{hashlib.sha256(authoring).hexdigest()}  {filename}\n".encode("ascii")
                (output / "SHA256SUMS").write_bytes(sums)
                signature = signing.signature_text(seed, key_id, sums, signing.release_marker(version))
                (output / "SHA256SUMS.minisig").write_text(signature, encoding="ascii")
                return subprocess.CompletedProcess(command, 0)

            def msi_tables(path):
                return {"Property": [("Authoring", path.read_text(encoding="ascii"))]}

            with mock.patch.object(msi_test, "_load", return_value=signing), \
                    mock.patch.object(msi_test.package_msi, "workspace_version", return_value="0.6.4"), \
                    mock.patch.object(msi_test.subprocess, "run", side_effect=download), \
                    mock.patch.object(msi_test, "msi_tables", side_effect=msi_tables):
                for option, kept in (([], ["0.6.1", "0.6.2", "0.6.3"]),
                                     (["--representatives-only"], ["0.6.2", "0.6.3"])):
                    with self.subTest(option=option):
                        output = folder / ("representatives" if option else "full")
                        args = ["previous", "--repository", "owner/repo", "--output", str(output), *option]
                        self.assertEqual(msi_test.main(args, out=io.StringIO()), 0)
                        self.assertEqual(msi_test.published_generations(output, "0.6.4"),
                                         [["0.6.1", "0.6.2"], ["0.6.3"]])
                        self.assertEqual(sorted(path.parent.name for path in output.glob("*/*.msi")),
                                         [f"v{version}" for version in kept])
                        self.assertEqual(len(list(output.glob("*/SHA256SUMS"))), 3)
                        self.assertEqual(len(list(output.glob("*/SHA256SUMS.minisig"))), 3)

    def test_silent_msiexec_arguments_choose_the_scope_and_keep_a_verbose_log(self):
        self.assertEqual(msi_test.msiexec_arguments("install", "a.msi", "a.log", "user"),
                         ["/i", "a.msi", "/qn", "/norestart", "/l*v", "a.log", "ALLUSERS=2", "MSIINSTALLPERUSER=1"])
        self.assertEqual(msi_test.msiexec_arguments("install", "a.msi", "a.log", "machine")[-1], "ALLUSERS=1")
        self.assertEqual(msi_test.msiexec_arguments("install", "a.msi", "a.log")[-1], "a.log")
        self.assertEqual(msi_test.msiexec_arguments("repair", "a.msi", "a.log")[:3], ["/fomus", "a.msi", "/qn"])
        self.assertEqual(msi_test.msiexec_arguments("uninstall", "a.msi", "a.log")[0], "/x")
        with self.assertRaises(ValueError):
            msi_test.msiexec_arguments("uninstall", "a.msi", "a.log", "user")
        with self.assertRaises(ValueError):
            msi_test.msiexec_arguments("install", "a.msi", "a.log", "everyone")

    def test_a_file_still_open_elsewhere_is_deleted_once_released_within_the_bound(self):
        class Held:
            def __init__(self, refusals):
                self.refusals = refusals
                self.deleted = False

            def unlink(self):
                if self.refusals:
                    self.refusals -= 1
                    raise PermissionError(32, "The process cannot access the file")
                self.deleted = True

        now = [0.0]
        def sleep(seconds):
            now[0] += seconds
        def clock():
            return now[0]
        released = Held(3)
        msi_test.unlink_released(released, timeout=5, sleep=sleep, clock=clock)
        self.assertTrue(released.deleted)
        self.assertEqual(now[0], 0.75)
        held = Held(1000)
        with self.assertRaises(PermissionError):
            msi_test.unlink_released(held, timeout=5, sleep=sleep, clock=clock)
        self.assertFalse(held.deleted)

    def test_a_downgrade_is_refused_by_the_launch_condition(self):
        text = f"MSI (c) ... {msi_test.DOWNGRADE_TEXT}. Uninstall it first to install this one."
        expected = msi_test.refusal_text("downgrade", "user")
        for data in (b"\xff\xfe" + text.encode("utf-16-le"), text.encode("cp1252"), b"\xef\xbb\xbf" + text.encode()):
            self.assertTrue(msi_test.install_refused(1603, msi_test.decode_log(data), expected))
        self.assertFalse(msi_test.install_refused(0, text, expected))
        self.assertFalse(msi_test.install_refused(1603, "Error 2228", expected))

    def test_the_other_scope_is_refused_with_its_own_message(self):
        # One scope at a time: each scope names the other scope's copy to remove first.
        messages = msi_test.OTHER_SCOPE_TEXTS
        self.assertIn("before installing it just for you", messages["user"])
        self.assertIn("before installing it for all users", messages["machine"])
        for text in messages.values():
            self.assertIn("Remove it in Settings > Apps > Installed apps", text)
            self.assertTrue(text.isascii(), "the package's strings stay ASCII")
        # The log check needs the first sentence, which names the scope that has the copy.
        user = msi_test.refusal_text("other-scope", "user")
        machine = msi_test.refusal_text("other-scope", "machine")
        self.assertEqual(user, "Midnight Explorer is already installed for all users.")
        self.assertEqual(machine, "Midnight Explorer is already installed just for you.")
        log = f"MSI (s) (A0:B4) [12:00:00:000]: Product: Midnight Explorer -- {messages['user']}\r\n"
        self.assertTrue(msi_test.install_refused(1603, log, user))
        self.assertFalse(msi_test.install_refused(1603, log, machine))
        self.assertFalse(msi_test.install_refused(0, log, user))
        with self.assertRaises(ValueError):
            msi_test.refusal_text("other", "user")
        self.assertEqual([msi_test.other_scope(scope) for scope in msi_test.SCOPES], ["machine", "user"])

    def test_the_dialog_script_installs_or_expects_the_refusal(self):
        command = msi_test.ui_command("a.msi", "machine", "a.log", "a.png")
        self.assertEqual(command[-2:], ["-Expect", "install"])
        self.assertIn("msi-ui-install.ps1", command[command.index("-File") + 1])
        self.assertEqual(msi_test.ui_command("a.msi", "user", "a.log", "a.png", "refuse")[-2:], ["-Expect", "refuse"])
        with self.assertRaises(ValueError):
            msi_test.ui_command("a.msi", "user", "a.log", "a.png", "maybe")

    def test_installed_files_must_equal_the_payload_exactly(self):
        expected = {"a.exe": "1", "sub/b.txt": "2"}
        self.assertEqual(msi_test.compare_files(expected, dict(expected)), [])
        self.assertEqual(msi_test.compare_files(expected, {"a.exe": "1", "sub/b.txt": "3", "BUILD-INFO.json": "4"}),
                         ["not in the release payload: BUILD-INFO.json", "differs from the release payload: sub/b.txt"])
        self.assertEqual(msi_test.compare_files(expected, {"a.exe": "1"}), ["missing sub/b.txt"])

    def test_a_per_user_icon_path_is_expanded_before_it_is_checked(self):
        # Windows Installer records a per-user product's DisplayIcon with %APPDATA%
        # unexpanded (the first CI run refused an installed per-user copy for it).
        with tempfile.TemporaryDirectory() as folder:
            icon = Path(folder) / "ProductIcon.ico"
            icon.write_bytes(b"icon")
            with mock.patch.dict(os.environ, {"MSI_TEST_ICON_HOME": folder}):
                # The host's separator, so that the expanded path also exists on Linux.
                self.assertTrue(msi_test.icon_file_exists("%MSI_TEST_ICON_HOME%" + os.sep + "ProductIcon.ico"))
                self.assertFalse(msi_test.icon_file_exists("%MSI_TEST_ICON_HOME%" + os.sep + "missing.ico"))

    def test_installed_apps_entry_names_the_product_version_publisher_folder_and_icon(self):
        folder = Path(r"C:\Program Files\Midnight Explorer (MSI)")
        values = {"DisplayName": "Midnight Explorer", "DisplayVersion": "0.6.2", "Publisher": "Tomas Jelinek",
                  "WindowsInstaller": 1, "NoModify": 1, "InstallLocation": str(folder) + "\\",
                  "DisplayIcon": r"C:\Windows\Installer\{X}\ProductIcon.ico"}
        self.assertEqual(msi_test.check_uninstall_entry(values, "0.6.2", folder, lambda path: True), [])
        problems = msi_test.check_uninstall_entry(dict(values, DisplayVersion="0.0.1", NoModify=None), "0.6.2",
                                                  folder, lambda path: False)
        self.assertEqual(len(problems), 3, problems)
        reduced = {name: values[name] for name in ("DisplayName", "DisplayVersion", "Publisher",
                                                   "InstallLocation", "DisplayIcon")}
        self.assertEqual(msi_test.check_uninstall_entry(reduced, "0.6.2", folder, lambda path: True,
                                                        registry=False), [])

    def test_shortcut_target_and_start_folder_follow_the_scope(self):
        target = r"C:\Users\me\AppData\Local\Programs\Midnight Explorer (MSI)\midnight-explorer.exe"
        info = msi_test.parse_shortcut(shell_link(target, working=r"C:\Users\me"))
        self.assertEqual(info, {"target": target, "working_folder": r"C:\Users\me", "arguments": None})
        user = msi_test.expected_working_folder("user", ENVIRONMENT)
        self.assertEqual(msi_test.check_shortcut(info, Path(target), user), [])
        # All users: the Windows drive's root, never the installing account's profile.
        machine = msi_test.expected_working_folder("machine", ENVIRONMENT)
        self.assertEqual(machine, "C:\\")
        self.assertEqual(len(msi_test.check_shortcut(info, Path(target), machine)), 1)
        root = msi_test.parse_shortcut(shell_link(target, working="C:\\"))
        self.assertEqual(msi_test.check_shortcut(root, Path(target), machine), [])
        literal = msi_test.parse_shortcut(shell_link(target, working="%USERPROFILE%", arguments="--x"))
        self.assertEqual(len(msi_test.check_shortcut(literal, Path(target), machine)), 2)
        variable = msi_test.parse_shortcut(shell_link(environment_target=r"%ProgramFiles%\a.exe"))
        self.assertEqual(variable["target"], r"%ProgramFiles%\a.exe")
        with self.assertRaises(ValueError):
            msi_test.parse_shortcut(b"not a link")

    def test_scope_folders_and_shortcuts(self):
        self.assertEqual(msi_test.install_folder("user", ENVIRONMENT),
                         Path(ENVIRONMENT["LOCALAPPDATA"]) / "Programs" / "Midnight Explorer (MSI)")
        self.assertEqual(msi_test.install_folder("machine", ENVIRONMENT).name, "Midnight Explorer (MSI)")
        self.assertIn("ProgramData", str(msi_test.shortcut_path("machine", ENVIRONMENT)))
        self.assertEqual(msi_test.shortcut_path("user", ENVIRONMENT).name, "Midnight Explorer.lnk")

    def test_only_administrators_may_change_the_all_users_folder(self):
        users, everyone = "S-1-5-32-545", "S-1-1-0"
        baseline = [{"Path": "C:\\Program Files", "Rules": [
            {"Sid": users, "Rights": -1610612736, "Allow": True, "InheritOnly": True},
            {"Sid": "S-1-5-32-544", "Rights": 268435456, "Allow": True, "InheritOnly": True}]}]
        installed = [{"Path": "C:\\Program Files\\Midnight Explorer (MSI)", "Rules": [
            {"Sid": users, "Rights": 1179817, "Allow": True, "InheritOnly": False},       # read and execute
            {"Sid": "S-1-5-18", "Rights": 2032127, "Allow": True, "InheritOnly": False},  # SYSTEM full control
            {"Sid": "S-1-3-0", "Rights": 268435456, "Allow": True, "InheritOnly": True},  # CREATOR OWNER
            {"Sid": users, "Rights": -1610612736, "Allow": True, "InheritOnly": True}]}]
        self.assertEqual(msi_test.write_grants(installed, baseline), [])
        changed = [{"Path": "x", "Rules": [{"Sid": users, "Rights": 1245631, "Allow": True, "InheritOnly": False},
                                           {"Sid": everyone, "Rights": 0x10000000, "Allow": True, "InheritOnly": True},
                                           {"Sid": everyone, "Rights": 2032127, "Allow": False, "InheritOnly": False}]}]
        self.assertEqual(len(msi_test.write_grants(changed, baseline)), 2)
        # What Program Files itself grants (here to Users) is not an addition.
        users_write = [{"Path": "x", "Rules": changed[0]["Rules"][:1]}]
        self.assertEqual(msi_test.write_grants(users_write, [{"Path": "p", "Rules": changed[0]["Rules"][:1]}]), [])

    def test_ice_errors_beyond_the_recorded_findings_fail(self):
        messages = [
            "ICE03\t1\tTable: File Column: File Missing specifications in _Validation Table (or Old Database)\tice03.html",
            "ICE57\t1\tComponent 'StartMenuShortcut' has both per-user data and a keypath that can be either",
            "ICE38\t1\tComponent X installs to user profile.\tice38.html",
            "ICE61\t2\tThis product should remove only older versions of itself.",
            "ICE99\t0\tICE99 failed to run",
            "ICE01\t3\tCreated 05/21/98.",
            "Action start 12:00:00: ICE01.",
        ]
        unexpected, recorded, warnings = msi_test.ice_findings(messages)
        self.assertEqual([item[0] for item in unexpected], ["ICE38", "ICE99"])
        self.assertEqual([item[0] for item in recorded], ["ICE03", "ICE57"])
        self.assertEqual([item[0] for item in warnings], ["ICE61"])
        self.assertEqual(msi_test.known_counts(recorded),
                         {("ICE03", "Missing specifications in _Validation Table"): 1,
                          ("ICE57", "Component 'StartMenuShortcut' has both per-user data and a keypath"): 1})
        self.assertIsNone(msi_test.parse_ice_message("ICE01\t7\tunknown type"))

    def test_older_readme_names_its_own_version_and_source(self):
        text = "Midnight Explorer 0.6.2 - Windows x64\nhttps://github.com/TomasJelinek/fm/tree/v0.6.2\n"
        self.assertEqual(msi_test.rewrite_version(text, "0.6.2", "0.0.1"),
                         "Midnight Explorer 0.0.1 - Windows x64\nhttps://github.com/TomasJelinek/fm/tree/v0.0.1\n")


class Plan(unittest.TestCase):
    @staticmethod
    def rank(package):
        """Version order of the test's packages: 0.0.1, the published MSIs, the release."""
        return {"older": 0, "new": 2}.get(package, 1)

    def simulate(self, steps):
        """Installed (package, scope) pairs after each step, as Windows Installer would leave them."""
        installed = set()
        for operation, details in steps:
            package, scope = details.get("package"), details.get("scope")
            if operation in ("install", "ui-install", "install-refused", "ui-refused"):
                scope = scope or "user"  # the published MSIs are per user
                other = {item for item in installed if item[1] != scope}
                same = {item for item in installed if item[1] == scope}
                # One version cannot be in both scopes: Windows Installer would maintain
                # the copy that is installed instead (exit 0, nothing added).
                self.assertNotIn(package, {item[0] for item in other},
                                 f"{package} is already installed in the other scope")
                downgrade = any(self.rank(item[0]) > self.rank(package) for item in same)
                if operation.endswith("-refused"):
                    reason = details.get("reason", "other-scope")
                    if reason == "other-scope":
                        # One scope at a time: refused while the other scope has a copy.
                        self.assertTrue(other, f"nothing in the other scope refuses {package} ({scope})")
                    else:
                        self.assertEqual(reason, "downgrade")
                        self.assertTrue(downgrade and not other, f"{package} ({scope}) is no downgrade: {installed}")
                    continue
                self.assertFalse(other, f"{package} ({scope}) would be refused: the other scope has {other}")
                self.assertFalse(downgrade, f"{package} would be a downgrade, not an install")
                installed = (installed - same) | {(package, scope)}
            elif operation == "check-published":
                self.assertIn((package, "user"), installed)
            elif operation in ("repair", "uninstall"):
                scopes = {item[1] for item in installed if item[0] == package}
                self.assertEqual(len(scopes), 1, f"{operation} of {package} is ambiguous: {installed}")
                if operation == "uninstall":
                    installed = {item for item in installed if item[0] != package}
            elif operation == "check-installed":
                self.assertIn((package, scope), installed, f"{operation} after {installed}")
            elif operation == "check-removed":
                self.assertFalse({item for item in installed if item[1] == scope})
            elif operation == "check-nothing-installed":
                self.assertEqual(installed, set())
        return installed

    def test_every_scenario_ends_with_nothing_installed(self):
        for scenarios in (["scopes"], ["previous"], ["ui"], ["scopes", "previous", "ui"]):
            with self.subTest(scenarios=scenarios):
                steps = msi_test.plan(scenarios, "0.7.0", ["0.6.1", "0.6.2"])
                self.assertEqual(steps[:2], [("preflight", {}), ("marker", {})])
                self.assertEqual(steps[-1], ("check-nothing-installed", {}))
                self.assertEqual(self.simulate(steps), set())

    def test_scopes_cover_upgrade_downgrade_repair_permissions_one_scope_at_a_time(self):
        steps = msi_test.plan(["scopes"], "0.6.2", [], ui_smoke=True)
        operations = [operation for operation, _ in steps]
        for scope in msi_test.SCOPES:
            for operation in ("install", "install-refused", "repair", "smoke"):
                self.assertIn((operation, scope), [(o, d.get("scope")) for o, d in steps])
        self.assertIn(("smoke", {"scope": "machine", "ui": True}), steps)
        self.assertEqual(operations.count("check-permissions"), 1)
        # One scope at a time: copies in both scopes would share component codes, so
        # while one scope has a copy the other is refused, in both directions; the copy
        # stays installed and nothing reaches the other scope.
        for scope in msi_test.SCOPES:
            other = msi_test.other_scope(scope)
            refused = steps.index(("install-refused", {"package": "new", "scope": other, "reason": "other-scope"}))
            self.assertEqual(steps[refused - 1], ("check-installed", {"package": "older", "scope": scope}))
            self.assertEqual(steps[refused + 1:refused + 3], [("check-installed", {"package": "older", "scope": scope}),
                                                              ("check-removed", {"scope": other})])
            self.assertIn(("install-refused", {"package": "older", "scope": scope, "reason": "downgrade"}), steps)
        self.assertNotIn("check-side-by-side", operations)
        installs = [index for index, (o, d) in enumerate(steps) if o == "install" and d["package"] == "new"]
        removals = [index for index, (o, d) in enumerate(steps) if o == "uninstall"]
        self.assertEqual(len(removals), 2)
        self.assertLess(removals[0], installs[1])
        self.assertIn("check-marker", operations[removals[-1]:])
        # Every installation, refusal and repair is checked before the next step changes anything.
        for index, (operation, details) in enumerate(steps):
            if operation in ("install", "install-refused", "repair") and details.get("package") != "older":
                self.assertTrue(steps[index + 1][0].startswith("check-"), steps[index:index + 2])

    def test_published_msis_are_upgraded_in_the_per_user_folder(self):
        steps = msi_test.plan(["previous"], "0.7.0", ["0.6.1", "0.6.2"])
        installs = [details["package"] for operation, details in steps if operation == "install"]
        self.assertEqual(installs, ["previous-0.6.1", "new", "previous-0.6.2", "new"])
        self.assertNotIn("ui-install", [operation for operation, _ in steps])
        # Each published per-user copy is found and refuses an installation for all users.
        refusals = [index for index, (operation, _) in enumerate(steps) if operation == "install-refused"]
        self.assertEqual([steps[index] for index in refusals],
                         [("install-refused", {"package": "new", "scope": "machine", "reason": "other-scope"})] * 2)
        for index, published in zip(refusals, ("0.6.1", "0.6.2")):
            self.assertEqual(steps[index - 1], ("check-published", {"package": f"previous-{published}"}))
            self.assertEqual(steps[index + 1:index + 3], [("check-published", {"package": f"previous-{published}"}),
                                                          ("check-removed", {"scope": "machine"})])

    def test_dialogs_refuse_the_other_choice_and_upgrade_in_the_same_scope(self):
        steps = msi_test.plan(["ui"], "0.7.0", [])
        for scope in msi_test.SCOPES:
            other = msi_test.other_scope(scope)
            refused = steps.index(("ui-refused", {"package": "new", "scope": other}))
            self.assertEqual(steps[refused - 2], ("install", {"package": "older", "scope": scope}))
            self.assertEqual(steps[refused + 1:refused + 3], [("check-installed", {"package": "older", "scope": scope}),
                                                              ("check-removed", {"scope": other})])
            upgraded = steps.index(("ui-install", {"package": "new", "scope": scope}))
            self.assertEqual(steps[upgraded + 1], ("check-replaced", {"package": "older", "scope": scope}))


def stand_in_inputs(inputs):
    """The build outputs that `stand_in` packs: executable, helper, viewers and filesystems."""
    (inputs / "viewers/midnight-viewer-basic").mkdir(parents=True)
    (inputs / "filesystems/native").mkdir(parents=True)
    (inputs / "me.exe").write_bytes(b"MZ explorer")
    (inputs / "helper.exe").write_bytes(b"MZ helper")
    (inputs / "viewers/midnight-viewer-basic/viewer.json").write_text("{}")
    (inputs / "filesystems/native/provider.json").write_text("{}")
    return inputs / "me.exe", inputs / "helper.exe", inputs / "viewers", inputs / "filesystems"


class PrepareConcurrency(unittest.TestCase):
    def test_builds_have_separate_processes_and_failure_leaves_no_manifest(self):
        temporary = ROOT / "_build" / "tmp"
        temporary.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=temporary) as folder:
            folder = Path(folder)
            archive = msi_test.stand_in(*stand_in_inputs(folder / "in"), folder / "zip", out=io.StringIO())
            work = folder / "work"
            both_builds = threading.Barrier(2, timeout=5)

            def new_build(command, **_):
                self.assertEqual(Path(command[2]).name, "package-msi.py")
                self.assertEqual(Path(command[-1]), work / "new")
                both_builds.wait()
                return subprocess.CompletedProcess(command, 1, stderr="new fixture failed")

            def older_build(older, output, *, repository=ROOT, out):
                self.assertEqual(Path(older).parent, work / "older/_build")
                self.assertEqual(repository, work / "older")
                self.assertEqual(output, repository / "_build/msi")
                both_builds.wait()
                return output / "older.msi"

            with mock.patch.object(msi_test.subprocess, "run", side_effect=new_build), \
                    mock.patch.object(msi_test.package_msi, "build", side_effect=older_build):
                with self.assertRaisesRegex(msi_test.Failure, "new fixture failed"):
                    msi_test.prepare(archive, work, out=io.StringIO())
            self.assertFalse((work / "manifest.json").exists())


@unittest.skipUnless(os.name == "nt", "The MSI is built with the Windows Installer API")
class Prepared(unittest.TestCase):
    def setUp(self):
        temporary = ROOT / "_build" / "tmp"
        temporary.mkdir(parents=True, exist_ok=True)
        self.owner = tempfile.TemporaryDirectory(dir=temporary)
        self.folder = Path(self.owner.name)

    def tearDown(self):
        self.owner.cleanup()

    def test_stand_in_prepare_and_dry_run(self):
        inputs = stand_in_inputs(self.folder / "in")
        out = io.StringIO()
        archive = msi_test.stand_in(*inputs, self.folder / "zip", out=out)
        payload, hashes = msi_test.payload_hashes(archive)
        self.assertEqual(payload.version, msi_test.package_msi.workspace_version())
        self.assertEqual(hashes["midnight-explorer.exe"], hashlib.sha256(b"MZ explorer").hexdigest())
        self.assertIn("viewers/midnight-viewer-basic/viewer.json", hashes)
        self.assertIn("filesystems/native/provider.json", hashes)
        with zipfile.ZipFile(archive) as bundle:
            info = json.loads(bundle.read(f"{payload.root}/BUILD-INFO.json"))
        self.assertEqual(info["binary_sha256"], hashlib.sha256(b"MZ explorer").hexdigest())
        with self.assertRaisesRegex(msi_test.Failure, "exists"):
            msi_test.stand_in(*inputs, self.folder / "zip", out=out)

        manifest = msi_test.prepare(archive, self.folder / "work", out=out)
        older_payload, older_hashes = msi_test.payload_hashes(manifest["older"]["zip"])
        self.assertEqual(older_payload.version, msi_test.OLDER_VERSION)
        self.assertEqual(set(older_hashes), set(hashes))
        self.assertNotEqual(older_hashes["README.txt"], hashes["README.txt"])
        self.assertEqual(older_hashes["midnight-explorer.exe"], hashes["midnight-explorer.exe"])
        self.assertEqual(msi_test.package_property(manifest["older"]["msi"], "ProductVersion"), msi_test.OLDER_VERSION)
        self.assertEqual(msi_test.package_property(manifest["new"]["msi"], "UpgradeCode"),
                         msi_test.package_property(manifest["older"]["msi"], "UpgradeCode"))
        # Two versions built by this package-msi.py: one generation.
        self.assertEqual(
            msi_test.installer_fingerprint(msi_test.msi_tables(manifest["new"]["msi"]), manifest["version"]),
            msi_test.installer_fingerprint(msi_test.msi_tables(manifest["older"]["msi"]), msi_test.OLDER_VERSION))

        plan_text = io.StringIO()
        msi_test.main(["run", "--work", str(self.folder / "work"), "--dry-run", "--ui-smoke"], out=plan_text)
        text = plan_text.getvalue()
        self.assertIn("msiexec.exe /i", text)
        self.assertIn("ALLUSERS=1", text)
        self.assertIn("--ui-smoke-test --software", text)
        self.assertIn('- install-refused {"package": "new", "scope": "machine", "reason": "other-scope"}', text)
        self.assertRegex(text, r"Planned: \d+ steps of scopes")
        self.assertEqual(sorted(path.name for path in (self.folder / "work").iterdir()),
                         ["manifest.json", "new", "older"], "a dry run writes nothing")

        # The second of three runners upgrades over every third generation's newest MSI.
        previous = self.folder / "previous"
        previous.mkdir()
        published = msi_test.previous_versions(manifest["version"])
        (previous / msi_test.GENERATIONS_FILE).write_text(json.dumps({"generations": [
            {"versions": published[:-2]}, {"versions": [published[-2]]}, {"versions": [published[-1]]}]}),
            encoding="utf-8")
        plan_text = io.StringIO()
        msi_test.main(["run", "--work", str(self.folder / "work"), "--dry-run", "--scenario", "previous",
                       "--previous", str(previous), "--shard", "2/3"], out=plan_text)
        installed = re.findall(r'- install \{"package": "previous-([\d.]+)"', plan_text.getvalue())
        self.assertEqual(installed, [published[-2]])


# Dot-sources msi-dialogs.ps1 as msi-ui-install.ps1 does; on an error it presses Cancel,
# so that the dialog ends.
DIALOG_DRIVER = r"""
$ErrorActionPreference = 'Stop'
. $env:ME_MSI_DIALOGS
$process = Get-Process -Id ([int]$env:ME_DIALOG_PROCESS)
try {
%s
} catch {
  $cancel = Get-DialogControl $process.Id button '^Cancel$'
  if ($cancel) { [MidnightMsiTest.Dialogs]::Press($cancel) }
  throw
}
"""
# The radio button that the CI scenario chooses in ScopeDlg (Windows Installer then sets
# ME_SCOPE and applies the dialog's control conditions).
CHOOSE_ALL_USERS = r"""
  $option = Wait-DialogControl $process radio '^For all users' 60
  [MidnightMsiTest.Dialogs]::Press($option)
  Wait-DialogChecked $option
"""
PRESS_CANCEL = "[MidnightMsiTest.Dialogs]::Press((Wait-DialogControl $process button '^Cancel$' 10))"
# What AppSearch sets from the registry key of a copy just for you.
USER_COPY = ("ME_USER_COPY", "C:\\Users\\me\\AppData\\Local\\Programs\\Midnight Explorer (MSI)\\")


@unittest.skipUnless(os.name == "nt", "Windows Installer's dialogs")
class Dialogs(unittest.TestCase):
    """The dialog driver of the full-UI scenario (msi-dialogs.ps1) on the real ScopeDlg of a
    stand-in MSI, which Windows Installer shows in a session of this process that runs only
    the dialog's action: nothing is installed. UI Automation of Windows PowerShell shows the
    dialog's controls as panes only, so the driver finds and presses them by their windows."""

    @classmethod
    def setUpClass(cls):
        temporary = ROOT / "_build" / "tmp"
        temporary.mkdir(parents=True, exist_ok=True)
        cls.owner = tempfile.TemporaryDirectory(dir=temporary)
        folder = Path(cls.owner.name)
        archive = msi_test.stand_in(*stand_in_inputs(folder / "in"), folder / "zip", out=io.StringIO())
        cls.msi = msi_test.package_msi.build(archive, out=io.StringIO())

    @classmethod
    def tearDownClass(cls):
        cls.owner.cleanup()

    def drive(self, steps, properties=()):
        """ScopeDlg's result (0: ended to install, 1602: cancelled) and the driver's output."""
        import msi_database
        result = {}
        with msi_database.Session(self.msi, ui=True) as session:
            for name, value in properties:
                session.set(name, value)
            dialog = threading.Thread(target=lambda: result.update(code=session.do("ScopeDlg")), daemon=True)
            dialog.start()
            environment = msi_test.windows_powershell_environment(
                ME_MSI_DIALOGS=str(ROOT / "scripts" / "msi-dialogs.ps1"), ME_DIALOG_PROCESS=str(os.getpid()))
            completed = subprocess.run(
                ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                 "-Command", DIALOG_DRIVER % steps],
                capture_output=True, text=True, timeout=180, env=environment)
            dialog.join(60)
            self.assertFalse(dialog.is_alive(), "ScopeDlg did not end: " + completed.stdout + completed.stderr)
        self.assertEqual(completed.returncode, 0, completed.stdout + completed.stderr)
        return result["code"], completed.stdout.splitlines()

    def test_the_other_scope_shows_its_install_button_disabled_and_why(self):
        # The step of `run --scenario ui` that never passed in CI: For all users beside a
        # copy just for you.
        code, output = self.drive(CHOOSE_ALL_USERS + r"""
  'note: ' + (Wait-DialogControl $process text 'Remove it in Settings > Apps > Installed apps' 10).Text
  'enabled: ' + (Get-DialogControl $process.Id button '^Install$')
  'disabled: ' + (Get-DialogControl $process.Id button '^Install$' $false)
""" + PRESS_CANCEL, [USER_COPY])
        self.assertEqual(output, ["note: " + msi_test.package_msi.OTHER_SCOPE_REFUSALS["machine"],
                                  "enabled: ", "disabled: button 'Install' (disabled)"])
        self.assertEqual(code, 1602)

    def test_without_another_copy_the_choice_installs(self):
        code, output = self.drive(CHOOSE_ALL_USERS + r"""
  'note: ' + (Get-DialogControl $process.Id text 'Remove it in Settings')
  [MidnightMsiTest.Dialogs]::Press((Wait-DialogControl $process button '^Install$' 10))
""")
        self.assertEqual(output, ["note: "])
        self.assertEqual(code, 0, "Install ends ScopeDlg to install")

    def test_only_a_shown_enabled_control_is_pressed(self):
        code, output = self.drive(CHOOSE_ALL_USERS + r"""
  $install = Get-DialogControl $process.Id button '^Install$' $false
  try { [MidnightMsiTest.Dialogs]::Press($install); 'pressed' } catch { 'refused: ' + $_.Exception.InnerException.Message }
""" + PRESS_CANCEL, [USER_COPY])
        self.assertEqual(output, ["refused: Cannot press button 'Install' (disabled): it is not shown and enabled"])
        self.assertEqual(code, 1602)


if __name__ == "__main__":
    unittest.main()
