#!/usr/bin/env python3
"""The release packages that GitHub Actions builds, checked on both ends.

The `release-packages` workflow builds the published file set of a release
(docs/release-build.md, "Release builds on GitHub"). This script:

- `check-archive`: the pre-publish check of one packaged ZIP or tar.gz against the
  tested build (layout, modes and owners, no debug files, executable and helper
  byte-identical to the build).
- `manifest`: in the workflow's last job, checks the folder of the seven release files
  (names, `BUILD-INFO.json` version, target and revision) and writes
  `release-manifest.json` with their sizes and SHA-256 values.
- `fetch`: on the owner's machine, downloads that artifact for a pushed release tag,
  checks it against the tag's revision, its GitHub digest and the manifest, puts the
  files in `_build/releases/v<version>/` and writes `SHA256SUMS` with
  `release-signing.py checksums`. Signing stays a separate, local step.

Python 3.11 or later with its standard library; `fetch` also needs Git and the GitHub
CLI (`gh`), authenticated for the repository.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import zipfile


REPOSITORY = Path(__file__).resolve().parents[1]
DEFAULT_REPOSITORY = "TomasJelinek/fm"
WORKFLOW = ".github/workflows/release-packages.yml"
MANIFEST = "release-manifest.json"
WINDOWS = "x86_64-pc-windows-msvc"
LINUX = "x86_64-unknown-linux-gnu"
VERSION = re.compile(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z]+(?:\.[0-9A-Za-z]+)*)?")
REVISION = re.compile(r"[0-9a-f]{40}")
# Debug sidecars and intermediate objects that a release never ships.
DEBUG_SUFFIXES = (".pdb", ".ilk", ".obj", ".exp", ".debug", ".dwo", ".dwp", ".o")
MAX_ARTIFACT_BYTES = 4 * 1024**3


class ReleaseError(Exception):
    pass


def version_of(value):
    if not VERSION.fullmatch(value):
        raise ReleaseError(f"Not a release version: {value}")
    return value


def revision_of(value):
    if not REVISION.fullmatch(value):
        raise ReleaseError(f"Not a full 40-character Git revision: {value}")
    return value


def tag_version(tag):
    if not tag.startswith("v"):
        raise ReleaseError(f"Not a release tag: {tag}")
    return version_of(tag[1:])


def release_names(version):
    """The seven published files of a release, sorted as SHA256SUMS lists them."""
    windows = f"midnight-explorer-{version}-{WINDOWS}"
    linux = f"midnight-explorer-{version}-{LINUX}"
    return sorted([f"midnight-explorer-{version}-appimage-runtime-source.tar",
                   f"{windows}.msi", f"{windows}.zip", f"{linux}.AppImage", f"{linux}.deb",
                   f"{linux}.rpm", f"{linux}.tar.gz"])


def artifact_name(version, revision):
    return f"release-packages-{version_of(version)}-{revision_of(revision)}"


def digest(path):
    with open(path, "rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def archive_root(path):
    name = Path(path).name
    for suffix in (".zip", ".tar.gz"):
        if name.endswith(suffix):
            return name[:-len(suffix)]
    raise ReleaseError(f"Not a release ZIP or tar.gz: {name}")


def read_build_info(path):
    """The parsed BUILD-INFO.json of a release archive."""
    path = Path(path)
    member = archive_root(path) + "/BUILD-INFO.json"
    try:
        if path.name.endswith(".zip"):
            with zipfile.ZipFile(path) as bundle:
                data = bundle.read(member)
        else:
            with tarfile.open(path, "r:gz") as bundle:
                entry = bundle.getmember(member)
                if not entry.isfile():
                    raise ReleaseError(f"{member} is not a regular file")
                data = bundle.extractfile(entry).read()
    except KeyError:
        raise ReleaseError(f"{path.name} has no {member}") from None
    return json.loads(data.decode("utf-8"))


def check_build_info(path, version, revision):
    info = read_build_info(path)
    target = WINDOWS if Path(path).name.endswith(".zip") else LINUX
    expected = {"version": version, "target": target, "revision": revision, "profile": "release"}
    for key, value in expected.items():
        if info.get(key) != value:
            raise ReleaseError(f"{Path(path).name}: BUILD-INFO.json {key} is {info.get(key)!r}, "
                               f"expected {value!r}")
    return info


def regular(path):
    info = os.lstat(path)
    if not stat.S_ISREG(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
        raise ReleaseError(f"Not a regular file: {path}")
    return info.st_size


def check_folder(folder, version, revision, allow_manifest=False):
    """Records of the seven release files in `folder`, which holds nothing else."""
    folder = Path(folder)
    expected = release_names(version)
    present = sorted(entry.name for entry in folder.iterdir())
    allowed = set(expected) | ({MANIFEST} if allow_manifest else set())
    if not set(expected) <= set(present) or not set(present) <= allowed:
        raise ReleaseError(f"{folder} must hold exactly {', '.join(expected)}; it holds "
                           f"{', '.join(present) or 'nothing'}")
    for name in expected:
        if name.endswith((".zip", ".tar.gz")):
            check_build_info(folder / name, version, revision)
    return [{"name": name, "bytes": regular(folder / name), "sha256": digest(folder / name)}
            for name in expected]


def write_manifest(folder, version, revision, tag=None, run=None):
    folder = Path(folder)
    version, revision = version_of(version), revision_of(revision)
    if tag is not None and tag_version(tag) != version:
        raise ReleaseError(f"Tag {tag} does not name version {version}")
    target = folder / MANIFEST
    if os.path.lexists(target):
        raise ReleaseError(f"{target} exists")
    manifest = {"schema": 1, "version": version, "revision": revision, "tag": tag,
                "workflow_run": run, "files": check_folder(folder, version, revision)}
    with open(target, "x", encoding="utf-8", newline="\n") as output:
        json.dump(manifest, output, indent=2)
        output.write("\n")
    return manifest


def read_manifest(path, version, revision):
    manifest = json.loads(Path(path).read_text(encoding="utf-8"))
    if manifest.get("schema") != 1:
        raise ReleaseError("Unknown release manifest schema")
    if manifest.get("version") != version or manifest.get("revision") != revision:
        raise ReleaseError(f"The artifact was built from {manifest.get('version')} at "
                           f"{manifest.get('revision')}, not {version} at {revision}")
    files = manifest.get("files")
    if not isinstance(files, list) or [entry.get("name") for entry in files] != release_names(version):
        raise ReleaseError("The release manifest does not list the seven release files")
    return manifest


def verify_against_manifest(folder, manifest):
    folder = Path(folder)
    for entry in manifest["files"]:
        path = folder / entry["name"]
        if regular(path) != entry["bytes"] or digest(path) != entry["sha256"]:
            raise ReleaseError(f"{entry['name']} differs from the release manifest")


# ---- check-archive -------------------------------------------------------------------

def check_member_name(name, root):
    pure = PurePosixPath(name)
    if (pure.is_absolute() or "\\" in name or ".." in pure.parts or not pure.parts
            or pure.parts[0] != root):
        raise ReleaseError(f"Archive path outside its folder {root}/: {name}")
    if name.rstrip("/").lower().endswith(DEBUG_SUFFIXES):
        raise ReleaseError(f"Archive holds a debug or intermediate file: {name}")


def stream_digest(source):
    hasher, size = hashlib.sha256(), 0
    while block := source.read(1024 * 1024):
        hasher.update(block)
        size += len(block)
    return size, hasher.hexdigest()


def archive_files(path):
    """{relative path: (bytes, sha256, mode or None)} of an archive's files, layout checked.

    BUILD-INFO.json is returned whole under the key None.
    """
    path = Path(path)
    root = archive_root(path)
    files = {}
    if path.name.endswith(".zip"):
        with zipfile.ZipFile(path) as bundle:
            for entry in bundle.infolist():
                check_member_name(entry.filename, root)
                if stat.S_ISLNK(entry.external_attr >> 16):
                    raise ReleaseError(f"Archive holds a link: {entry.filename}")
                if not entry.is_dir():
                    relative = entry.filename[len(root) + 1:]
                    with bundle.open(entry) as source:
                        files[relative] = (*stream_digest(source), None)
                    if relative == "BUILD-INFO.json":
                        files[None] = bundle.read(entry)
        return files
    with tarfile.open(path, "r:gz") as bundle:
        for entry in bundle:
            check_member_name(entry.name, root)
            if entry.uid != 0 or entry.gid != 0 or entry.uname or entry.gname:
                raise ReleaseError(f"Archive entry not owned by 0/0 without names: {entry.name}")
            if entry.isdir():
                if entry.mode != 0o755:
                    raise ReleaseError(f"Folder mode {entry.mode:o} instead of 755: {entry.name}")
            elif entry.isfile():
                if entry.mode not in (0o755, 0o644):
                    raise ReleaseError(f"File mode {entry.mode:o} instead of 755 or 644: {entry.name}")
                relative = entry.name[len(root) + 1:]
                with bundle.extractfile(entry) as source:
                    files[relative] = (*stream_digest(source), entry.mode)
                if relative == "BUILD-INFO.json":
                    files[None] = bundle.extractfile(entry).read()
            else:
                raise ReleaseError(f"Archive holds a link or special file: {entry.name}")
    return files


def check_archive(path, build):
    """Check a packaged archive against the tested build folder; return a summary."""
    name = Path(path).name
    files = archive_files(path)
    if None not in files:
        raise ReleaseError(f"{name} has no BUILD-INFO.json")
    info = json.loads(files.pop(None).decode("utf-8"))
    binary = info.get("binary")
    helper = info.get("authorization_helper", {}).get("path")
    for entry in (binary, helper):
        if not isinstance(entry, str) or entry not in files:
            raise ReleaseError(f"{name} lacks {entry!r}")
        tested = Path(build) / entry
        if files[entry][1] != digest(tested):
            raise ReleaseError(f"{entry} in {name} differs from the tested {tested}")
        if files[entry][2] not in (None, 0o755):
            raise ReleaseError(f"{entry} in {name} is not executable")
    if files[binary][1] != info.get("binary_sha256"):
        raise ReleaseError("BUILD-INFO.json binary_sha256 does not match the executable")
    executables = 0
    for record in records(info):
        size, sha256, mode = files.get(record["path"], (None, None, None))
        if size != record.get("bytes", size) or sha256 != record["sha256"]:
            raise ReleaseError(f"{record['path']} does not match its BUILD-INFO.json record")
        if mode is not None and "executable" in record and (mode == 0o755) != bool(record["executable"]):
            raise ReleaseError(f"{record['path']} has mode {mode:o} against its record")
        executables += bool(record.get("executable"))
    return {"archive": name, "files": len(files), "executable_records": executables,
            "binary_sha256": info["binary_sha256"]}


def records(value):
    """Every file record (an object with a path and a sha256) anywhere in BUILD-INFO."""
    if isinstance(value, dict):
        if isinstance(value.get("path"), str) and isinstance(value.get("sha256"), str):
            yield value
        for item in value.values():
            yield from records(item)
    elif isinstance(value, list):
        for item in value:
            yield from records(item)


# ---- fetch ---------------------------------------------------------------------------

def run(command, **options):
    try:
        return subprocess.run(command, check=True, **options)
    except FileNotFoundError:
        raise ReleaseError(f"{command[0]} is not installed or not on PATH") from None
    except subprocess.CalledProcessError as error:
        raise ReleaseError(f"{' '.join(command[:3])} failed with exit status {error.returncode}") from None


def gh_json(*arguments):
    output = run(["gh", "api", *arguments], stdout=subprocess.PIPE).stdout
    return json.loads(output.decode("utf-8"))


def remote_tag_revision(repository, tag):
    reference = gh_json(f"repos/{repository}/git/ref/tags/{tag}")
    target = reference["object"]
    for _ in range(4):
        if target["type"] == "commit":
            return revision_of(target["sha"])
        if target["type"] != "tag":
            break
        target = gh_json(f"repos/{repository}/git/tags/{target['sha']}")["object"]
    raise ReleaseError(f"GitHub's tag {tag} does not name a commit")


def local_tag_revision(tag):
    output = run(["git", "-C", str(REPOSITORY), "rev-parse", "--verify", "--quiet",
                  f"refs/tags/{tag}^{{commit}}"], stdout=subprocess.PIPE).stdout
    return revision_of(output.decode("ascii").strip())


def choose_artifact(artifacts, name, run_id=None):
    """The newest unexpired artifact of that name (of that run, if given)."""
    candidates = [artifact for artifact in artifacts
                  if artifact.get("name") == name and not artifact.get("expired")
                  and (run_id is None or artifact.get("workflow_run", {}).get("id") == run_id)]
    if not candidates:
        raise ReleaseError(f"No unexpired artifact {name}" + (f" in run {run_id}" if run_id else "")
                           + "; run the release-packages workflow for the tag")
    return max(candidates, key=lambda artifact: artifact.get("created_at", ""))


def check_run(run_info, repository):
    if not str(run_info.get("path", "")).startswith(WORKFLOW):
        raise ReleaseError(f"Run {run_info.get('id')} is not the release-packages workflow")
    if run_info.get("conclusion") != "success":
        raise ReleaseError(f"Run {run_info.get('id')} did not succeed ({run_info.get('conclusion')})")
    if run_info.get("repository", {}).get("full_name") != repository:
        raise ReleaseError(f"Run {run_info.get('id')} belongs to another repository")


def extract_artifact(archive, destination, version):
    """Extract the artifact ZIP's flat files into a new folder; nothing else is accepted."""
    allowed = set(release_names(version)) | {MANIFEST}
    with zipfile.ZipFile(archive) as bundle:
        entries = bundle.infolist()
        names = [entry.filename for entry in entries]
        if sorted(names) != sorted(allowed) or len(set(names)) != len(names):
            raise ReleaseError(f"The artifact must hold exactly {', '.join(sorted(allowed))}; "
                               f"it holds {', '.join(sorted(names))}")
        if sum(entry.file_size for entry in entries) > MAX_ARTIFACT_BYTES:
            raise ReleaseError("The artifact is larger than a release can be")
        destination.mkdir()
        for entry in entries:
            with bundle.open(entry) as source, open(destination / entry.filename, "xb") as output:
                shutil.copyfileobj(source, output, 1024 * 1024)


def output_folder(value, tag):
    builds = (REPOSITORY / "_build").resolve()
    path = Path(value) if value else REPOSITORY / "_build" / "releases" / tag
    path = path if path.is_absolute() else Path.cwd() / path
    resolved = path.resolve()
    if not resolved.is_relative_to(builds) or resolved == builds:
        raise ReleaseError(f"The output folder must lie below {builds}: {path}")
    if os.path.lexists(resolved):
        raise ReleaseError(f"{resolved} exists; move it away first")
    return resolved


def fetch(tag, repository=DEFAULT_REPOSITORY, run_id=None, output=None, checksums=True,
          out=sys.stdout):
    version = tag_version(tag)
    revision = local_tag_revision(tag)
    remote = remote_tag_revision(repository, tag)
    if remote != revision:
        raise ReleaseError(f"Local tag {tag} is {revision}, GitHub's is {remote}")
    folder = output_folder(output, tag)
    name = artifact_name(version, revision)
    listing = gh_json("-X", "GET", f"repos/{repository}/actions/artifacts", "-f", f"name={name}",
                      "-f", "per_page=100")
    artifact = choose_artifact(listing.get("artifacts", []), name, run_id)
    run_info = gh_json(f"repos/{repository}/actions/runs/{artifact['workflow_run']['id']}")
    check_run(run_info, repository)
    folder.parent.mkdir(parents=True, exist_ok=True)
    download = folder.with_name(f".{folder.name}-artifact-{artifact['id']}.zip")
    staging = folder.with_name(f".{folder.name}-artifact-{artifact['id']}")
    for leftover in (download, staging):
        if os.path.lexists(leftover):
            raise ReleaseError(f"{leftover} is left from an earlier attempt; delete it first")
    try:
        print(f"Downloading {name} ({artifact['size_in_bytes']:,} bytes) of run {run_info['id']} "
              f"({run_info.get('html_url')})", file=out)
        with open(download, "xb") as target:
            run(["gh", "api", f"repos/{repository}/actions/artifacts/{artifact['id']}/zip"],
                stdout=target)
        expected = str(artifact.get("digest") or "")
        if expected.startswith("sha256:") and digest(download) != expected[len("sha256:"):]:
            raise ReleaseError("The downloaded artifact does not match GitHub's digest")
        extract_artifact(download, staging, version)
        manifest = read_manifest(staging / MANIFEST, version, revision)
        verify_against_manifest(staging, manifest)
        check_folder(staging, version, revision, allow_manifest=True)
        (staging / MANIFEST).replace(folder.with_name(f"{folder.name}.{MANIFEST}"))
        staging.replace(folder)
    finally:
        download.unlink(missing_ok=True)
        if staging.exists():
            shutil.rmtree(staging)
    files = [folder / entry["name"] for entry in manifest["files"]]
    print(f"{len(files)} release files of {tag} ({revision}) in {folder}", file=out)
    if checksums:
        run([sys.executable, "-B", str(REPOSITORY / "scripts/release-signing.py"), "checksums",
             *map(str, files)])
        lines = (folder / "SHA256SUMS").read_text(encoding="ascii").splitlines()
        if lines != [f"{entry['sha256']}  {entry['name']}" for entry in manifest["files"]]:
            raise ReleaseError("SHA256SUMS does not list the manifest's hashes")
        relative = folder.relative_to(REPOSITORY) if folder.is_relative_to(REPOSITORY) else folder
        print("Sign and verify it on this machine:", file=out)
        print(f"  python -B scripts/release-signing.py sign --version {version} "
              f"--secret-key $env:MIDNIGHT_RELEASE_KEY {relative.as_posix()}/SHA256SUMS", file=out)
        print(f"  python -B scripts/release-signing.py verify --version {version} "
              f"{relative.as_posix()}/SHA256SUMS", file=out)
    return folder


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("check-archive", help="check a packaged archive against the tested build")
    check.add_argument("--archive", type=Path, required=True)
    check.add_argument("--build", type=Path, required=True,
                       help="folder of the tested executable and helper, such as _build/release")
    make = commands.add_parser("manifest", help="check the release folder and write its manifest")
    make.add_argument("--folder", type=Path, required=True)
    make.add_argument("--version", required=True)
    make.add_argument("--revision", required=True)
    make.add_argument("--tag")
    make.add_argument("--run", help="the workflow run's URL")
    get = commands.add_parser("fetch", help="download and check a release tag's packages")
    get.add_argument("--tag", required=True, help="the pushed release tag, such as v0.8.2")
    get.add_argument("--repository", default=DEFAULT_REPOSITORY)
    get.add_argument("--run-id", type=int, help="take the artifact of this workflow run")
    get.add_argument("--output", type=Path, help="default: _build/releases/<tag>")
    get.add_argument("--no-checksums", action="store_true", help="do not write SHA256SUMS")
    args = parser.parse_args(argv)
    try:
        if args.command == "check-archive":
            print(json.dumps(check_archive(args.archive, args.build)))
        elif args.command == "manifest":
            manifest = write_manifest(args.folder, args.version, args.revision, args.tag, args.run)
            for entry in manifest["files"]:
                print(f"{entry['sha256']}  {entry['name']}")
        else:
            fetch(args.tag, args.repository, args.run_id, args.output, not args.no_checksums)
    except (ReleaseError, OSError, ValueError, zipfile.BadZipFile, tarfile.TarError) as error:
        print(f"release-build-artifact: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
