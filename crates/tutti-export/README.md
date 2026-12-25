# tutti-export

Export of rendered audio to WAV, AIFF, FLAC and Ogg Vorbis files, as part of [Tutti](https://github.com/tutti-audio), a Rust audio stack.

- **Any source:** the audio is passed in blocks, and can come from an audio graph, a decoder or a buffer. The block size does not change the file.
- **Any destination:** files are written with `std::io::Write` and `Seek`.
- **Exact timing:** the first frame of the file is at the time of the first frame of the audio, and the length is exact. No delay of the resampler remains.
- **Exact ranges:** adjacent ranges of the same audio join without a difference, also if they are resampled. In Ogg Vorbis files only the length is exact, because the samples are not stored exactly.
- **No silent changes:** channels without a place in the file, missing audio and samples that are not numbers are errors, and clipped samples are counted. Only the low-frequency channel is left out if the file has none, as in ITU-R BS.775, and ambisonic components that the file does not have.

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
    .rate(SampleRate::HZ_44100)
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

`ExportOptions::export` exports a whole buffer. `ExportOptions::range` exports only a part of the audio, and `Exporter::needed_frames` says how much must be rendered for it.

For other encoders, `ProcessorOptions` and `Processor` do the conversion without a file.

## Conversion

1. **Latency:** its frames are removed from the start.
2. **Channels:** converted by the rules of [`Fold`](https://github.com/tutti-audio/tutti-dsp), which are those of ITU-R BS.775 for stereo. Speakers in another order are moved without a change.
3. **Sample rate:** resampled by [`rubato`](https://crates.io/crates/rubato). Both rates must be whole numbers of hertz if they are different.
4. **Range:** cut after resampling, so that its ends have the influence of the audio around it.
5. **Gain:** applied to all channels. `Measurement` and `Levels` measure loudness and true peaks by ITU-R BS.1770-5, and `Normalization` returns the gain for a target, also for a group of files.
6. **Samples:** for integers, dither is added and the samples are rounded, by [`Quantizer`](https://github.com/tutti-audio/tutti-dsp). The channels are in the order that the format requires. The only pair of side speakers becomes back speakers in an Ogg Vorbis file, which has no side speakers in such a layout.

The crate needs `std`.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
