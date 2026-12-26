#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod export_options;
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
mod resampler;
mod sample;
#[cfg(feature = "serde")]
mod saved;
mod tail;

pub use export_options::ExportOptions;
pub use exporter::{ExportError, Exporter, Report};
pub use format::{
    AiffOptions, AiffSampleFormat, FlacOptions, FlacSampleFormat, Format, Mp3Options,
    VorbisOptions, WavOptions, WavSampleFormat,
};
pub use measurement::{Levels, LoudnessError, Measurement};
pub use normalization::{Adjustment, Normalization, NormalizationError};
pub use processor::{ProcessError, Processor};
pub use processor_options::{ConvertError, ProcessorOptions, SpecError};
pub use sample::RenderSample;
pub use tail::Tail;
#[doc(no_inline)]
pub use tutti_dsp_interpolation::FadeLaw;
#[doc(no_inline)]
pub use tutti_dsp_quantization::DitherShape;
// The metadata of each format has its own types.
#[doc(no_inline)]
pub use tutti_flac::CompressionLevel;
#[doc(no_inline)]
pub use tutti_mp3::BitRate;
#[doc(no_inline)]
pub use tutti_vorbis::Quality;
#[doc(no_inline)]
pub use {tutti_aiff, tutti_flac, tutti_mp3, tutti_vorbis, tutti_wav};
