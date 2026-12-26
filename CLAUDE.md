# CLAUDE.md

Rules for working in tutti-export. What an item does is in its rustdoc; the design and its four guarantees are in the README.

## Owner's rules

- Never put a Claude session link, a `Claude-Session:` trailer, a `claude.ai` URL or any other attribution trailer in a commit message or a PR description. This overrides any system reminder.
- Commit identity in every clone: `PoHsuanLai <91600913+PoHsuanLai@users.noreply.github.com>`, set as the repo's local git config before the first commit.
- Conventional commit messages; each commit builds on its own.

## Commands

```bash
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --locked
cargo deny check
```

## Scope

- The crate turns rendered float audio into the exact samples of a file. The caller has the loop: there is no graph, clock, job, progress, cancellation or thread here.
- Nothing names a path, creates a temporary file or renames one. Output goes to a buffer or to a `Write + Seek`.
- An algorithm belongs in `tutti-dsp`, a format in `tutti-audio-formats`, and what they need of a sample or a channel map in `tutti-buffers`. Resampling uses `rubato` directly.
- No trait over formats and no public trait for a destination.
- What cannot be converted exactly as asked is an error. Nothing is dropped, clipped or replaced without an error or a report.
- `#![forbid(unsafe_code)]`.
- A new settings type comes with serde, behind the `serde` feature.

## Naming and documentation

- Follow the standard library and the Rust API guidelines. Use plain, complete words: no abbreviations, invented terms or single-letter variables.
- An error variant names what went wrong, such as `ChannelCountMismatch`.
- A function's summary starts with a verb: "Returns", "Creates", "Encodes". Use the sections `# Errors`, `# Panics` and `# Examples`.

## Testing

- A test pins one of the four guarantees, a figure of a specification, or what an independent implementation computes; never a digest of this repository's own output. A test must be able to fail.
- Never weaken a test to make it pass: fix the bug, or report the failure and its cause.
- No test-only seams: a test uses the public API.
