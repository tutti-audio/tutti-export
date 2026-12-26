//! Conversion of a stream of blocks.

use std::fmt;

use tutti_buffers::{
    Block, ChannelCount, ChannelIndex, Float, Interleaved, InterleavedBuf, Planes, PlanesMut,
    SignalSpec,
};
use tutti_dsp_spatial::Fold;
use tutti_units::{Frame, Samples};

use crate::RenderSample;
use crate::positions::Positions;
use crate::resampler::{Ratio, Resampler};

/// The number of frames to convert at a time.
const FRAMES_PER_BLOCK: usize = 4096;
/// The largest absolute value of a sample. The sums of a resampler of 32-bit floats cannot overflow
/// with it, also if thousands of channels are added.
const MAX_ABSOLUTE_VALUE: f64 = 1e18;

/// Converts the channels and the sample rate of audio, and returns a range of it.
///
/// It does what an export does before the file is written, without writing one. Use it to feed
/// another encoder. Create one with
/// [`ProcessorOptions::processor`](crate::ProcessorOptions::processor), or call
/// [`ProcessorOptions::convert`](crate::ProcessorOptions::convert) for a whole buffer.
///
/// The audio is passed in blocks of any size, which does not change the result. The output is
/// interleaved, as encoders take it. Its first frame is the first one that is not before the start
/// of the range, and the delay of the resampler is removed.
///
/// A number of frames in the whole input or output is a [`Frame`], which has 64 bits everywhere.
///
/// # Examples
///
/// Removing two frames of latency and keeping the frames 1 to 3 of the rest:
///
/// ```
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::ProcessorOptions;
/// use tutti_units::{Frame, SampleRate, Samples};
///
/// let input = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
/// let mut processor = ProcessorOptions::new()
///     .latency(Samples::new(2))
///     .range(Frame::new(1)..Frame::new(4))
///     .processor::<f32>(input)?;
///
/// let mut output = Vec::new();
/// for block in [&[0.0, 0.0, 0.1][..], &[0.2, 0.3, 0.4, 0.5]] {
///     output.extend_from_slice(processor.process(Planes::mono(block))?.samples());
/// }
/// output.extend_from_slice(processor.finish()?.as_interleaved().samples());
/// assert_eq!(output, [0.2, 0.3, 0.4]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Resampling
///
/// The resampler is [`rubato::Fft`] in blocks of at least 4096 frames, with its `BlackmanHarris2`
/// window. It allocates memory, so a processor is not for an audio callback.
#[must_use = "a processor does nothing until audio is passed to it"]
pub struct Processor<F: RenderSample> {
    input: SignalSpec,
    output: SignalSpec,
    fold: Fold<F>,
    ratio: Ratio,
    resampler: Option<Resampler<F>>,
    latency: u64,
    /// The first frame of the range at the input rate, and the one after the last.
    start: u64,
    end: Option<u64>,
    /// The number of input frames so far.
    position: u64,
    /// The number of frames at the output rate so far, including those that are not in the range.
    output_position: u64,
    /// A block with the channels of the output, as planes and interleaved.
    planes: Vec<F>,
    interleaved: Vec<F>,
    /// The frames of the last call at the output rate.
    converted: Vec<F>,
}

/// Why audio cannot be converted.
///
/// If [`Processor::process`] returns an error, it has not used any of the block.
///
/// # Examples
///
/// A sample that is not a number is refused, and its position is reported:
///
/// ```
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::{ProcessError, ProcessorOptions};
/// use tutti_units::{Frame, SampleRate};
///
/// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
/// let mut processor = ProcessorOptions::new().processor::<f32>(spec)?;
/// let error = processor.process(Planes::mono(&[0.0, f32::NAN])).unwrap_err();
/// assert!(matches!(
///     error,
///     ProcessError::InvalidSample { frame, .. } if frame == Frame::new(1)
/// ));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProcessError {
    /// A block has a different number of channels.
    #[error("a block has {found:?} instead of {expected:?}")]
    ChannelCountMismatch {
        /// The number of channels of the input.
        expected: ChannelCount,
        /// The number of channels of the block.
        found: ChannelCount,
    },
    /// A sample is not a number, or its absolute value is more than 10^18, which is 360 dB above
    /// full scale. Unstable filters are a common cause.
    #[error("the sample of channel {} in frame {} is not a number or too large", channel.get(), frame.get())]
    InvalidSample {
        /// The position in the whole input, including the latency.
        frame: Frame,
        /// The channel.
        channel: ChannelIndex,
    },
    /// The input ended in the latency or before the end of the range.
    #[error("the audio has {} frames, but at least {} are needed", found.get(), expected.get())]
    TooFewFrames {
        /// The minimum number of frames of the input, including the latency.
        expected: Frame,
        /// The number of frames of the input.
        found: Frame,
    },
}

impl<F: RenderSample> Processor<F> {
    #[expect(clippy::too_many_arguments, reason = "only the options call this")]
    pub(crate) fn new(
        input: SignalSpec,
        output: SignalSpec,
        fold: Fold<F>,
        ratio: Ratio,
        resampler: Option<Resampler<F>>,
        latency: Samples,
        start: Frame,
        end: Option<Frame>,
    ) -> Self {
        Self {
            input,
            output,
            fold,
            ratio,
            resampler,
            latency: latency.get() as u64,
            start: start.get(),
            end: end.map(Frame::get),
            position: 0,
            output_position: 0,
            planes: Vec::new(),
            interleaved: Vec::new(),
            converted: Vec::new(),
        }
    }

    /// Returns the channels and sample rate of the audio to convert.
    #[must_use]
    pub fn input_spec(&self) -> SignalSpec {
        self.input
    }

    /// Returns the channels and sample rate of the converted audio.
    #[must_use]
    pub fn output_spec(&self) -> SignalSpec {
        self.output
    }

    /// Returns the number of input frames so far, including the latency.
    #[must_use]
    pub fn position(&self) -> Frame {
        Frame::new(self.position)
    }

    /// Returns the number of input frames after which more audio does not change the output.
    ///
    /// The number includes the latency. It is `None` if the range has no end.
    ///
    /// If the sample rate is converted, it is after the end of the range, because the resampler
    /// looks ahead. The input can end between the two. The output then has the same length, and is
    /// as if silence followed.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_buffers::{ChannelMap, SignalSpec};
    /// use tutti_export::ProcessorOptions;
    /// use tutti_units::{Frame, SampleRate, Samples};
    ///
    /// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
    /// let mut options = ProcessorOptions::new();
    /// options.latency(Samples::new(64)).range(..Frame::new(48_000));
    /// let processor = options.processor::<f32>(spec)?;
    /// // The latency and the second of the range.
    /// assert_eq!(processor.needed_frames(), Some(Frame::new(48_064)));
    ///
    /// options.sample_rate(SampleRate::HZ_44100);
    /// let resampling = options.processor::<f32>(spec)?;
    /// assert!(resampling.needed_frames() > Some(Frame::new(48_064)));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn needed_frames(&self) -> Option<Frame> {
        let end = self.end?;
        let frames = match &self.resampler {
            Some(resampler) if end > self.start => {
                resampler.needed_frames(self.ratio.output_position(end))
            }
            _ => end,
        };
        Some(Frame::new(self.latency.saturating_add(frames)))
    }

    /// Returns the number of output frames for `input_frames` frames of input in total, including
    /// the latency.
    ///
    /// If this is before the end of the range, these are the frames up to there, but
    /// [`finish`](Self::finish) returns an error.
    ///
    /// # Examples
    ///
    /// One second at 48 kHz is 44,100 frames at 44.1 kHz:
    ///
    /// ```
    /// use tutti_buffers::{ChannelMap, SignalSpec};
    /// use tutti_export::ProcessorOptions;
    /// use tutti_units::{Frame, SampleRate};
    ///
    /// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
    /// let processor = ProcessorOptions::new()
    ///     .sample_rate(SampleRate::HZ_44100)
    ///     .processor::<f32>(spec)?;
    /// assert_eq!(processor.output_frames(Frame::new(48_000)), Frame::new(44_100));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn output_frames(&self, input_frames: Frame) -> Frame {
        let audio_len = input_frames.get().saturating_sub(self.latency);
        let end = self.end.unwrap_or(audio_len).min(audio_len);
        let start = self.ratio.output_position(self.start);
        Frame::new(self.ratio.output_position(end).saturating_sub(start))
    }

    /// Returns the positions of the input in the output. They have no end if the range has none.
    pub(crate) fn positions(&self) -> Positions {
        Positions {
            ratio: self.ratio,
            start: self.start,
            end: self.end,
            is_open: self.end.is_none(),
        }
    }

    /// Returns the positions of the input in the output, if there is no more input. They are only
    /// valid if [`finish`](Self::finish) returns no error.
    pub(crate) fn final_positions(&self) -> Positions {
        let audio_len = self.position.saturating_sub(self.latency);
        Positions {
            end: Some(self.end.unwrap_or(audio_len)),
            ..self.positions()
        }
    }

    /// Returns the number of output frames, or `None` if the range has no end.
    pub(crate) fn range_len(&self) -> Option<Frame> {
        let end = self.end?;
        Some(self.output_frames(Frame::new(self.latency.saturating_add(end))))
    }

    /// Converts the next block and returns the frames of the output that are complete.
    ///
    /// The number of returned frames differs between calls, and can be zero.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::ChannelCountMismatch`] if `block` does not have the channels of the
    /// input, or [`ProcessError::InvalidSample`] if one of its samples is not a number or too
    /// large.
    ///
    /// # Examples
    ///
    /// See [`Processor`] for an example.
    #[expect(
        clippy::missing_panics_doc,
        reason = "the sizes of the blocks are correct"
    )]
    pub fn process(&mut self, block: Planes<'_, F>) -> Result<Interleaved<'_, F>, ProcessError> {
        let expected = self.input.channels.channels();
        if block.channels() != expected {
            return Err(ProcessError::ChannelCountMismatch {
                expected,
                found: block.channels(),
            });
        }
        if let Some((frame, channel)) = find_invalid_sample(&block) {
            return Err(ProcessError::InvalidSample {
                frame: Frame::new(self.position + frame as u64),
                channel,
            });
        }

        let frames = block.frames().get();
        let latency = self.latency.saturating_sub(self.position);
        let latency = usize::try_from(latency).map_or(frames, |latency| latency.min(frames));
        self.position += frames as u64;
        self.converted.clear();
        let channels = self.output.channels.channels();
        let mut start = latency;
        while start < frames {
            let end = frames.min(start + FRAMES_PER_BLOCK);
            let len = (end - start) * channels.count();
            self.planes.resize(len, F::default());
            self.interleaved.resize(len, F::default());
            let planes = PlanesMut::new(&mut self.planes, channels);
            let mut folded = Block::new(
                block.slice(start..end),
                planes.expect("the block has all channels"),
            )
            .expect("both blocks have the same length");
            self.fold
                .process(&mut folded)
                .expect("the blocks have the channels of the conversion");
            folded
                .output()
                .as_planes()
                .interleave_into(&mut self.interleaved)
                .expect("both blocks have the same length");
            match &mut self.resampler {
                None => self.converted.extend_from_slice(&self.interleaved),
                Some(resampler) => resampler.process(&self.interleaved, &mut self.converted),
            }
            start = end;
        }
        let end = self.end.map(|end| self.ratio.output_position(end));
        Ok(self.converted_range(end))
    }

    /// Returns the rest of the output.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::TooFewFrames`] if the input ended in the latency or before the end
    /// of the range.
    ///
    /// # Examples
    ///
    /// See [`Processor`] for an example.
    #[expect(clippy::missing_panics_doc, reason = "the output has whole frames")]
    pub fn finish(mut self) -> Result<InterleavedBuf<F>, ProcessError> {
        let expected = self
            .latency
            .saturating_add(self.end.unwrap_or(self.start).max(self.start));
        if self.position < expected {
            return Err(ProcessError::TooFewFrames {
                expected: Frame::new(expected),
                found: Frame::new(self.position),
            });
        }
        let audio_len = self.position - self.latency;
        let end = self.ratio.output_position(self.end.unwrap_or(audio_len));
        let channels = self.output.channels.channels();
        self.converted.clear();
        if let Some(resampler) = &mut self.resampler {
            let missing = end.saturating_sub(self.output_position);
            while ((self.converted.len() / channels.count()) as u64) < missing {
                resampler.process_block(&mut self.converted);
            }
        }
        let rest = self.converted_range(Some(end)).samples().to_vec();
        Ok(InterleavedBuf::from_vec(rest, channels).expect("the output has all channels"))
    }

    /// Returns the converted frames that are in the range and before `end`, which is at the output
    /// rate.
    fn converted_range(&mut self, end: Option<u64>) -> Interleaved<'_, F> {
        let converted = Interleaved::new(&self.converted, self.output.channels.channels())
            .expect("the output has all channels");
        let frames = converted.frames().get();
        let first = self.output_position;
        self.output_position += frames as u64;
        // The number of converted frames before a position.
        let index = |position: u64| {
            let index = position.saturating_sub(first);
            usize::try_from(index).map_or(frames, |index| index.min(frames))
        };
        let end = end.map_or(frames, index);
        let start = index(self.ratio.output_position(self.start)).min(end);
        converted.slice(start..end)
    }
}

/// Returns the frame and the channel of the first sample that is not a number or too large.
pub(crate) fn find_invalid_sample<F: Float>(
    block: &Planes<'_, F>,
) -> Option<(usize, ChannelIndex)> {
    let max = F::from_f64(MAX_ABSOLUTE_VALUE);
    // This is false for a number that is not one.
    let is_valid = |sample: &F| -max <= *sample && *sample <= max;
    let channels = (0..).map_while(ChannelIndex::new);
    let positions = block.iter().zip(channels).filter_map(|(plane, channel)| {
        let frame = plane.iter().position(|sample| !is_valid(sample))?;
        Some((frame, channel))
    });
    positions.min_by_key(|&(frame, _)| frame)
}

impl<F: RenderSample> fmt::Debug for Processor<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Processor")
            .field("input", &self.input)
            .field("output", &self.output)
            .field("position", &self.position)
            .finish_non_exhaustive()
    }
}
