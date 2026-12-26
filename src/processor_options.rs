//! Options for a [`Processor`].

use std::ops::{Bound, RangeBounds};

use tutti_buffers::{AudioBuf, ChannelMap, Origin, PlanesBuf, SignalSpec};
use tutti_dsp_spatial::{Fold, FoldError};
use tutti_units::{Frame, SampleRate, Samples};

use crate::resampler::{Ratio, Resampler};
use crate::{ProcessError, Processor, RenderSample};

/// The number of frames of a buffer to convert at a time.
const FRAMES_PER_BLOCK: usize = 1 << 16;

/// How a [`Processor`] converts audio: channels, sample rate, latency and range.
///
/// Without any settings, the result is the same as the input.
///
/// # Examples
///
/// Converting a whole buffer to stereo at 44.1 kHz:
///
/// ```
/// use tutti_buffers::{AudioBuf, ChannelMap};
/// use tutti_export::ProcessorOptions;
/// use tutti_units::{SampleRate, Samples};
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 480]);
/// let converted = ProcessorOptions::new()
///     .channels(ChannelMap::STEREO)
///     .sample_rate(SampleRate::HZ_44100)
///     .convert(&audio)?;
/// assert_eq!(converted.spec().channels, ChannelMap::STEREO);
/// assert_eq!(converted.frames(), Samples::new(441));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct ProcessorOptions {
    channels: Option<ChannelMap>,
    sample_rate: Option<SampleRate>,
    latency: Samples,
    start: Frame,
    end: Option<Frame>,
}

/// Why audio of some channels and sample rate cannot be converted with the options.
///
/// See [`ProcessorOptions::processor`] for an example.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum SpecError {
    /// The channels cannot be converted.
    #[error("the channels cannot be converted")]
    Channels(#[source] FoldError),
    /// The sample rates are different, and one of them is not a whole number of hertz, or their
    /// ratio and the channels need blocks of millions of samples.
    #[error("audio cannot be resampled from {} Hz to {} Hz", input.get(), output.get())]
    UnsupportedRates {
        /// The sample rate of the input.
        input: SampleRate,
        /// The sample rate of the output.
        output: SampleRate,
    },
    /// The range ends before it starts.
    #[error("the range from frame {} to {} ends before it starts", start.get(), end.get())]
    InvalidRange {
        /// The first frame.
        start: Frame,
        /// The frame after the last one.
        end: Frame,
    },
}

/// Why [`ProcessorOptions::convert`] failed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ConvertError {
    /// The input cannot be converted with the options.
    #[error(transparent)]
    Spec(#[from] SpecError),
    /// The audio cannot be converted.
    #[error(transparent)]
    Process(#[from] ProcessError),
}

impl ProcessorOptions {
    /// Creates options that change nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the channels of the output. The default is those of the input.
    ///
    /// The channels are converted by the rules of [`Fold`], so the same speakers in another order
    /// are only moved. The result can be louder than the input, for example if surround channels
    /// become stereo.
    ///
    /// As in ITU-R BS.775, the low-frequency channel is left out if the output has none. So are the
    /// ambisonic components (the channels of a sound field) that the output does not have.
    ///
    /// See [`ProcessorOptions`] for an example.
    pub fn channels(&mut self, channels: impl Into<ChannelMap>) -> &mut Self {
        self.channels = Some(channels.into());
        self
    }

    /// Sets the sample rate of the output, in frames per second. The default is that of the input.
    ///
    /// See [`ProcessorOptions`] for an example.
    pub fn sample_rate(&mut self, sample_rate: SampleRate) -> &mut Self {
        self.sample_rate = Some(sample_rate);
        self
    }

    /// Sets the number of frames to remove from the start of the input.
    ///
    /// This is for the *latency* of the effects that rendered the audio: the frames by which their
    /// output is late. The frame after them is the first one of the audio, and positions are
    /// counted from it.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::ProcessorOptions;
    /// use tutti_units::{SampleRate, Samples};
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.0f32, 0.0, 0.5, 0.25]);
    /// let converted = ProcessorOptions::new()
    ///     .latency(Samples::new(2))
    ///     .convert(&audio)?;
    /// assert_eq!(converted.as_planes().plane(0), [0.5, 0.25]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn latency(&mut self, latency: Samples) -> &mut Self {
        self.latency = latency;
        self
    }

    /// Sets the part of the audio that is returned. The default is everything.
    ///
    /// The positions are frames of the input after the [`latency`](Self::latency). The output has
    /// the frames whose time is in the range.
    ///
    /// If the audio is resampled, the audio around the range still affects its ends, as it does
    /// without a range. So adjacent ranges join exactly, and [`Processor::needed_frames`] says how
    /// much audio after the range is used.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::ProcessorOptions;
    /// use tutti_units::{Frame, SampleRate};
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.0f32, 0.25, 0.5, 0.75]);
    /// let converted = ProcessorOptions::new()
    ///     .range(Frame::new(1)..=Frame::new(2))
    ///     .convert(&audio)?;
    /// assert_eq!(converted.as_planes().plane(0), [0.25, 0.5]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn range(&mut self, range: impl RangeBounds<Frame>) -> &mut Self {
        let after = |frame: Frame| Frame::new(frame.get().saturating_add(1));
        self.start = match range.start_bound() {
            Bound::Included(&frame) => frame,
            Bound::Excluded(&frame) => after(frame),
            Bound::Unbounded => Frame::ZERO,
        };
        self.end = match range.end_bound() {
            Bound::Included(&frame) => Some(after(frame)),
            Bound::Excluded(&frame) => Some(frame),
            Bound::Unbounded => None,
        };
        self
    }

    /// Creates a processor for audio with the channels and sample rate of `input`.
    ///
    /// # Errors
    ///
    /// Returns [`SpecError`] if such audio cannot be converted with these options.
    ///
    /// # Examples
    ///
    /// A range that ends before it starts is refused:
    ///
    /// ```
    /// use tutti_buffers::{ChannelMap, SignalSpec};
    /// use tutti_export::{ProcessorOptions, SpecError};
    /// use tutti_units::{Frame, SampleRate};
    ///
    /// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
    /// let result = ProcessorOptions::new()
    ///     .range(Frame::new(10)..Frame::new(5))
    ///     .processor::<f32>(spec);
    /// assert!(matches!(result, Err(SpecError::InvalidRange { .. })));
    /// ```
    pub fn processor<F: RenderSample>(&self, input: SignalSpec) -> Result<Processor<F>, SpecError> {
        let output = SignalSpec::new(
            self.channels.unwrap_or(input.channels),
            self.sample_rate.unwrap_or(input.sample_rate),
        );
        let fold = Fold::between(&input.channels, &output.channels).map_err(SpecError::Channels)?;
        if let Some(end) = self.end
            && end < self.start
        {
            return Err(SpecError::InvalidRange {
                start: self.start,
                end,
            });
        }
        let unsupported_rates = SpecError::UnsupportedRates {
            input: input.sample_rate,
            output: output.sample_rate,
        };
        let ratio =
            Ratio::new(input.sample_rate, output.sample_rate).ok_or(unsupported_rates.clone())?;
        let resampler = if input.sample_rate == output.sample_rate {
            None
        } else {
            let resampler = Resampler::new(ratio, output.channels.channels());
            Some(resampler.ok_or(unsupported_rates)?)
        };
        Ok(Processor::new(
            input,
            output,
            fold,
            ratio,
            resampler,
            self.latency,
            self.start,
            self.end,
        ))
    }

    /// Converts a whole buffer.
    ///
    /// # Errors
    ///
    /// Returns [`ConvertError`] if the buffer cannot be converted with these options.
    ///
    /// # Examples
    ///
    /// See [`ProcessorOptions`] for an example.
    #[expect(
        clippy::missing_panics_doc,
        reason = "the processor returns the right channels"
    )]
    pub fn convert<F: RenderSample>(
        &self,
        audio: &AudioBuf<F>,
    ) -> Result<AudioBuf<F>, ConvertError> {
        let mut processor = self.processor(audio.spec())?;
        let output = processor.output_spec();
        let input_len = audio.frames().get();
        let output_len = processor.output_frames(Frame::new(input_len as u64)).get();
        let mut planes = PlanesBuf::new(output.channels.channels());
        planes.reserve(Samples::saturating_from(output_len));
        let same_channels = "the processor returns the channels of its output";
        for start in (0..input_len).step_by(FRAMES_PER_BLOCK) {
            let end = input_len.min(start + FRAMES_PER_BLOCK);
            let block = processor.process(audio.as_planes().slice(start..end))?;
            planes.append(block).expect(same_channels);
        }
        let block = processor.finish()?;
        planes.append(block.as_interleaved()).expect(same_channels);
        let origin = match self.channels {
            Some(_) => Origin::Stated,
            None => audio.origin(),
        };
        Ok(AudioBuf::from_parts(planes, output, origin).expect(same_channels))
    }
}
