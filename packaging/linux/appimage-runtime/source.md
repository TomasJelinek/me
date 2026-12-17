# AppImage runtime notices

Every Midnight Explorer AppImage begins with the unmodified AppImage type 2 runtime,
the program that mounts the image and starts the application. `scripts/package-linux.py`
downloads it and refuses any file whose SHA-256 differs from the pinned one:

| Item | Value |
| --- | --- |
| Project | AppImage type2-runtime, <https://github.com/AppImage/type2-runtime> |
| Release | `20251108`, commit `dd6cebedcbddde9c82f89b011e8e1d40b6e43868` |
| File | `runtime-x86_64`, <https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64> |
| SHA-256 | `2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d` |
| License | MIT (`type2-runtime-LICENSE`) |

The runtime is a static executable built by the project's own CI in an Alpine Linux 3.21
container (`scripts/docker/Dockerfile` and `scripts/common/install-dependencies.sh` at
that commit). It links these libraries statically; their notices are the files beside
this one, copied from the named upstream tags:

| Component | Version | License | Notice file | Source |
| --- | --- | --- | --- | --- |
| musl libc | 1.2.5 (Alpine 3.21) | MIT | `musl-COPYRIGHT` | <https://musl.libc.org/releases/musl-1.2.5.tar.gz> |
| libfuse | 3.15.0, with type2-runtime's `patches/libfuse/mount.c.diff` (`libfuse-mount.c.diff`) | LGPL-2.1-only (the library) | `libfuse-LGPL2.txt` | <https://github.com/libfuse/libfuse/releases/download/fuse-3.15.0/fuse-3.15.0.tar.xz> (SHA-256 `70589cfd5e1cff7ccd6ac91c86c01be340b227285c5e200baa284e401eea2ca0`) |
| squashfuse | 0.5.2 | BSD-2-Clause | `squashfuse-LICENSE` | <https://github.com/vasi/squashfuse/archive/0.5.2.tar.gz> (SHA-256 `db0238c5981dabbd80ee09ae15387f390091668ca060a7bc38047912491443d3`) |
| Zstandard | 1.5.6 | BSD-3-Clause (of its BSD-3-Clause OR GPL-2.0-only choice) | `zstd-LICENSE` | <https://github.com/facebook/zstd/releases/tag/v1.5.6> |
| zlib | 1.3.1 | Zlib | `zlib-LICENSE` | <https://github.com/madler/zlib/releases/tag/v1.3.1> |
| mimalloc | 2.1.7 (Alpine 3.21) | MIT | `mimalloc-LICENSE` | <https://github.com/microsoft/mimalloc/releases/tag/v2.1.7> |

The versions of squashfuse, Zstandard and zlib are the ones the runtime file itself
reports.

**Corresponding source of the LGPL library.** libfuse is under the GNU Lesser General
Public License 2.1, whose text is `libfuse-LGPL2.txt`. The complete corresponding source
of the runtime, from which the statically linked program can be rebuilt and relinked with a
modified libfuse, is the type2-runtime repository at the commit above (which holds the
build scripts and the libfuse patch), the libfuse 3.15.0 release and squashfuse 0.5.2.
`scripts/package-linux.py` downloads these three archives, checks their pinned SHA-256
values and writes them, with these notices, into
`midnight-explorer-<version>-appimage-runtime-source.tar` beside the AppImage; a release
that publishes the AppImage publishes that file from the same place.
