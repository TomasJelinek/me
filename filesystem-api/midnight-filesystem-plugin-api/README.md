# Native filesystem API

Public C ABI model and bounded binary codec for independent
filesystem plugins. Crate version 0.2.0 exposes ABI **1.5**; the FSBR payload format
remains version 1, with unchanged entry symbol and C descriptor layout. It covers
Browse/Read, optional volume and activation services, network sign-in and prepared Rename.

See [the protocol](../native-plugin-protocol.md), [C header](../include/midnight_filesystem.h),
[ABI definitions](src/abi.rs), [request/response model](src/model.rs) and
[Rename types](src/rename.rs). The encoder/decoder define field order; Rust
layouts, strings and allocations never cross the C boundary.

`abi::Api::validate` checks a loaded descriptor: capacity, header, nonempty
bounded ID/version, required callbacks and capabilities. A header of another ABI major
or service kind is INCOMPATIBLE before its sizes are checked (a short one was INVALID
before); a short size is then INVALID, and a newer minimum host minor or a nonzero
reserved field INCOMPATIBLE, as in the viewer API. Unknown capability bits
are INCOMPATIBLE, as is an extension advertised by a descriptor whose ABI minor is
below the minor that defines it (1 for VolumeDetails; 2 for Activate, Refresh and
ResolveText; 3 for PreparedRename; 5 for SignIn). Those extensions need their
defining host minor. VolumeDetails may keep 0 because older hosts reject its
manifest capability before loading. Minor 4 defines storage kind 4,
`StorageKind::Local`, without a capability bit: a provider that may report it
requires host minor 4 (`abi::LOCAL_STORAGE_HOST_MINOR`) in its descriptor and
manifest, because an older host rejects the value.

## Optional network sign-in

`CAP_SIGN_IN = 2048` and request `SignIn` (24) allow one explicit authenticated
activation of an issued node. A provider must require host minor 5. Owned
credentials are wiped on drop with pinned `zeroize` 1.9.1 (`alloc` only,
Apache-2.0 or MIT). The host must wipe the encoded credential frame after the
call. See the [sign-in protocol](../native-plugin-protocol.md#optional-network-sign-in-abi-minor-5).

## Optional prepared Rename

`CAP_PREPARED_RENAME = 1024` requires descriptor ABI minor and
`minimum_host_minor` of at least 3. Upgrading the crate does not advertise this
capability or authorize a host to send Rename requests to an unsupported provider.
Older descriptors without the capability retain their existing compatibility.
`Header::v1` defaults to minimum host minor 0; handwritten descriptors must raise
it when enabling Rename. The SDK export helper sets it from the capability.

The extension exposes:

- `PrepareRename` (20): select an issued mount/node and return a retained prepared
  handle, source snapshot and parent identity before confirmation.
- `Rename` (21): use that handle, a nonzero attempt, exact raw basename and
  `NoReplace` or conflict-token-bound `RecoverableCurrentEntry` policy.
- `GetRenameState` (22): query the known prepared handle after a lost response
  while the instance remains usable;
  an unsuccessful transport call does not prove an effectful Rename was undone.
- `CloseRename` (23): dispose retained resources without a namespace mutation.

Identity is captured during explicit preparation, **not at listing time**. Browse
node IDs, read handles, revisions, captions and paths alone grant no mutation
authority. Existing observed names are lossless; proposed destination names have
their own namespace validation. Recovery locators are observations, not later
write authority.

The API validates structural fields and bounds: 64 KiB names, 256-byte identities,
1–4096-byte revisions, at most four recovery records and 256 KiB aggregate recovery
locator bytes. Native binding checks, attempt/replay state, publication ownership
and cancellation behavior require an implementation; the codec does not supply
them. The [SDK](../midnight-filesystem-plugin-sdk/README.md) provides a bounded
native-author helper. See the [complete prepared Rename contract](../native-plugin-protocol.md#optional-prepared-rename-abi-minor-3)
for receipt states, limits and lifecycle rules.

The independent native Windows and Linux packages implement prepared Rename and
require host minor 4. The archive worker protocol (`midnight-filesystem-api`) and the
viewer plugin ABI are separate contracts.

## Development

From the repository root:

```sh
cargo test --locked --offline --manifest-path filesystem-api/Cargo.toml --workspace --target-dir _build/filesystem-api
```

Keep build/test output under `_build/`. Independent plugins depend only on the
public API/SDK and their own dependencies; application engine/platform crates
remain private.
