//! The audio that one file is made from.

use std::ops::{Bound, RangeBounds};

use tutti_buffers::SignalSpec;
use tutti_units::{Frame, Samples};

/// The audio of one render, which a file is made from: its channels and sample rate, its latency,
/// and the part of it that goes into the file.
///
/// [`ExportOptions::create`](crate::ExportOptions::create) takes it. A [`SignalSpec`] converts into
/// one without latency, all of which goes into the file.
///
/// # Examples
///
/// A render whose effects put out their sound three frames late, of which the file gets the first
/// two:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::{ExportOptions, RenderSpec, WavOptions, WavSampleFormat};
/// use tutti_units::{Frame, SampleRate, Samples};
///
/// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
/// let render = RenderSpec::new(spec)
///     .latency(Samples::new(3))
///     .range(..Frame::new(2));
/// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::F32));
/// let mut exporter = options.create::<_, f32>(Cursor::new(Vec::new()), render)?;
/// exporter.write(Planes::mono(&[0.0, 0.0, 0.0, 0.5, 0.25, 0.125]))?;
/// let (_, report) = exporter.finish()?;
/// assert_eq!(report.input_frames, Frame::new(6));
/// assert_eq!(report.output_frames, Frame::new(2));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use = "a render does nothing until an exporter is made for it"]
pub struct RenderSpec {
    pub(crate) spec: SignalSpec,
    pub(crate) latency: Samples,
    pub(crate) range: (Bound<Frame>, Bound<Frame>),
}

impl RenderSpec {
    /// Creates a render with the channels and sample rate of `spec`, without latency, all of which
    /// goes into the file.
    pub fn new(spec: SignalSpec) -> Self {
        Self {
            spec,
            latency: Samples::ZERO,
            range: (Bound::Unbounded, Bound::Unbounded),
        }
    }

    /// Sets the number of frames to remove from the start of the audio, as
    /// [`ProcessorOptions::latency`](crate::ProcessorOptions::latency) does.
    ///
    /// See [`RenderSpec`] for an example.
    pub fn latency(mut self, latency: Samples) -> Self {
        self.latency = latency;
        self
    }

    /// Sets the part of the audio that goes into the file, as
    /// [`ProcessorOptions::range`](crate::ProcessorOptions::range) does.
    ///
    /// If the range has an end, the length of the file is known. Then
    /// [`ExportOptions::create`](crate::ExportOptions::create) returns an error if it is too long
    /// for the format, or if the format cannot store the position of a marker or loop in it.
    ///
    /// Without an end, such markers and loops are left out, and regions are limited to 2^32 - 1
    /// frames, which is 24 hours at 48 kHz.
    ///
    /// The length of Ogg Vorbis and MP3 files is not checked at the start. An MP3 file can have
    /// more than three years of audio.
    ///
    /// # Examples
    ///
    /// The second second of three, such as one bar of a song:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, RenderSpec, WavOptions, WavSampleFormat};
    /// use tutti_units::{Frame, SampleRate};
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &vec![0.5f32; 3 * 48_000]);
    /// let render = RenderSpec::new(audio.spec()).range(Frame::new(48_000)..Frame::new(96_000));
    /// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    /// let mut exporter = options.create(Cursor::new(Vec::new()), render)?;
    /// exporter.write(audio.as_planes())?;
    /// let (_, report) = exporter.finish()?;
    /// assert_eq!(report.output_frames, Frame::new(48_000));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn range(mut self, range: impl RangeBounds<Frame>) -> Self {
        self.range = (range.start_bound().cloned(), range.end_bound().cloned());
        self
    }
}

impl From<SignalSpec> for RenderSpec {
    fn from(spec: SignalSpec) -> Self {
        Self::new(spec)
    }
}
