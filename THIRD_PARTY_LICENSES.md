# Third-party licences

ADBoard is MIT-licensed. The native iPhone backend (`crates/adboard-agent/src/ios/native`, docs/ios2.md) uses
the following library for Apple's device protocols. Its set-up sequence in `ios/native/session.rs` also follows
its `screencapture` and `hid` example tools.

## idevice 0.1.68

Copyright (c) Jackson Coxson, https://github.com/jkcoxson/idevice (MIT)

Copyright 2026 Jackson Coxson

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the “Software”), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Passkeys: webauthn-rs 0.6 (MPL-2.0)

Passkey (WebAuthn) sign-in uses `webauthn-rs` and the crates it is made of: `webauthn-rs`, `webauthn-rs-core`, `webauthn-rs-proto`,
`webauthn-attestation-ca` and `crypto-glue` (version 0.6.3 / 0.2.3), https://github.com/kanidm/webauthn-rs, licensed under the
**Mozilla Public License 2.0**. ADBoard uses them unmodified, as ordinary dependencies from crates.io, and does not copy their source
into this repository. MPL-2.0 is a file-level licence: it asks that changes to *those files* stay under the MPL; it does not apply
to ADBoard's own MIT-licensed files. The licence text is at https://www.mozilla.org/MPL/2.0/ and ships inside each crate; the source
of the exact versions used is at https://crates.io/crates/webauthn-rs/0.6.3 (and the sibling crates). The packaged Windows build
statically links these crates, so this notice and the MPL link travel with it.

The password hash is `argon2` 0.5 (RustCrypto, MIT OR Apache-2.0).

## Other Rust dependencies

Every other crate in the dependency tree of `adboard-agent` (about 410 crates for all platforms, checked with `cargo metadata`) is
under a permissive licence (MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unlicense, CDLA-Permissive-2.0 or a dual licence that
includes one of these). The only exceptions are the five MPL-2.0 crates above. See docs/ios2.md, "Licensing", for the earlier audit.
`r-efi` is offered under "MIT OR Apache-2.0 OR LGPL-2.1-or-later" and is used under MIT.
