#!/usr/bin/env python3
"""Install the Linux packages in throwaway containers and run the installed application.

Each package is tested in a new container of its distribution image (docker or podman),
never on the host: the .deb with apt, the .rpm with dnf, the AppImage extracted and run
on a distribution with the declared runtime packages. Inside, the installation is checked
(root-owned folders that no group or other user can write, the command link, desktop
entry, icon, metadata, marker, every ELF file's libraries), `midnight-explorer
--smoke-test` runs as an ordinary user, and the package is removed again.
See docs/release-build.md, "Linux packages".
"""

import argparse
import importlib.util
import shlex
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("package_linux", ROOT / "scripts/package-linux.py")
package_linux = importlib.util.module_from_spec(spec)
spec.loader.exec_module(package_linux)

APP_ID = package_linux.APP_ID
PREFIX = package_linux.PREFIX

# The checks of an installed .deb or .rpm, in POSIX sh; `$run` runs a command as `tester`.
INSTALLED_CHECKS = f"""
p={PREFIX}
test "$(stat -c '%U:%G %a' "$p")" = "root:root 755" || {{ echo "FAIL: $p is $(stat -c '%U:%G %a' "$p")"; exit 1; }}
bad=$(find "$p" \\( ! -user root -o ! -group root -o -perm /022 -o -type l \\) -print | head -n 5)
test -z "$bad" || {{ echo "FAIL: not root-only or a link: $bad"; exit 1; }}
test "$(readlink /usr/bin/midnight-explorer)" = "$p/midnight-explorer" || {{ echo "FAIL: /usr/bin link"; exit 1; }}
for file in /usr/share/applications/{APP_ID}.desktop /usr/share/icons/hicolor/256x256/apps/{APP_ID}.png \\
    /usr/share/metainfo/{APP_ID}.metainfo.xml "$p/package-manager.json" "$p/LICENSE" \\
    "$p/THIRD-PARTY.json" "$p/THIRD-PARTY.txt" "$p/licenses.zip"; do
    test -f "$file" || {{ echo "FAIL: missing $file"; exit 1; }}
done
test -x "$p/midnight-elevated-listing" || {{ echo "FAIL: no authorization helper"; exit 1; }}
test ! -e "$p/BUILD-INFO.json" || {{ echo "FAIL: BUILD-INFO.json in the installation"; exit 1; }}
# A library without a run path (the bundled FFmpeg) is found beside the worker that loads it.
missing=$(find "$p" -type f \\( -perm -u+x -o -name '*.so' -o -name '*.so.*' \\) -exec sh -c \\
    'LD_LIBRARY_PATH="${{1%/*}}" ldd "$1" 2>/dev/null | grep "not found" | sed "s|^|$1:|"' _ {{}} \\;)
test -z "$missing" || {{ echo "FAIL: missing libraries"; echo "$missing"; exit 1; }}
echo "installation checks: ok ($(find "$p" -type f | wc -l) files)"
"""

SMOKE = """
useradd -m tester
$run sh -c 'cd && midnight-explorer --smoke-test' > /tmp/smoke.txt 2>&1 || { cat /tmp/smoke.txt; echo "FAIL: smoke test"; exit 1; }
cat /tmp/smoke.txt
grep -q '^volumes: ' /tmp/smoke.txt && grep -q '^Left: ' /tmp/smoke.txt && grep -q '^installation: ' /tmp/smoke.txt
"""

REMOVED = f"""
test ! -e {PREFIX} && test ! -e /usr/bin/midnight-explorer && test ! -e /usr/share/applications/{APP_ID}.desktop \\
    || {{ echo "FAIL: files left after removal"; exit 1; }}
echo "removal: ok"
"""


def deb_script(name):
    return "\n".join([
        "set -eu", "export DEBIAN_FRONTEND=noninteractive", "run='runuser -u tester --'",
        "apt-get update -qq",
        f"apt-get install -y -qq --no-install-recommends /packages/{shlex.quote(name)} >/tmp/apt.log 2>&1"
        " || { cat /tmp/apt.log; exit 1; }",
        "dpkg -s midnight-explorer | grep -E '^(Version|Depends):'",
        # The one documentation file that minimized images keep.
        "test -f /usr/share/doc/midnight-explorer/copyright",
        INSTALLED_CHECKS, SMOKE,
        "apt-get remove -y -qq midnight-explorer >/dev/null 2>&1", REMOVED,
    ])


def rpm_script(name):
    return "\n".join([
        "set -eu", "run='runuser -u tester --'",
        # util-linux for runuser only; the package must bring everything else.
        f"dnf -y -q install /packages/{shlex.quote(name)} util-linux >/tmp/dnf.log 2>&1"
        " || { cat /tmp/dnf.log; exit 1; }",
        "rpm -q midnight-explorer", "rpm -V midnight-explorer && echo 'rpm -V: ok'",
        INSTALLED_CHECKS, SMOKE,
        "dnf -y -q remove midnight-explorer >/dev/null 2>&1", REMOVED,
    ])


def appimage_script(name, packages):
    image = f"/home/tester/{name}"
    return "\n".join([
        "set -eu", "export DEBIAN_FRONTEND=noninteractive", "run='runuser -u tester --'",
        "apt-get update -qq",
        f"apt-get install -y -qq --no-install-recommends {packages} >/tmp/apt.log 2>&1"
        " || { cat /tmp/apt.log; exit 1; }",
        "useradd -m tester",
        f"install -o tester -m 755 /packages/{shlex.quote(name)} {shlex.quote(image)}",
        # The layout, extracted by the AppImage runtime itself.
        f"$run sh -c 'cd /tmp && {shlex.quote(image)} --appimage-extract >/dev/null'",
        "r=/tmp/squashfs-root",
        "test -L $r/AppRun && test \"$(readlink $r/AppRun)\" = opt/midnight-explorer/midnight-explorer",
        "test -x $r/opt/midnight-explorer/midnight-explorer",
        "test ! -e $r/opt/midnight-explorer/midnight-elevated-listing",
        "grep -q '\"manager\": \"appimage\"' $r/opt/midnight-explorer/package-manager.json",
        f"test -f $r/{APP_ID}.desktop && test -f $r/usr/share/doc/appimage-runtime/libfuse-LGPL2.txt",
        "echo 'AppImage layout: ok'",
        # No FUSE in a container: the runtime extracts the image and runs it.
        f"$run sh -c 'cd && {shlex.quote(image)} --appimage-extract-and-run --smoke-test' > /tmp/smoke.txt 2>&1"
        " || { cat /tmp/smoke.txt; echo 'FAIL: smoke test'; exit 1; }",
        "cat /tmp/smoke.txt",
        "grep -q '^volumes: ' /tmp/smoke.txt && grep -q '^Left: ' /tmp/smoke.txt",
    ])


def run(engine, image, folder, script):
    command = [engine, "run", "--rm", "-v", f"{folder}:/packages:ro", image, "sh", "-c", script]
    print(f"== {image}", flush=True)
    return subprocess.run(command).returncode


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--deb", type=Path)
    parser.add_argument("--deb-image", default="ubuntu:24.04")
    parser.add_argument("--rpm", type=Path)
    parser.add_argument("--rpm-image", default="fedora:44")
    parser.add_argument("--appimage", type=Path)
    parser.add_argument("--appimage-image", default="ubuntu:24.04")
    parser.add_argument("--engine", default="docker", help="docker or podman")
    args = parser.parse_args(argv)
    if not shutil.which(args.engine):
        parser.error(f"{args.engine} is not installed")
    packages = " ".join(package.split(" | ")[0] for package in package_linux.DEB_DEPENDS)
    tests = []
    if args.deb:
        tests.append(("deb", args.deb, args.deb_image, deb_script(args.deb.name)))
    if args.rpm:
        tests.append(("rpm", args.rpm, args.rpm_image, rpm_script(args.rpm.name)))
    if args.appimage:
        tests.append(("appimage", args.appimage, args.appimage_image,
                      appimage_script(args.appimage.name, packages)))
    if not tests:
        parser.error("name at least one of --deb, --rpm and --appimage")
    failed = []
    for kind, package, image, script in tests:
        package = package.resolve(strict=True)
        if run(args.engine, image, package.parent, script) != 0:
            failed.append(f"{kind} on {image}")
    print("FAILED: " + ", ".join(failed) if failed else "all package tests passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
