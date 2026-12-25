# tutti-export

Conversion of rendered audio to the channels, sample rate and samples of an audio file, as part of [Tutti](https://github.com/tutti-audio), a Rust audio stack.

- **Any source:** the audio is passed in blocks, and can come from an audio graph, a decoder or a buffer. The block size does not change the result.
- **Exact timing:** the first frame of the result is at the time of the first frame of the audio, and the length is exact. No delay of the resampler remains.
- **Exact ranges:** adjacent ranges of the same audio join without a difference, also if they are resampled.
- **No silent changes:** channels without a place in the result, missing audio and samples that are not numbers are errors. Only the low-frequency channel is left out if the result has none, as in ITU-R BS.775, and ambisonic components that the result does not have.

The crate does not have the encoders yet. They are in [tutti-audio-formats](https://github.com/tutti-audio/tutti-audio-formats).

## Example

```rust
use tutti_buffers::{AudioBuf, ChannelMap, Origin, Planes, SignalSpec};
use tutti_export::ProcessorOptions;
use tutti_units::{SampleRate, Samples};

let rendered = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
let mut processor = ProcessorOptions::new()
    .channels(ChannelMap::STEREO)
    .rate(SampleRate::HZ_44100)
    .latency(Samples::new(64))
    .processor::<f32>(rendered)?;

let mut result = AudioBuf::with_spec(processor.output_spec(), Origin::Stated);
for _ in 0..10 {
    let block = [0.5; 512]; // the next block of the render
    result.append(processor.process(Planes::mono(&block))?)?;
}
result.append(processor.finish()?.as_interleaved())?;
assert_eq!(result.frames(), Samples::new(4646));
# Ok::<(), Box<dyn std::error::Error>>(())
```

`ProcessorOptions::convert` converts a whole buffer. `ProcessorOptions::range` returns only a part of the audio, and `Processor::needed_frames` says how much must be rendered for it.

## Conversion

1. **Latency:** its frames are removed from the start.
2. **Channels:** converted by the rules of [`Fold`](https://github.com/tutti-audio/tutti-dsp), which are those of ITU-R BS.775 for stereo. Speakers in another order are moved without a change.
3. **Sample rate:** resampled by [`rubato`](https://crates.io/crates/rubato). Both rates must be whole numbers of hertz if they are different.
4. **Range:** cut after resampling, so that its ends have the influence of the audio around it.

The crate needs `std`.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
