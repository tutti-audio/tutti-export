//! Export of a stream of blocks to a file.

use std::fmt;
use std::io::{self, Seek, Write};

use tutti_buffers::{Interleaved, Planes, PlanesBuf, SignalSpec};
use tutti_units::{Db, Frame, SampleRate};

use crate::output::Output;
use crate::positions::Omitted;
use crate::{Format, ProcessError, Processor, RenderSample, SpecError};

/// The number of frames to export at a time.
const FRAMES_PER_BLOCK: usize = 1 << 14;

/// Writes a file from audio that arrives block by block.
///
/// Create one with [`ExportOptions::create`](crate::ExportOptions::create). The blocks can have any
/// size, which does not change the file.
///
/// The file is only complete after [`finish`](Self::finish). Dropping the exporter does not finish
/// it.
///
/// # Examples
///
/// Ten blocks of a render become a FLAC file, which is smaller than a WAV file and keeps every
/// sample:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::{ExportOptions, FlacOptions, FlacSampleFormat};
/// use tutti_units::{Frame, SampleRate};
///
/// let rendered = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
/// let mut exporter = ExportOptions::new(FlacOptions::new(FlacSampleFormat::I24))
///     .create::<_, f32>(Cursor::new(Vec::new()), rendered)?;
/// for _ in 0..10 {
///     let block = [0.5; 512]; // the next block of the render
///     exporter.write(Planes::mono(&block))?;
/// }
/// let (file, report) = exporter.finish()?;
/// assert!(file.into_inner().starts_with(b"fLaC"));
/// assert_eq!(report.output_frames, Frame::new(5120));
/// assert_eq!(report.clipped_samples, 0);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use = "the file is only complete after `finish`"]
pub struct Exporter<W, F: RenderSample> {
    processor: Processor<F>,
    /// The channels and sample rate of the file.
    spec: SignalSpec,
    output: Output<W>,
    /// The format with the positions in the input, if the end of the range is not known.
    unfinished_format: Option<Format>,
    omitted: Omitted,
    has_failed: bool,
}

/// What an [`Exporter`] has written.
///
/// # Examples
///
/// Audio that is louder than the file can store is clipped, and the report counts it:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
/// use tutti_units::SampleRate;
///
/// // Twice full scale.
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[2.0f32; 10]);
/// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
/// let (_, report) = options.export(Cursor::new(Vec::new()), &audio)?;
/// assert_eq!(report.clipped_samples, 10);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Report {
    /// The number of frames of the input, including those that are not in the file.
    pub input_frames: Frame,
    /// The number of frames in the file.
    pub output_frames: Frame,
    /// The number of samples that were outside the range of the sample format, and became its
    /// minimum or maximum. The dither counts, so a few samples close to full scale can be clipped
    /// in audio that is not too loud. Floats have no such range.
    pub clipped_samples: u64,
    /// By how many decibels the limiter of
    /// [`ExportOptions::max_true_peak`](crate::ExportOptions::max_true_peak) lowered the gain at
    /// most. It is 0 dB if it did not change the audio, or if there is no limiter.
    pub max_gain_reduction: Db,
    /// The number of markers that are not in the file, because they are outside the range or after
    /// the end of the audio.
    pub omitted_markers: usize,
    /// The number of loops that are not in the file, because some of their frames are not, because
    /// they have no frames at the sample rate of the file, or because the format cannot store their
    /// positions.
    pub omitted_loops: usize,
}

/// Why audio cannot be exported.
///
/// # Examples
///
/// A range that ends after the audio does is found when the export is finished:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::{
///     ExportError, ExportOptions, ProcessError, RenderSpec, WavOptions, WavSampleFormat,
/// };
/// use tutti_units::{Frame, SampleRate};
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 100]);
/// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
/// let render = RenderSpec::new(audio.spec()).range(..Frame::new(200));
/// let mut exporter = options.create(Cursor::new(Vec::new()), render)?;
/// exporter.write(audio.as_planes())?;
/// let error = exporter.finish().unwrap_err();
/// assert!(matches!(
///     error,
///     ExportError::Process(ProcessError::TooFewFrames { .. })
/// ));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExportError {
    /// The channels, sample rate or range cannot be converted.
    #[error(transparent)]
    Spec(#[from] SpecError),
    /// The audio cannot be converted.
    #[error(transparent)]
    Process(#[from] ProcessError),
    /// Writing the file failed.
    #[error("writing the file failed")]
    Io(#[from] io::Error),
    /// A WAV file cannot store the audio.
    #[error("a WAV file cannot store the audio")]
    Wav(#[from] tutti_wav::EncodeError),
    /// An AIFF file cannot store the audio.
    #[error("an AIFF file cannot store the audio")]
    Aiff(#[from] tutti_aiff::EncodeError),
    /// A FLAC file cannot store the audio.
    #[error("a FLAC file cannot store the audio")]
    Flac(#[from] tutti_flac::EncodeError),
    /// An Ogg Vorbis file cannot store the audio.
    #[error("an Ogg Vorbis file cannot store the audio")]
    Vorbis(#[from] tutti_vorbis::EncodeError),
    /// An MP3 file cannot store the audio.
    #[error("an MP3 file cannot store the audio")]
    Mp3(#[from] tutti_mp3::EncodeError),
    /// A WAV file cannot store the metadata.
    #[error("a WAV file cannot store the metadata")]
    WavMetadata(#[from] tutti_wav::MetadataError),
    /// An AIFF file cannot store the metadata.
    #[error("an AIFF file cannot store the metadata")]
    AiffMetadata(#[from] tutti_aiff::MetadataError),
    /// A FLAC file cannot store the metadata.
    #[error("a FLAC file cannot store the metadata")]
    FlacMetadata(#[from] tutti_flac::MetadataError),
    /// An Ogg Vorbis file cannot store the metadata.
    #[error("an Ogg Vorbis file cannot store the metadata")]
    VorbisMetadata(#[from] tutti_vorbis::MetadataError),
    /// An MP3 file cannot store the metadata.
    #[error("an MP3 file cannot store the metadata")]
    Mp3Metadata(#[from] tutti_mp3::MetadataError),
    /// The range is longer than a file of the format can be.
    #[error("the range has {} frames, but the file can have at most {}", frames.get(), max.get())]
    TooLong {
        /// The number of frames of the range at the sample rate of the file.
        frames: Frame,
        /// The maximum number of frames of the file.
        max: Frame,
    },
    /// The gain is more than 200 dB or not a number.
    #[error("the gain of {} dB is more than 200 dB or not a number", .0.get())]
    InvalidGain(Db),
    /// The maximum true peak is more than 200 dB above or below full scale, or not a number.
    #[error("the maximum true peak of {} dB is not from -200 to 200 dB", .0.get())]
    InvalidMaxTruePeak(Db),
    /// The limiter does not support sample rates of more than 2 MHz.
    #[error("the limiter does not support a sample rate of {} Hz", .0.get())]
    UnsupportedLimiterRate(SampleRate),
    /// The writer already has data, which would be overwritten or remain behind the file.
    #[error("the writer is not empty")]
    NotEmpty,
    /// An earlier call returned an error, so the file is incomplete.
    #[error("the file is incomplete because of an earlier error")]
    Incomplete,
}

impl<W: Write + Seek, F: RenderSample> Exporter<W, F> {
    pub(crate) fn new(
        processor: Processor<F>,
        spec: SignalSpec,
        output: Output<W>,
        unfinished_format: Option<Format>,
        omitted: Omitted,
    ) -> Self {
        Self {
            processor,
            spec,
            output,
            unfinished_format,
            omitted,
            has_failed: false,
        }
    }

    /// Converts `block` and writes it to the file.
    ///
    /// A block is *planar*: all samples of the first channel, then all of the second. Some frames
    /// can be kept until the next call. For very short blocks, a [`BufWriter`](std::io::BufWriter)
    /// avoids many short writes.
    ///
    /// # Errors
    ///
    /// Returns [`ExportError::Process`] if `block` has the wrong channels or an invalid sample,
    /// [`ExportError::Io`] if the file cannot be written, or the error of the format if the file
    /// becomes too long or cannot store a sample.
    ///
    /// After an error, all other calls return [`ExportError::Incomplete`].
    ///
    /// # Examples
    ///
    /// A stereo block is refused by a mono export, and the file is then lost:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::{ChannelCount, ChannelMap, Planes, SignalSpec};
    /// use tutti_export::{ExportError, ExportOptions, WavOptions, WavSampleFormat};
    /// use tutti_units::SampleRate;
    ///
    /// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
    /// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    /// let mut exporter = options.create::<_, f32>(Cursor::new(Vec::new()), spec)?;
    ///
    /// // Two channels of four frames.
    /// let samples = [0.0f32; 8];
    /// let stereo = Planes::new(&samples, ChannelCount::STEREO)?;
    /// assert!(matches!(exporter.write(stereo), Err(ExportError::Process(_))));
    /// assert!(matches!(exporter.finish(), Err(ExportError::Incomplete)));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn write(&mut self, block: Planes<'_, F>) -> Result<(), ExportError> {
        if self.has_failed {
            return Err(ExportError::Incomplete);
        }
        self.has_failed = true;
        let frames = block.frames().get();
        let mut start = 0;
        // An empty block is also passed on, because it can have the wrong channels.
        loop {
            let end = frames.min(start + FRAMES_PER_BLOCK);
            let converted = self.processor.process(block.slice(start..end))?;
            self.output.write(converted)?;
            if end == frames {
                break;
            }
            start = end;
        }
        self.has_failed = false;
        Ok(())
    }

    /// Converts a block of interleaved samples and writes it to the file, as
    /// [`write`](Self::write) does.
    ///
    /// In *interleaved* audio the samples of one frame are next to each other: left, right, left,
    /// right. Recordings often come like this.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`write`](Self::write).
    ///
    /// # Examples
    ///
    /// Two frames of stereo audio:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::{ChannelCount, ChannelMap, Interleaved, SignalSpec};
    /// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
    /// use tutti_units::{Frame, SampleRate};
    ///
    /// let spec = SignalSpec::new(ChannelMap::STEREO, SampleRate::HZ_48000);
    /// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    /// let mut exporter = options.create::<_, f32>(Cursor::new(Vec::new()), spec)?;
    /// let block = [0.0, 0.5, 0.0, 0.5];
    /// exporter.write_interleaved(Interleaved::new(&block, ChannelCount::STEREO)?)?;
    /// let (_, report) = exporter.finish()?;
    /// assert_eq!(report.output_frames, Frame::new(2));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn write_interleaved(&mut self, block: Interleaved<'_, F>) -> Result<(), ExportError> {
        self.write(PlanesBuf::from_interleaved(block).as_planes())
    }

    /// Writes the rest of the audio and completes the file. Returns the writer and what was
    /// written.
    ///
    /// The writer is flushed. A file on disk is only safe from a power failure after
    /// [`File::sync_all`](std::fs::File::sync_all).
    ///
    /// # Errors
    ///
    /// Returns [`ExportError::Process`] if the input ended before the end of the range,
    /// [`ExportError::Io`] if the file cannot be written, the error of the format if the file
    /// becomes too long or cannot store a sample, or [`ExportError::Incomplete`] if an earlier call
    /// returned an error.
    ///
    /// # Examples
    ///
    /// See [`Exporter`] for an example.
    pub fn finish(mut self) -> Result<(W, Report), ExportError> {
        if self.has_failed {
            return Err(ExportError::Incomplete);
        }
        let input_frames = self.processor.position();
        let positions = self.processor.final_positions();
        let rest = self.processor.finish()?;
        let format = self.unfinished_format.map(|format| {
            let (format, omitted) = positions.convert(&format);
            self.omitted = omitted;
            format
        });
        let report = Report {
            input_frames,
            output_frames: Frame::ZERO,
            clipped_samples: 0,
            max_gain_reduction: Db::UNITY,
            omitted_markers: self.omitted.markers,
            omitted_loops: self.omitted.loops,
        };
        self.output
            .finish(rest.as_interleaved(), format.as_ref(), report)
    }
}

impl<W, F: RenderSample> Exporter<W, F> {
    /// Returns the channels and sample rate of the audio to export.
    #[must_use]
    pub fn input_spec(&self) -> SignalSpec {
        self.processor.input_spec()
    }

    /// Returns the channels and sample rate of the file.
    #[must_use]
    pub fn output_spec(&self) -> SignalSpec {
        self.spec
    }

    /// Returns the number of input frames so far, including the latency.
    #[must_use]
    pub fn position(&self) -> Frame {
        self.processor.position()
    }

    /// Returns the number of input frames after which more audio does not change the file.
    ///
    /// Returns `None` if the range has no end. A program that renders only a part of a song renders
    /// until it has passed this many frames to [`write`](Self::write). See
    /// [`Processor::needed_frames`] for the details and an example.
    #[must_use]
    pub fn needed_frames(&self) -> Option<Frame> {
        self.processor.needed_frames()
    }
}

impl<W, F: RenderSample> fmt::Debug for Exporter<W, F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Exporter")
            .field("processor", &self.processor)
            .field("output_frames", &self.output.frames)
            .field("clipped_samples", &self.output.clipped_samples)
            .finish_non_exhaustive()
    }
}
