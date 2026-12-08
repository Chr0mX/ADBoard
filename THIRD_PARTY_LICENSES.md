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

## Other Rust dependencies

Every other crate in the dependency tree of `adboard-agent` is under a permissive licence (MIT, Apache-2.0,
BSD-2/3-Clause, ISC, Zlib, Unlicense, CDLA-Permissive-2.0 or a dual licence that includes one of these). The list
is produced with `cargo metadata`; see docs/ios2.md, "Licensing". `r-efi` is offered under
"MIT OR Apache-2.0 OR LGPL-2.1-or-later" and is used under MIT.
