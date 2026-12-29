# Contributing to pct

Thank you for helping improve `pct`. This guide explains how to report a problem, set up the project, and get a change merged.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md). To report a security issue, follow the [security policy](SECURITY.md) and do not open a public issue.

## Project Principles

Every review comes back to these, so read them before you write code.

- The crate implements published standards, chiefly RFC 3986, RFC 3987, RFC 8141, the WHATWG URL Standard, RFC 8187, RFC 2231 and RFC 9651. A change to how text is encoded, decoded, validated, normalized or compared cites the section that justifies it.
- Every public item is a SemVer commitment.
- No input makes any function panic, and the crate has no global state. `unsafe_code` is denied, and `unsafe` appears only in the vector code, where output goes to memory that is not initialised yet, in the pointer casts between `str` and `Pct`, and where bytes that are known to be UTF-8 become text without a check, each time under a narrow `#[expect(unsafe_code, reason = "...")]` and with a `// SAFETY:` comment saying why the block is sound. A function that is sound only when its caller has checked something is an `unsafe fn` with a `# Safety` section, or takes a type that carries the proof.
- The crate is `no_std`, and without `alloc` it still validates, encodes and decodes into caller buffers.
- Every SIMD kernel has a portable equivalent, which `--cfg pct_force_scalar` selects for a whole build, and is tested against it.

## Reporting a Bug

Open an issue with:

- the crate version and the Cargo features you enabled
- the target, and any `RUSTFLAGS`, since the SIMD kernels differ by CPU
- a minimal code sample that reproduces the problem
- what you expected and what happened
- if the crate disagrees with a standard, the section and the text that says so

If another library encodes or decodes text differently, check the standard first. The crate follows the standard, not other implementations.

## Proposing a Change

Open a pull request directly for a bug fix or a documentation fix.

Open an issue first for new functionality, a new public item, a new dependency or a breaking change, so the design is agreed before the code is written.

## Setting Up

The stable toolchain is pinned in `rust-toolchain.toml`, and `rustup` installs it on first use. Formatting, the docs.rs build of the docs, Miri and the fuzz targets run on the nightly that `fuzz/rust-toolchain.toml` pins, because `rustfmt.toml` uses unstable options and docs.rs builds with `--cfg docsrs`. The MSRV check needs Rust 1.89.0, the `rust-version` in `Cargo.toml`. The `no_std` check needs the `thumbv7em-none-eabi` target, and the WebAssembly tests need `wasm32-wasip1` and wasmtime. The other checks need the tools on the last line.

```sh
rustup toolchain install nightly-2026-09-25 --profile minimal --component rustfmt,clippy,miri,rust-src
rustup toolchain install 1.89.0 --profile minimal
rustup target add thumbv7em-none-eabi wasm32-wasip1
cargo install --locked taplo-cli cargo-deny cargo-machete cargo-hack cargo-semver-checks cargo-fuzz wasmtime-cli
```

A newer nightly is a change of its own: it changes the channel of `fuzz/rust-toolchain.toml` and `NIGHTLY` in every workflow that names it.

## Before You Open a Pull Request

Each check below runs in CI and must pass with no warnings. The commands use the nightly of `fuzz/rust-toolchain.toml` as `nightly-2026-09-25`.

| Check | Command |
| --- | --- |
| Format | `cargo +nightly-2026-09-25 fmt --all --check`, and again with `--manifest-path fuzz/Cargo.toml` for the fuzz workspace |
| TOML format | `taplo fmt --check` |
| Clippy | `cargo clippy --all-features --all-targets --locked -- -D warnings` |
| Clippy per build | `cargo clippy --no-default-features --lib --tests --locked -- -D warnings`, then with `--features alloc` and with `--features serde`; with `--all-features --lib --tests` under `RUSTFLAGS="--cfg pct_force_scalar"`; with `--all-features --lib` under `RUSTFLAGS="--cfg pct_fuzzing"`; and with `--all-features --lib --tests --target wasm32-wasip1` under `RUSTFLAGS="-C target-feature=+simd128"` |
| Fuzz targets | `RUSTFLAGS="--cfg pct_fuzzing" cargo +nightly-2026-09-25 clippy --manifest-path fuzz/Cargo.toml --bins --locked -- -D warnings`, under a copy of the crate's lints |
| Tests | `cargo test --all-features --locked`, once more under `RUSTFLAGS="--cfg pct_force_scalar"`; `cargo test --no-default-features --lib --locked`; and `cargo test --no-default-features --features serde --lib --locked` |
| Examples | `cargo run --all-features --locked --example NAME` for each file in `examples/` |
| WebAssembly | `CARGO_TARGET_WASM32_WASIP1_RUNNER="wasmtime run --dir /" cargo test --all-features --lib --tests --target wasm32-wasip1 --locked`, with and without `RUSTFLAGS="-C target-feature=+simd128"` |
| Miri | `MIRIFLAGS=-Zmiri-disable-isolation cargo +nightly-2026-09-25 miri test --all-features --lib --locked`, which took 43 minutes on an Apple M3 Max; CI runs it in three parts on AArch64, since `encoding_rs` needs inline assembly on x86-64 that Miri does not run |
| Miri on the kernels | the same with `--target x86_64-unknown-linux-gnu -- a_run_of_escapes texts_of_changing whole_outputs no_length_starts nothing_of_the_stack a_scan_that_copies` under `RUSTFLAGS="--cfg pct_miri_simd -C target-feature=+avx2,+popcnt"`, which runs the x86 kernels in place of the portable loops, and again with `+ssse3` and with `+sse2`; without a C compiler for the target, set `CC_x86_64_unknown_linux_gnu=clang` and `CFLAGS_x86_64_unknown_linux_gnu=--target=x86_64-unknown-linux-gnu` |
| `no_std` | `cargo build --no-default-features --target thumbv7em-none-eabi --locked`, and again with `--features alloc` |
| MSRV | `cargo +1.89.0 check --all-features --lib --locked` |
| Feature powerset | `cargo hack check --feature-powerset --no-dev-deps` |
| Rustdoc | `RUSTDOCFLAGS="-D warnings --cfg docsrs" cargo +nightly-2026-09-25 doc --all-features --no-deps --locked -Zunstable-options -Zrustdoc-scrape-examples` |
| SemVer | `cargo semver-checks check-release --all-features` |
| Licences, advisories, bans and sources | `cargo deny check` |
| Unused dependencies | `cargo machete --with-metadata` |

CI also runs the tests on i686, on big-endian s390x, on AArch64, macOS and Windows, and at `x86-64-v3`; checks that every intrinsic inlines; runs the corpus of real-world URLs and forms; and runs each fuzz target for two minutes.

The lint levels in `Cargo.toml`, `fuzz/Cargo.toml`, `clippy.toml`, `rustfmt.toml`, `.taplo.toml` and `deny.toml` are project policy. Fix the code, not the lint. Do not lower a level or add `#[allow(...)]` or `#[expect(...)]`. If you think a lint is wrong for one specific case, say why in the pull request.

## Tests

- Every module has tests, serde code included.
- Every behaviour a standard defines is tested against that standard's own examples where it gives them, with the section cited, and against the conformance suites in `tests/corpus/`, whose sources and licences [tests/corpus/sources.md](tests/corpus/sources.md) records.
- Every rejection the crate promises has a test that matches on the error kind.
- Every fast path is tested against the transcription of the specifications in `src/oracle`, and every SIMD kernel against the portable path. A property test that fails writes its case to `proptest-regressions/`, which is committed.
- The fuzz targets live in `fuzz/`, a cargo workspace of its own that builds on nightly: `RUSTFLAGS="--cfg pct_fuzzing" cargo +nightly-2026-09-25 fuzz run <target>`, for `scanners`, `strings`, `text_formats` and `parameters`. A change to a scanner, an encoder or a decoder runs the fuzz targets it reaches for a few minutes.
- The benchmarks are in `benches/speed.rs`: `cargo bench --all-features --bench speed`, and the rows of real-world URLs need `tests/corpus/fetch-urls.sh` first. A change meant to make something faster shows a benchmark before and after it.

## Dependencies

- Before writing new functionality, look for a well-maintained crate that already does it.
- Every downstream build pays for a dependency. The default build depends on `memchr` alone, and every other dependency sits behind a feature. When a dependency's default features pull in something the crate doesn't use, or `std`, set `default-features = false` and list only the features it needs.
- Declare full versions (`1.2.3`, never `1` or `1.2`) and no range operators. Keep every dependency table in alphabetical order.
- Name a feature after the standard or the crate it enables, and enable optional dependencies with `dep:`.
- A dev-dependency that only the benchmarks use goes in the `cargo-machete` ignore list in `Cargo.toml`, since `cargo machete --with-metadata` does not count the bench target.
- `Cargo.lock` and `fuzz/Cargo.lock` are committed, and CI builds with `--locked`.

## Commits

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org), written in lowercase. The types are `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `style`, `build`, `ci` and `chore`. Mark a breaking change with `!`, as in `feat(form)!: rename the serializer's suffix constructor`.

The changelog is generated from commit messages with `git-cliff`, and a commit that does not follow the format is left out of it.

## Pull Requests

- Keep a pull request to one concern.
- A change to an API updates every caller in the same pull request, and nothing is kept around for compatibility.

## Licence

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed under the [Apache License, Version 2.0](LICENSE-APACHE.md) and the [MIT licence](LICENSE-MIT.md), without any additional terms or conditions.
