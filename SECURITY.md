# Security Policy

## Supported Versions

Only the latest version gets security fixes. Fixes are not backported, so update to the latest version to get them.

## Reporting a Vulnerability

Do not report security issues through public issues, pull requests or discussions.

Report them privately through GitHub, using [Report a vulnerability](https://github.com/mskvarc/pct/security/advisories/new).

The crate reads untrusted input. Memory unsafety is a vulnerability, and so is any input that makes a function panic, loop without end or allocate without bound. An encoder that doesn't escape a character it has to escape, such as a line break in a header value, is one too.

Include the crate version, the enabled Cargo features, the target and any `RUSTFLAGS` (the SIMD kernels differ by CPU), a description of the issue and its impact, and steps or a minimal code sample that reproduce it.

Once a fix is published to crates.io, the advisory is made public and a [RustSec](https://rustsec.org) advisory is filed.
