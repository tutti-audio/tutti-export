//! The sample formats of rendered audio.

use tutti_buffers::Float;

mod sealed {
    pub trait Sealed: rubato::Sample {}
}

/// A sample format of rendered audio.
///
/// This trait is sealed, and implemented for `f32` and `f64`.
pub trait RenderSample: Float + sealed::Sealed {}

impl sealed::Sealed for f32 {}
impl sealed::Sealed for f64 {}

impl RenderSample for f32 {}
impl RenderSample for f64 {}
