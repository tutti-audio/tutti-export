# tutti-export

[![CI](https://github.com/tutti-audio/tutti-export/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-export/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-export/blob/main/Cargo.toml)

Export of rendered audio to WAV, AIFF, FLAC, Ogg Vorbis and MP3 files, as part of [Tutti](https://github.com/tutti-audio), a Rust audio stack.

## Example

```rust
use std::io::Cursor;

use tutti_buffers::{ChannelMap, Planes, SignalSpec};
use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
use tutti_units::{Frame, SampleRate, Samples};

let rendered = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I24));
options
    .channels(ChannelMap::STEREO)
    .sample_rate(SampleRate::HZ_44100)
    .latency(Samples::new(64));

let file = Cursor::new(Vec::new()); // or a `std::fs::File`
let mut exporter = options.create::<_, f32>(file, rendered)?;
for _ in 0..10 {
    let block = [0.5; 512]; // the next block of the render
    exporter.write(Planes::mono(&block))?;
}
let (file, report) = exporter.finish()?;
assert_eq!(report.output_frames, Frame::new(4646));
assert_eq!(report.clipped_samples, 0);
# Ok::<(), Box<dyn std::error::Error>>(())
```

`ExportOptions::export` exports a whole buffer. `ExportOptions::range` exports only a part of the audio, and `Exporter::needed_frames` says how much must be rendered for it. `Tail` finds where the sound ends that remains after a song, such as that of a reverb.

For other encoders, `ProcessorOptions` and `Processor` do the conversion without a file.

## Design

The audio is pushed in blocks, like bytes into a `std::io::Write`. It can come from an audio graph, a decoder or a buffer, because the crate knows none of them. Files are written with `std::io::Write` and `Seek`. The crate starts no threads and does not open files. It guarantees that:

1. Splitting the audio into different blocks does not change the result.
2. The first frame of the result is at the time of the first frame of the audio, and the length is exact. No delay of a filter, such as that of the resampler, remains. An MP3 file states its padding for the decoder, but FFmpeg and programs that use it ignore this for encoders that they do not know. There the audio starts about 25 ms late at 44.1 kHz, and is longer.
3. Adjacent ranges of the same audio join without a gap or a difference, also if they are resampled, except for the errors of a lossy format and the effect of the optional limiter. In Ogg Vorbis and MP3 files only the length is exact, because the samples are not stored exactly.
4. Audio that cannot be converted or stored as asked returns an error, and is never changed silently: channels without a place in the file, missing audio and samples that are not numbers are errors. Clipped samples are counted, and also markers and loops outside the file. The conversion of channels leaves out only what its documentation names: the low-frequency channel if the file has none, as in ITU-R BS.775, and ambisonic components that the file does not have.

## Conversion

1. **Latency:** its frames are removed from the start.
2. **Channels:** converted by the rules of [`Fold`](https://github.com/tutti-audio/tutti-dsp), which are those of ITU-R BS.775 for stereo. Speakers in another order are moved without a change.
3. **Sample rate:** resampled by [`rubato`](https://crates.io/crates/rubato). Both rates must be whole numbers of hertz if they are different.
4. **Range:** cut after resampling, so that its ends have the influence of the audio around it.
5. **Gain:** applied to all channels. `Measurement` and `Levels` measure loudness and true peaks by ITU-R BS.1770-5, and `Normalization` returns the gain for a target, also for a group of files.
6. **Limiter:** optional. It lowers the gain around peaks above a maximum.
7. **Fades:** optional, at the start and the end of the file.
8. **Samples:** for integers, dither is added and the samples are rounded, by [`Quantizer`](https://github.com/tutti-audio/tutti-dsp). The channels are in the order that the format requires. The only pair of side speakers becomes back speakers in an Ogg Vorbis file, which has no side speakers in such a layout.

## Metadata

The options of each format set the texts of the file, and also pictures, markers, loops and the broadcast extension if the crate of the format supports them. They have the types of that crate, which are available as `tutti_export::tutti_wav` and so on. Positions are those in the audio to export, and are converted to the range and sample rate of the file.

The crate needs `std`. The sample, channel map and buffer types are from [tutti-buffers](https://github.com/tutti-audio/tutti-buffers), the algorithms from [tutti-dsp](https://github.com/tutti-audio/tutti-dsp) and [`rubato`](https://crates.io/crates/rubato), and the encoders from [tutti-audio-formats](https://github.com/tutti-audio/tutti-audio-formats).

## Saving settings

With the `serde` feature, which is off by default, `ExportOptions`, `Format`, the settings of each
format, the sample formats, `ProcessorOptions` and `Normalization` implement `Serialize` and
`Deserialize`. Metadata belongs to one file, so saving settings that carry markers, an instrument, a
broadcast extension, texts, comment fields, pictures or ID3v2 frames is an error that names what
they carry.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-export/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-export/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
