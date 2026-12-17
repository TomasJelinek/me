# Immutable public API/SDK release inputs

`0.1.0/` preserves the exact previously released API and SDK archives, registry
records, C header and provenance receipt. `0.2.0/` preserves the released SDK 0.2.0
archive, registry record and receipt. `0.2.1/` preserves the released SDK 0.2.1 and
the unchanged API 0.2.0 it shipped with (API 0.2.0 was packaged from current sources
until API 0.2.1), with their registry records and receipt. `0.2.2/` preserves the
released SDK 0.2.2, with its registry record and receipt; API 0.2.1, which it shipped
with, is still packaged from current sources. `0.2.3/` preserves the previous SDK
build from main, including its registry entry and receipt. Preservation records
its checksum and makes no claim of publication. The current sources are API 0.2.1
and SDK 0.2.4. The independent Basic, Markdown and Source viewers, the viewer
conformance project and the tiny-viewer example pin SDK `=0.2.4`. Third-party
plugins may pin any released version. Sparse CI plugin
jobs receive the resulting bundle without application or unpublished public API sources.

The original 0.1.0 release records identify commit
`a93557d4fc650c6dd8d83ad4ddd66003841a3e5a`; the SDK 0.2.0 record was packaged at
`224c59de044b2e63dcac43f5245c4c84c4b748b7`, whose SDK sources equal the first 0.2.0 sources
(the archive matches the original pin). The 0.2.1 records were packaged
at `06e817219cd8a7f69f5c057ccb90312017605b3f`, the commit that released SDK 0.2.1; its
API sources equal the first API 0.2.0 sources, and both archives reproduce the
checksums the plugin lockfiles pinned. The SDK 0.2.2 record was packaged at
`a2bb662718a45dfdafe65fb1203bf29b35839833`, whose SDK sources equal those of
`642503ceb608bf0d45c3a023c8d8edefa86e39b6`, the commit that released SDK 0.2.2; its
archive reproduces the checksum the plugins pinned then. The SDK 0.2.3 record was
packaged from `16cc748d0f5ca3f7db7391fbce8d0b9f8e111781`. The packager checks
the frozen SHA-256 identities in
each set of inputs before seeding a fresh output. Archives and old index/header bytes
are copied verbatim. They are never reconstructed from current sources, repacked,
downloaded from an assumed external service, or overwritten under the same version.

API 0.1.0 archive: `f264a39c3ee43af518926887a7ef9e4a3751c093f21e924ca0e7f1e3d8009711`.
SDK 0.1.0 archive: `3cbd8b9bd227807c58ee3467a895e93ee0c59eb88064a8fc694f859233c8220a`.
Header: `def35c854f09ed1304ecb0ebe7c170e1135ff56bf60cac6e61641a0844625a01`.
SDK 0.2.0 archive: `028b4c02ac88000aab0d4143f01b71caebfcfd3d4e06c4d7f8f75bfbf4f4290e`.
API 0.2.0 archive: `2cf88dfe768501bcc4579d27284fe1eeb437a58ad0a786dae2cdaab27208c252`.
SDK 0.2.1 archive: `6a8bc05c2b75783ec5f304393e60fc730b45ccf4399ca41012365be75e873dc3`.
SDK 0.2.2 archive: `dacddabdd712600b6a1eedeecc17eb9df0ef29d2c33581f880e99bbb2e748b9e`.
SDK 0.2.3 archive: `2bc8e621b14d9ad43b342bb7753468383216c1580e47bc5b930f88e1e8e87e15`.

Fresh bundles contain every preserved release and the current registry versions. Their top-level
`include/midnight_plugin_v1.h` remains the current generated header; the immutable
old header is also retained under `include/0.1.0/`. `artifacts.json` includes old
provenance with `preserved=true` and newly packaged current-source records.

The current canonical package function removes only repository VCS provenance
from Cargo archive contents, normalizes archive metadata and retains source bytes.
Actual VCS provenance stays in the distribution receipt. Independent Git commits
therefore do not invalidate a plugin's locked release checksum. Same-version
metadata/checksum/content conflicts fail rather than changing existing releases.

No project's or dependency's license is changed by preserving these artifacts.
