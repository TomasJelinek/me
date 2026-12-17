#!/usr/bin/env python3
"""Validate the pinned Linux SDK and preserve complete package provenance/notices."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tomllib

PROJECT = Path(__file__).resolve().parents[1]
PIN = PROJECT / 'scripts/cef-linux-pinned.json'
NOTICE = re.compile(r'^(LICENSE|LICENCE|COPYING|COPYRIGHT|NOTICE)([._-]|$)', re.I)


def digest(path):
    with path.open('rb') as source:
        return hashlib.file_digest(source, 'sha256').hexdigest()


def is_link(metadata):
    """A symbolic link or a Windows reparse point such as a junction."""
    return stat.S_ISLNK(metadata.st_mode) or bool(
        getattr(metadata, 'st_file_attributes', 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)


def notice_files(root):
    """License and notice files below a dependency root, found and read without links.

    Only the root is resolved, so links above it (a linked CARGO_HOME, /home -> /var/home)
    and a root that is itself a link are accepted. A link or reparse point below it is
    refused, never followed, so no notice can carry content from outside the package.
    """
    base = Path(root).resolve(strict=True)
    pending, notices = [base], {}
    while pending:
        directory = pending.pop()
        with os.scandir(directory) as entries:
            for entry in entries:
                path = Path(entry.path)
                metadata = path.lstat()
                if is_link(metadata):
                    raise ValueError('Dependency notices must not traverse links: '
                                     + str(Path(root) / path.relative_to(base)))
                if stat.S_ISDIR(metadata.st_mode):
                    pending.append(path)
                elif stat.S_ISREG(metadata.st_mode) and NOTICE.match(entry.name):
                    with path.open('rb') as stream:
                        opened = os.fstat(stream.fileno())
                        if (metadata.st_dev, metadata.st_ino) != (opened.st_dev, opened.st_ino):
                            raise ValueError(f'Dependency notice changed while it was opened: {path}')
                        notices[path.relative_to(base)] = stream.read()
    return dict(sorted(notices.items()))


def validate_sdk(sdk, pin):
    metadata = json.loads((sdk / 'archive.json').read_text())
    if metadata != {'type': 'minimal', 'name': pin['archive'], 'sha1': pin['sha1']}:
        raise ValueError('CEF archive.json does not identify the pinned Linux minimal archive')
    for relative, expected in pin['files'].items():
        path = sdk / relative
        if path.is_symlink() or not path.is_file():
            raise ValueError(f'CEF SDK missing regular file: {relative}')
        if digest(path) != expected:
            raise ValueError(f'CEF SDK SHA-256 mismatch: {relative}')
    allowed = set(pin['files'])
    for relative in pin['files']:
        allowed.update(parent.as_posix() for parent in Path(relative).parents
                       if parent.as_posix() != '.')
    for path in sdk.rglob('*'):
        relative = path.relative_to(sdk).as_posix()
        if path.is_symlink() or relative not in allowed:
            raise ValueError(f'unexpected SDK entry: {relative}')


def linux_manifest():
    """The project manifest (identity, name, extensions) with the Linux entry point."""
    manifest = json.loads((PROJECT / 'web-viewer.json').read_text(encoding='utf-8'))
    version = tomllib.loads((PROJECT / 'Cargo.toml').read_text())['package']['version']
    if manifest.get('version') != version:
        raise ValueError('web-viewer.json version differs from Cargo.toml')
    return dict(manifest, target='x86_64-unknown-linux-gnu', executable='midnight-viewer-html')


def validate_native(manifest):
    for entry in manifest['files']:
        name = Path(entry['path'])
        if name.is_absolute() or '..' in name.parts or not name.parts:
            raise ValueError('unsafe native runtime destination')
        if digest(Path(entry['source'])) != entry['sha256']:
            raise ValueError(f'native runtime SHA-256 mismatch: {name}')


def packaged_name(name):
    """Markdown names in a package are lowercase, with '-' for '_' (THIRD_PARTY.md is
    third-party.md); other names are kept."""
    return name.lower().replace('_', '-') if name.lower().endswith('.md') else name


def package(sdk, destination, launcher, metadata, pin, native, profile='debug'):
    # A fresh package prevents stale files from surviving a previous runtime version.
    destination.mkdir()
    shutil.copy2(launcher, destination / 'midnight-viewer-html')
    for relative in pin['files']:
        if '/' not in relative and relative != 'CMakeLists.txt':
            output = destination / relative
            shutil.copy2(sdk / relative, output)
            if profile == 'release' and relative in (
                    'chrome-sandbox', 'libcef.so', 'libvk_swiftshader.so', 'libvulkan.so.1'):
                # The pinned minimal SDK contains DWARF in these four ELF files.
                # Preserve loadable sections and dynamic exports. Hash the staged result below.
                subprocess.run(['strip', '--strip-unneeded', '--', output], check=True)
    (destination / 'locales').mkdir()
    shutil.copy2(sdk / 'locales/en-US.pak', destination / 'locales/en-US.pak')
    # LICENSE is the provider's own licence (GPL-3.0-or-later); CEF's LICENSE.txt covers only CEF.
    for name in ['LICENSE', 'README.md', 'THIRD_PARTY.md']:
        shutil.copy2(PROJECT / name, destination / packaged_name(name))
    if native:
        for entry in native['files']:
            output = destination / entry['path']
            if output.exists():
                raise ValueError(f'native runtime would replace package file: {entry["path"]}')
            output.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(entry['source'], output)
        public = dict(native)
        public['files'] = [{k: v for k, v in entry.items() if k != 'source'}
                           for entry in native['files']]
        (destination / 'native-dependencies.json').write_text(
            json.dumps(public, indent=2, sort_keys=True) + '\n')
    graph = json.loads(metadata.read_text())
    resolved = {node['id'] for node in graph['resolve']['nodes']}
    omissions = {
        'cef': 'cef-rs-9aa78c450489eddb828eb982eaee6c104a89d348',
        'cef-dll-sys': 'cef-rs-9aa78c450489eddb828eb982eaee6c104a89d348',
        'download-cef': 'cef-rs-9aa78c450489eddb828eb982eaee6c104a89d348',
        'objc2': 'objc2-d7d2fa23ceaa5e6096c923b081040e5d81b3b9df',
        'objc2-encode': 'objc2-d7d2fa23ceaa5e6096c923b081040e5d81b3b9df',
    }
    for dependency in graph['packages']:
        if dependency['id'] not in resolved or dependency['name'].startswith('midnight-'):
            continue
        source = Path(dependency['manifest_path']).parent
        if dependency['name'] in omissions:
            source = PROJECT / 'notices' / omissions[dependency['name']]
        notices = notice_files(source)
        if not dependency['license'] or not notices:
            raise ValueError(f'Missing pinned license: {dependency["name"]}')
        for relative, content in notices.items():
            output = destination / 'notices' / (
                dependency['name'] + '-' + dependency['version']) / relative
            output = output.with_name(packaged_name(output.name))
            if output.exists():
                raise ValueError(f'Two notices share the packaged name {output}')
            output.parent.mkdir(parents=True, exist_ok=True)
            output.write_bytes(content)
    shutil.copy2(metadata, destination / 'dependency-metadata.json')
    (destination / 'web-viewer.json').write_text(json.dumps(linux_manifest()) + '\n')
    files = [{'path': p.relative_to(destination).as_posix(), 'bytes': p.stat().st_size,
              'sha256': digest(p)} for p in sorted(destination.rglob('*')) if p.is_file()]
    (destination / 'runtime-files.json').write_text(json.dumps({
        'cef': pin['cef'], 'archive_sha256': pin['archive_sha256'], 'files': files},
        indent=2, sort_keys=True) + '\n')


if __name__ == '__main__':
    try:
        if 'FLATPAK' in os.environ or 'NIX_CEF_BINARY' in os.environ:
            raise ValueError('CEF environment overrides bypass the verified SDK')
        pin = json.loads(PIN.read_text())
        sdk = Path(sys.argv[2]).resolve(strict=True)
        validate_sdk(sdk, pin)
        native_path = os.environ.get('MIDNIGHT_HTML_NATIVE_MANIFEST')
        native = json.loads(Path(native_path).read_text()) if native_path else None
        if native:
            validate_native(native)
        if sys.argv[1] == 'package':
            profile = sys.argv[6] if len(sys.argv) > 6 else 'debug'
            if profile not in ('debug', 'release'):
                raise ValueError('expected debug or release profile')
            package(sdk, Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]), pin, native, profile)
        elif sys.argv[1] == 'validate':
            # Cargo executes cef-dll-sys in its own crate directory, not this helper's cwd.
            sys.stdout.buffer.write(str(sdk).encode('utf-8') + b'\0')
        else:
            raise ValueError('expected validate or package')
    except (OSError, ValueError, KeyError, IndexError) as error:
        sys.exit(f'Linux CEF package rejected: {error}')
