# tutti-export

[![CI](https://github.com/tutti-audio/tutti-export/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-export/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](https://github.com/tutti-audio/tutti-export/blob/main/Cargo.toml)

tutti-export writes the sound your Rust program makes to an audio file: WAV, AIFF, FLAC, Ogg
Vorbis or MP3. It does what the "export" or "bounce" command of a music program does.

* Write a whole buffer in one call, or block by block while a long song is still being computed.
* Change the sample rate and the number of channels on the way.
* Make files equally loud, keep the peaks below a maximum, and fade the ends.
* Add a title, a cover picture, markers and loops.
* Find where the echo or reverb after the last note has died away.

## Example

The crate is not on crates.io yet, so depend on it from git. The other two crates supply the
buffers and units. Keep their `rev` as written: it is the revision tutti-export is built with,
and with another one the types do not match.

```toml
[dependencies]
tutti-export = { git = "https://github.com/tutti-audio/tutti-export" }
tutti-buffers = { git = "https://github.com/tutti-audio/tutti-buffers", rev = "c7a169b9d93cc75959d4bd389025eefb3ce7f18a" }
tutti-units = { git = "https://github.com/tutti-audio/tutti-units", rev = "3c1b1b05e59207b4966eac702d26c956ed9b8d39" }
```

This writes ten blocks of mono sound at 48 kHz as a stereo WAV file at 44.1 kHz:

```rust
use std::io::Cursor;

use tutti_buffers::{ChannelMap, Planes, SignalSpec};
use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
use tutti_units::{Frame, SampleRate, Samples};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // What is rendered: one channel at 48,000 frames a second.
    let rendered = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);

    // What the file gets: two channels at 44,100 frames a second.
    let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I24));
    options
        .channels(ChannelMap::STEREO)
        .sample_rate(SampleRate::HZ_44100)
        // The effects of this render put out their sound 64 frames late.
        .latency(Samples::new(64));

    let file = Cursor::new(Vec::new()); // or a `std::fs::File`
    let mut exporter = options.create::<_, f32>(file, rendered)?;
    for _ in 0..10 {
        let block = [0.5; 512]; // the next block of the render
        exporter.write(Planes::mono(&block))?;
    }
    // The file is only complete after this call.
    let (_file, report) = exporter.finish()?;

    assert_eq!(report.output_frames, Frame::new(4646));
    assert_eq!(report.clipped_samples, 0); // no sample was too loud for the file
    Ok(())
}
```

## What you can rely on

1. Splitting the audio into different blocks does not change the file's sound.
2. The file starts where the audio starts and has the exact length. Some programs add a short
   silence to MP3 files.
3. Parts of a song exported one after the other join without a gap, and sound as if exported in
   one go. Ogg Vorbis, MP3 and the optional limiter change the samples near a join a little.
4. What cannot be stored as asked is an error, never a silent change.

The crate documentation states each of these exactly, with the order of the conversion steps.

## More

* `cargo doc --open` shows the documentation of every type.
* Needs `std` and Rust 1.100 or newer.
* To work on the crate itself, see
  [CONTRIBUTING.md](https://github.com/tutti-audio/tutti-export/blob/main/CONTRIBUTING.md).
* Part of [Tutti](https://github.com/tutti-audio), a Rust audio stack.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-export/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-export/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
