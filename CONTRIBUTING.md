# Contributing to tutti-export

## What belongs here

The crate turns rendered float audio into the exact samples of a file. The caller has the loop:
there is no graph, clock, job, progress, cancellation or thread here. Nothing names a path: output
goes to a buffer or to a `Write + Seek`.

An algorithm belongs in [tutti-dsp](https://github.com/tutti-audio/tutti-dsp), a file format in
[tutti-audio-formats](https://github.com/tutti-audio/tutti-audio-formats), and what they need of
a sample or a channel map in [tutti-buffers](https://github.com/tutti-audio/tutti-buffers).
Resampling uses [`rubato`](https://crates.io/crates/rubato) directly.

The four guarantees under "What you can rely on" in the README and the crate documentation are
the design. A change keeps them, and a test of each goes with it.

## Checks

```bash
cargo fmt --all --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features --locked
cargo check --target wasm32-unknown-unknown --locked
cargo deny check
```

`cargo test` compiles and runs the README's Rust example and every example of the documentation.

## Tests

A test pins one of the four guarantees, a figure of a specification, or what an independent
implementation computes. It never pins a digest of this repository's own output, and it must be
able to fail.

## Dependencies

The sibling tutti-audio repositories are git dependencies, pinned by revision. `tutti-units` and
`tutti-buffers` are the revisions that `tutti-dsp` pins, or their types do not unify.

The README's `[dependencies]` block names the revisions of tutti-buffers and tutti-units. Move them
together with the ones in `Cargo.toml`. That block is not checked by any test.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.
