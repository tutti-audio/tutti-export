//! Export of a stream of blocks to a file.

use std::fmt;
use std::io::{self, Seek, Write};

use tutti_buffers::{Float, Interleaved, Planes, SignalSpec};
use tutti_dsp_quantization::Quantizer;
use tutti_units::{Db, Frame};

use crate::file_writer::FileWriter;
use crate::positions::Omitted;
use crate::{Format, ProcessError, Processor, RenderSample, SpecError};

/// The number of frames to export at a time.
const FRAMES_PER_BLOCK: usize = 1 << 14;

/// Converts audio and writes it to a file.
///
/// It is created by [`ExportOptions::create`](crate::ExportOptions::create). The audio is passed in
/// blocks of any size, which does not change the file.
///
/// The file is only complete after [`finish`](Self::finish). Dropping the exporter does not finish it.
///
/// # Examples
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
    /// The index in the output of the processor for each channel of the file.
    order: Vec<usize>,
    /// The factor of all samples.
    gain: f64,
    /// The samples are quantized as `f64`, because `f32` is too coarse for the dither of more than 16
    /// bits.
    quantizer: Quantizer<f64>,
    samples: Vec<f64>,
    writer: FileWriter<W>,
    /// The format with the positions in the input, if the end of the range is not known.
    unfinished_format: Option<Format>,
    omitted: Omitted,
    output_frames: u64,
    clipped_samples: u64,
    has_failed: bool,
}

/// What an [`Exporter`] has written.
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
    /// The number of markers that are not in the file, because they are outside the range or after the
    /// end of the audio.
    pub omitted_markers: usize,
    /// The number of loops that are not in the file, because some of their frames are not, because
    /// they have no frames at the sample rate of the file, or because the format cannot store their
    /// positions.
    pub omitted_loops: usize,
}

/// Audio cannot be exported.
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
    /// The writer already has data, which would be overwritten or remain behind the file.
    #[error("the writer is not empty")]
    NotEmpty,
    /// An earlier call returned an error, so the file is incomplete.
    #[error("the file is incomplete because of an earlier error")]
    Incomplete,
}

impl<W: Write + Seek, F: RenderSample> Exporter<W, F> {
    #[expect(clippy::too_many_arguments, reason = "only the options call this")]
    pub(crate) fn new(
        processor: Processor<F>,
        spec: SignalSpec,
        order: Vec<usize>,
        gain: f64,
        quantizer: Quantizer<f64>,
        writer: FileWriter<W>,
        unfinished_format: Option<Format>,
        omitted: Omitted,
    ) -> Self {
        Self {
            processor,
            spec,
            order,
            gain,
            quantizer,
            samples: Vec::new(),
            writer,
            unfinished_format,
            omitted,
            output_frames: 0,
            clipped_samples: 0,
            has_failed: false,
        }
    }

    /// Converts `block` and writes it to the file.
    ///
    /// Some frames can be kept until the next call. For very short blocks, a
    /// [`BufWriter`](std::io::BufWriter) avoids many short writes.
    ///
    /// # Errors
    ///
    /// Returns [`ExportError::Process`] if `block` has the wrong channels or an invalid sample,
    /// [`ExportError::Io`] if the file cannot be written, or the error of the format if the file
    /// becomes too long or cannot store a sample. After an error, all other calls return
    /// [`ExportError::Incomplete`].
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
            encode(
                converted,
                &self.order,
                self.gain,
                &mut self.samples,
                &mut self.quantizer,
                &mut self.writer,
                &mut self.output_frames,
                &mut self.clipped_samples,
            )?;
            if end == frames {
                break;
            }
            start = end;
        }
        self.has_failed = false;
        Ok(())
    }

    /// Writes the rest of the audio and completes the file. Returns the writer and what was written.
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
    pub fn finish(mut self) -> Result<(W, Report), ExportError> {
        if self.has_failed {
            return Err(ExportError::Incomplete);
        }
        let input_frames = self.processor.position();
        let positions = self.processor.final_positions();
        let rest = self.processor.finish()?;
        encode(
            rest.as_interleaved(),
            &self.order,
            self.gain,
            &mut self.samples,
            &mut self.quantizer,
            &mut self.writer,
            &mut self.output_frames,
            &mut self.clipped_samples,
        )?;
        if let Some(format) = &self.unfinished_format {
            let (format, omitted) = positions.convert(format);
            self.writer.set_metadata(&format)?;
            self.omitted = omitted;
        }
        let report = Report {
            input_frames,
            output_frames: Frame::new(self.output_frames),
            clipped_samples: self.clipped_samples,
            omitted_markers: self.omitted.markers,
            omitted_loops: self.omitted.loops,
        };
        Ok((self.writer.finish()?, report))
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

    /// Returns the number of input frames after which more audio does not change the file, as
    /// [`Processor::needed_frames`] does.
    #[must_use]
    pub fn needed_frames(&self) -> Option<Frame> {
        self.processor.needed_frames()
    }
}

/// Moves the channels of `converted` to the order of the file, applies the gain, quantizes the
/// samples and writes them.
#[expect(
    clippy::too_many_arguments,
    reason = "the fields are borrowed separately"
)]
fn encode<W: Write + Seek, F: Float>(
    converted: Interleaved<'_, F>,
    order: &[usize],
    gain: f64,
    samples: &mut Vec<f64>,
    quantizer: &mut Quantizer<f64>,
    writer: &mut FileWriter<W>,
    output_frames: &mut u64,
    clipped_samples: &mut u64,
) -> Result<(), ExportError> {
    samples.clear();
    for frame in converted.iter() {
        samples.extend(order.iter().map(|&channel| frame[channel].to_f64() * gain));
    }
    let block = Interleaved::new(samples, converted.channels())
        .expect("the block has the samples of `converted`");
    *clipped_samples += writer.encode(block, quantizer)?;
    *output_frames += converted.frames().get() as u64;
    Ok(())
}

impl<W, F: RenderSample> fmt::Debug for Exporter<W, F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Exporter")
            .field("processor", &self.processor)
            .field("output_frames", &self.output_frames)
            .field("clipped_samples", &self.clipped_samples)
            .finish_non_exhaustive()
    }
}
