//! The sample formats of rendered audio.

use tutti_buffers::Float;

mod sealed {
    pub trait Sealed: rubato::Sample {}
}

/// The number type of rendered audio: `f32` or `f64`.
///
/// A sample of 1.0 is full scale. This trait is sealed, and implemented for these two types only.
pub trait RenderSample: Float + sealed::Sealed {}

impl sealed::Sealed for f32 {}
impl sealed::Sealed for f64 {}

impl RenderSample for f32 {}
impl RenderSample for f64 {}
