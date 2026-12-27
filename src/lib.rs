//! Write rendered audio to WAV, AIFF, FLAC, Ogg Vorbis and MP3 files.
//!
//! A program that makes sound *renders* it: it computes the samples, one block after another. A
//! *sample* is the level of one channel at one instant, and a *frame* is one sample for each
//! channel. This crate takes those blocks and writes the file, as the "export" or "bounce"
//! command of a music program does.
//!
//! On the way it can change the sample rate (the number of frames in a second) and the number of
//! channels. It can also set the level, keep the peaks (the highest levels) below a maximum, fade
//! the ends and add a title or markers.
//!
//! # Examples
//!
//! Exporting audio that is already in memory:
//!
//! ```
//! use std::io::Cursor;
//!
//! use tutti_export::tutti_buffers::AudioBuf;
//! use tutti_export::tutti_units::{Frame, SampleRate};
//! use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
//!
//! let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 480]);
//! let options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
//!
//! let file = Cursor::new(Vec::new()); // or a `std::fs::File`
//! let (file, report) = options.export(file, &audio)?;
//!
//! assert!(file.into_inner().starts_with(b"RIFF")); // how every WAV file starts
//! assert_eq!(report.output_frames, Frame::new(480));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Exporting a song block by block while it is rendered, so that it is never all in memory:
//!
//! ```
//! use std::io::Cursor;
//!
//! use tutti_buffers::{ChannelMap, Planes, SignalSpec};
//! use tutti_export::{ExportOptions, RenderSpec, WavOptions, WavSampleFormat};
//! use tutti_units::{Frame, SampleRate, Samples};
//!
//! // What is rendered: one channel at 48,000 frames a second.
//! let rendered = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
//!
//! // What the file gets: two channels at 44,100 frames a second.
//! let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I24));
//! options
//!     .channels(ChannelMap::STEREO)
//!     .sample_rate(SampleRate::HZ_44100);
//! // The effects of this render put out their sound 64 frames late.
//! let render = RenderSpec::new(rendered).latency(Samples::new(64));
//!
//! let file = Cursor::new(Vec::new());
//! let mut exporter = options.create::<_, f32>(file, render)?;
//! for _ in 0..10 {
//!     let block = [0.5; 512]; // the next block of the render
//!     exporter.write(Planes::mono(&block))?;
//! }
//! // The file is only complete after this call.
//! let (file, report) = exporter.finish()?;
//!
//! assert_eq!(report.output_frames, Frame::new(4646));
//! assert_eq!(report.clipped_samples, 0); // no sample was too loud for the file
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Which type do you need?
//!
//! **To write a file**, start with [`ExportOptions`]. It exports a whole buffer at once, or creates
//! an [`Exporter`] that takes blocks. A [`Report`] says what was written.
//!
//! **To choose the file format**, pass the options of one to `ExportOptions::new`: [`WavOptions`],
//! [`AiffOptions`], [`FlacOptions`], [`VorbisOptions`] or [`Mp3Options`].
//!
//! **To make files equally loud**, measure the audio with [`Levels`] or a [`Measurement`], and ask
//! a [`Normalization`] for the gain.
//!
//! **To keep the sound that rings on after a song**, such as that of a reverb, say with an
//! [`ExportTail`] how much of it the file gets, and pass the blocks after the song to a
//! [`TailTrimmer`].
//!
//! **To convert audio without writing a file**, for another encoder for example, use
//! [`ProcessorOptions`] and [`Processor`].
//!
//! # What you can rely on
//!
//! The audio is pushed in blocks, like bytes into a [`std::io::Write`]. It can come from an audio
//! graph, a decoder or a buffer. The crate starts no threads and opens no files.
//!
//! 1. Splitting the audio into different blocks does not change the result.
//! 2. The first frame of the result is at the time of the first frame of the audio, and the length
//!    is exact. No delay of a filter, such as that of the resampler, remains. MP3 files are the
//!    exception in some programs: see [`Mp3Options`].
//! 3. Adjacent ranges of the same audio join without a gap or a difference, also if they are
//!    resampled, except for the errors of a lossy format and the effect of the optional limiter.
//!    In Ogg Vorbis and MP3 files only the length is exact, because the samples are not stored
//!    exactly.
//! 4. Audio that cannot be converted or stored as asked returns an error, and is never changed
//!    silently.
//!
//! Channels without a place in the file, missing audio and samples that are not numbers are such
//! errors. Clipped samples are counted, and so are markers and loops outside the file.
//!
//! The conversion of channels leaves out only what [`ProcessorOptions::channels`] names.
//!
//! # How the audio is converted
//!
//! The steps are in this order:
//!
//! 1. **Latency:** its frames are removed from the start. It is the delay, in frames, with which
//!    the render puts out its sound.
//! 2. **Channels:** converted by the rules of [`Fold`], which are those of ITU-R BS.775 for stereo.
//!    Speakers in another order are moved without a change.
//! 3. **Sample rate:** resampled by [`rubato`]. Both rates must be whole numbers of hertz if they
//!    are different.
//! 4. **Range:** cut after resampling, so that its ends have the influence of the audio around it.
//! 5. **Gain:** applied to all channels.
//! 6. **Limiter:** optional. It lowers the gain around peaks above a maximum.
//! 7. **Fades:** optional, at the start and the end of the file.
//! 8. **Samples:** for integers, dither (faint noise that hides the rounding) is added and the
//!    samples are rounded, by [`Quantizer`].
//!
//! The channels are stored in the order that the format requires. The only pair of side speakers
//! becomes back speakers in an Ogg Vorbis file, which has no side speakers in such a layout.
//!
//! [`Fold`]: tutti_dsp_spatial::Fold
//! [`Quantizer`]: tutti_dsp_quantization::Quantizer
//!
//! # Metadata
//!
//! The options of each format set the texts of the file, and also pictures, markers, loops and the
//! broadcast extension if the crate of the format supports them. They have the types of that crate,
//! which is re-exported here, for example as [`tutti_wav`]. Positions are those in the audio to
//! export, and are converted to the range and sample rate of the file.
//!
//! # Saving settings
//!
//! With the `serde` feature, [`ExportOptions`], [`ExportTail`], [`Format`], the settings of each
//! format, the sample formats, [`ProcessorOptions`] and [`Normalization`] implement `Serialize` and
//! `Deserialize`.
//!
//! Metadata belongs to one file. So saving settings that carry markers, an instrument, a broadcast
//! extension, texts, comment fields, pictures or ID3v2 frames is an error that names what they
//! carry.
//!
//! # Platform support
//!
//! The crate needs `std`. The types for samples, channels and buffers come from
//! [`tutti_buffers`], and units such as sample rates and decibels from [`tutti_units`].
//!
//! The crates whose types this one takes and gives are re-exported at its root, so you need not add
//! them to your `Cargo.toml` at a matching version.
//!
//! # Crate features
//!
//! * `serde` (off by default): saving and loading the settings of an export.
#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod export_options;
mod export_tail;
mod exporter;
mod fades;
mod file_writer;
mod format;
mod measurement;
mod normalization;
mod output;
mod peak_limiter;
mod positions;
mod processor;
mod processor_options;
mod render_spec;
mod resampler;
mod sample;
#[cfg(feature = "serde")]
mod saved;
mod tail_trimmer;

pub use export_options::ExportOptions;
pub use export_tail::ExportTail;
pub use exporter::{ExportError, Exporter, Report};
pub use format::{
    AiffOptions, AiffSampleFormat, FlacOptions, FlacSampleFormat, Format, Mp3Options,
    VorbisOptions, WavOptions, WavSampleFormat,
};
pub use measurement::{Levels, LoudnessError, Measurement};
pub use normalization::{Adjustment, Normalization, NormalizationError};
pub use processor::{ProcessError, Processor};
pub use processor_options::{ConvertError, ProcessorOptions, SpecError};
pub use render_spec::RenderSpec;
pub use sample::RenderSample;
pub use tail_trimmer::TailTrimmer;
/// The channel maps, sample formats and blocks of audio an export takes, re-exported.
#[doc(no_inline)]
pub use tutti_buffers;
/// The fade laws, re-exported for [`ExportOptions::fade_in`] and [`ExportOptions::fade_out`].
#[doc(no_inline)]
pub use tutti_dsp_interpolation;
#[doc(no_inline)]
pub use tutti_dsp_interpolation::FadeLaw;
/// The dither shapes, re-exported for [`ExportOptions::dither`].
#[doc(no_inline)]
pub use tutti_dsp_quantization;
#[doc(no_inline)]
pub use tutti_dsp_quantization::DitherShape;
/// The conversion between channel maps, re-exported for the errors it gives.
#[doc(no_inline)]
pub use tutti_dsp_spatial;
/// The units, such as sample rates and decibels, that an export takes and reports, re-exported.
#[doc(no_inline)]
pub use tutti_units;
// The metadata of each format has its own types.
#[doc(no_inline)]
pub use tutti_flac::CompressionLevel;
#[doc(no_inline)]
pub use tutti_mp3::BitRate;
#[doc(no_inline)]
pub use tutti_vorbis::Quality;
#[doc(no_inline)]
pub use {tutti_aiff, tutti_flac, tutti_mp3, tutti_vorbis, tutti_wav};

// The examples of the README are compiled and run with the documentation tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
