#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod processor;
mod processor_options;
mod resampler;
mod sample;

pub use processor::{ProcessError, Processor};
pub use processor_options::{ConvertError, ProcessorOptions, SpecError};
pub use sample::RenderSample;
