# tutti-export

[![CI](https://github.com/tutti-audio/tutti-export/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-export/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

Export of rendered audio to WAV, AIFF, FLAC, Ogg Vorbis and MP3 files.

## Crates

| Crate | Description |
|---|---|
| [`tutti-export`](crates/tutti-export) | Channel conversion, resampling, trimming, dither and encoding. |

## Design

The audio is pushed in blocks, like bytes into a `std::io::Write`. It can come from an audio graph, a decoder or a buffer, because the crate knows none of them. It guarantees that:

1. Splitting the audio into different blocks does not change the result.
2. The first frame of the result is at the time of the first frame of the audio, and the length is exact. No delay of a filter remains.
3. Adjacent ranges of the same audio join without a gap or a difference, except for the errors of a lossy format and the effect of the optional limiter.
4. Audio that cannot be converted or stored as asked returns an error, and is never changed silently. The conversion of channels leaves out only what its documentation names, such as the low-frequency channel in stereo.

The crate starts no threads and does not open files. The sample, channel map and buffer types are from [tutti-buffers](https://github.com/tutti-audio/tutti-buffers), the algorithms from [tutti-dsp](https://github.com/tutti-audio/tutti-dsp) and [`rubato`](https://crates.io/crates/rubato), and the encoders from [tutti-audio-formats](https://github.com/tutti-audio/tutti-audio-formats).

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
