# Third-party notices and package inventory

Direct third-party Cargo dependency: **libc 0.2.191**, with only the `std`
feature. It has no enabled transitive Cargo dependencies. The exact cached source
Cargo manifest, `LICENSE-MIT` and feature definitions were inspected. MIT is the
selected branch of `MIT OR Apache-2.0`; it permits development, application use
and distribution without mandatory fees, subscriptions or royalties. Preserve
the following full copyright/license notice with distributed copies.

`midnight-filesystem-plugin-api` and `midnight-filesystem-plugin-sdk` 0.2.0 are
project-owned. No private application dependency is present. This
inventory does not assign or change the project's own license.

Darwin/libSystem is an operating-system prerequisite, not bundled by this plugin;
its platform terms are not replaced by the Rust binding license. Apple manuals
and headers were consulted as API references; no Apple implementation code or
third-party binary is vendored here.

## libc — The Rust Project Developers

Copyright (c) The Rust Project Developers

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.

## zeroize 1.9.1 — The RustCrypto Project Developers

The public filesystem plugin API selects the alloc feature to clear sign-in
buffers. MIT is selected from Apache-2.0 OR MIT.

Copyright (c) 2018-2026 The RustCrypto Project Developers

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
