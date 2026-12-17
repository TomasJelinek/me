#!/usr/bin/env python3
"""Build the pinned FFmpeg 9.0.2 MSVC prefix that Windows release builds require.

Windows builds take a prebuilt prefix (MIDNIGHT_FFMPEG_PREFIX; docs/release-build.md).
This script makes it as the release machine does: it downloads the source archive, its
signature and the FFmpeg release key into `.tools/media-native/` (or reuses them there),
checks the archive's pinned SHA-256 and its signature with `gpg`, extracts it and runs
`scripts/build-media-ffmpeg.sh ... msvc` in MSYS2's bash with the MSVC tools of the
current developer environment (vcvarsall). A prefix that this script built before with
the same source, script, options and MSVC tools is checked and reused.

Run it in a developer environment of the release's MSVC toolset, with MSYS2's `make` and
`diffutils` installed and `gpg` on PATH. It prints one JSON object:
`{"prefix": ..., "source_archive": ..., "msvc": ...}`.
"""
import argparse
import functools
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import types
import uuid


REPOSITORY = Path(__file__).resolve().parents[1]
DEFAULT_BASH = Path(r"C:\msys64\usr\bin\bash.exe")


def load_ffmpeg_module():
    """The pinned download, verification and prefix checks of prepare-thumbnail-ffmpeg.py."""
    spec = importlib.util.spec_from_file_location(
        "prepare_thumbnail_ffmpeg", REPOSITORY / "scripts" / "prepare-thumbnail-ffmpeg.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    # On Windows a gpg daemon (gpg-agent, keyboxd) that the signature check started may
    # still hold files in its temporary home folder below _build when the check ends; the
    # folder is then left there instead of failing a verified source.
    module.tempfile = types.SimpleNamespace(TemporaryDirectory=functools.partial(
        tempfile.TemporaryDirectory, ignore_cleanup_errors=True))
    return module


def msvc_tools(environ):
    """The MSVC tool folder and version of the developer environment."""
    tools, version = environ.get("VCToolsInstallDir"), environ.get("VCToolsVersion")
    if not tools or not version:
        raise ValueError("Run this in an MSVC developer environment (vcvarsall.bat x64): "
                         "VCToolsInstallDir and VCToolsVersion are not set")
    binaries = Path(tools) / "bin" / "Hostx64" / "x64"
    for tool in ("cl.exe", "link.exe", "lib.exe"):
        if not (binaries / tool).is_file():
            raise ValueError(f"The MSVC developer environment lacks {binaries / tool}")
    return binaries, version.strip()


def bash_environment(environ, binaries, bash):
    """Environment for MSYS2's bash: MSVC first, so its link.exe wins over coreutils' link.

    Then MSYS2's own tools, so that its sort and find win over Windows' programs of
    those names; the rest of the developer environment's PATH follows.
    """
    environment = dict(environ)
    # A Windows PATH, separated by ';' on every host that runs the tests.
    environment["PATH"] = ";".join([str(binaries), str(Path(bash).parent), environ.get("PATH", "")])
    environment["MIDNIGHT_NATIVE_JOBS"] = environ.get("MIDNIGHT_NATIVE_JOBS") or str(os.cpu_count() or 2)
    return environment


def build(build_root, bash=DEFAULT_BASH, offline=False, environ=None):
    environ = os.environ if environ is None else environ
    ffmpeg = load_ffmpeg_module()
    binaries, msvc = msvc_tools(environ)
    bash = ffmpeg.regular_file(Path(bash))
    root = ffmpeg.build_directory(build_root)
    cache = ffmpeg.download_cache(ffmpeg.CACHE_ROOT)
    archive = ffmpeg.fetch_artifact(cache / ffmpeg.ARCHIVE_NAME, ffmpeg.SOURCE_URL,
                                    32 * 1024 * 1024, offline)
    signature = ffmpeg.fetch_artifact(cache / (ffmpeg.ARCHIVE_NAME + ".asc"),
                                      ffmpeg.SOURCE_URL + ".asc", 64 * 1024, offline)
    key = ffmpeg.fetch_artifact(cache / "ffmpeg-devel.asc", ffmpeg.KEY_URL, 64 * 1024, offline)
    ffmpeg.verify_release(archive, signature, key, root)
    script = ffmpeg.regular_file(REPOSITORY / "scripts" / "build-media-ffmpeg.sh")
    recipe = {"source_sha256": ffmpeg.SOURCE_SHA256, "script_sha256": ffmpeg.digest(script),
              "options": sorted(ffmpeg.expected_options("win32")), "platform": "win32",
              "msvc": msvc}
    prefix = ffmpeg.generated_child(root, "prefix")
    receipt = ffmpeg.generated_child(root, "verified-build.json")
    result = {"prefix": str(prefix), "source_archive": str(archive), "msvc": msvc}
    if receipt.is_file():
        saved = json.loads(receipt.read_text(encoding="utf-8"))
        if saved.get("recipe") == recipe:
            try:
                paths = ffmpeg.validate_prefix(prefix, "win32")
                if saved.get("artifacts") == ffmpeg.artifact_hashes(paths, prefix):
                    return result
            except (OSError, ValueError):
                pass
    for stale in ("source", "objects", "prefix"):
        path = ffmpeg.generated_child(root, stale)
        if path.exists():
            shutil.rmtree(path)
    receipt.unlink(missing_ok=True)
    source = ffmpeg.extract_source(archive, ffmpeg.generated_child(root, "source"))
    objects = ffmpeg.generated_child(root, "objects")
    # MSYS2's realpath reads D:/... paths; the prefix it installs to is the same folder.
    subprocess.run([str(bash), script.as_posix(), source.as_posix(), objects.as_posix(),
                    prefix.as_posix(), "msvc"], check=True, stdout=sys.stderr,
                   env=bash_environment(environ, binaries, bash))
    paths = ffmpeg.validate_prefix(prefix, "win32")
    temporary = receipt.with_name(uuid.uuid4().hex + ".json")
    try:
        with temporary.open("x", encoding="utf-8") as output:
            json.dump({"recipe": recipe, "artifacts": ffmpeg.artifact_hashes(paths, prefix)},
                      output, indent=2)
            output.write("\n")
        ffmpeg.replace_fresh(temporary, receipt)
    finally:
        temporary.unlink(missing_ok=True)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--build-root", required=True, type=Path,
                        help="absolute folder below the checkout's _build, such as _build/ffmpeg-msvc")
    parser.add_argument("--bash", type=Path, default=DEFAULT_BASH, help="MSYS2's bash.exe")
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    if sys.platform != "win32":
        print("FFmpeg MSVC build failed: it runs on Windows only", file=sys.stderr)
        return 2
    try:
        result = build(args.build_root.resolve(), args.bash, args.offline)
    except (OSError, ValueError, tarfile.TarError, subprocess.CalledProcessError) as error:
        print("FFmpeg MSVC build failed: " + str(error), file=sys.stderr)
        return 2
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    sys.exit(main())
