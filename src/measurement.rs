//! Measurement of loudness and peaks.

use tutti_buffers::{AudioBuf, Interleaved, Planes, PlanesBuf, SignalSpec};
use tutti_dsp_dynamics::{LoudnessMeter, TruePeakMeter, channel_weights};
use tutti_units::{Amplitude, Db, Frame, SampleRate};

use crate::processor::find_invalid_sample;
use crate::{ProcessError, RenderSample};

/// The number of frames after which the filter of the true peak has returned all of its input.
const PEAK_FILTER_DELAY: usize = 11;

/// Measures the loudness and the peak of audio that arrives in blocks.
///
/// *Loudness* is how loud the whole piece sounds, in LUFS (decibels relative to full scale,
/// weighted for hearing). The *true peak* is the highest level, also between two samples, in dB
/// relative to full scale. Both follow ITU-R BS.1770-5, and the loudness is the integrated one.
///
/// [`Levels::of`] measures a buffer in one call. Use this type for audio that is too long for one
/// buffer. The blocks can have any size, which does not change the result.
///
/// Measure the audio with the channels and sample rate of the file, because their conversion
/// changes both numbers. [`ProcessorOptions`](crate::ProcessorOptions) converts audio without a
/// file.
///
/// # Examples
///
/// One second of a tone at half of full scale, in blocks:
///
/// ```
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::Measurement;
/// use tutti_units::SampleRate;
///
/// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
/// let mut measurement = Measurement::<f32>::new(spec);
/// let tone: Vec<f32> = (0..48_000)
///     .map(|n| (std::f32::consts::TAU * 997.0 * n as f32 / 48_000.0).sin() * 0.5)
///     .collect();
/// for block in tone.chunks(512) {
///     measurement.write(Planes::mono(block))?;
/// }
/// let levels = measurement.finish();
/// // Half of full scale is -6 dB.
/// assert!((levels.true_peak.get() + 6.02).abs() < 0.1);
/// // A 997 Hz tone at full scale has -3.01 LUFS, so this one has 6 less.
/// assert!((levels.integrated_loudness?.get() + 9.03).abs() < 0.1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
#[must_use = "a measurement does nothing until audio is passed to it"]
pub struct Measurement<F: RenderSample> {
    spec: SignalSpec,
    loudness: Result<LoudnessMeter<F>, LoudnessError>,
    true_peak: TruePeakMeter<F>,
    sample_peak: F,
    position: u64,
}

/// The loudness and the peak of audio.
///
/// # Examples
///
/// A sound that is too short has a peak but no loudness:
///
/// ```
/// use tutti_buffers::AudioBuf;
/// use tutti_export::{Levels, LoudnessError};
/// use tutti_units::SampleRate;
///
/// let click = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.0f32, 1.0, 0.0]);
/// let levels = Levels::of(&click)?;
/// assert!(levels.true_peak.get() > -0.1);
/// assert_eq!(levels.integrated_loudness, Err(LoudnessError::TooShort));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Levels {
    /// The loudness of the whole audio in LUFS, as integrated loudness of ITU-R BS.1770-5, or why
    /// it is not known.
    pub integrated_loudness: Result<Db, LoudnessError>,
    /// The highest level at or between the samples of any channel, relative to full scale. It is
    /// negative infinity for silence.
    ///
    /// It is measured with 4 times the sample rate, as in ITU-R BS.1770-5. The error is less than
    /// 0.7 dB for a tone. Dense audio, such as clipped noise, can have peaks that are more than 1
    /// dB higher.
    pub true_peak: Db,
}

/// Why audio has no loudness that can be measured.
///
/// See [`Levels`] for an example.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LoudnessError {
    /// The audio is shorter than 0.4 seconds.
    #[error("the audio is shorter than 0.4 seconds")]
    TooShort,
    /// No part of the audio is louder than -70 LUFS.
    #[error("the audio is not louder than -70 LUFS")]
    TooQuiet,
    /// The channels are not the speakers of a common layout, so their weights are not known.
    #[error("the channels are not the speakers of a common layout")]
    UnknownSpeakers,
    /// The sample rate is lower than about 3400 Hz.
    #[error("the sample rate is too low to measure loudness")]
    UnsupportedRate,
}

impl Levels {
    /// Measures a whole buffer.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::InvalidSample`] if a sample is not a number or too large.
    ///
    /// # Examples
    ///
    /// See [`Levels`] for an example.
    pub fn of<F: RenderSample>(audio: &AudioBuf<F>) -> Result<Self, ProcessError> {
        let mut measurement = Measurement::new(audio.spec());
        measurement.write(audio.as_planes())?;
        Ok(measurement.finish())
    }
}

impl<F: RenderSample> Measurement<F> {
    /// Creates a measurement of audio with the channels and sample rate of `spec`.
    ///
    /// The peak can be measured for all audio. If the loudness cannot,
    /// [`Levels::integrated_loudness`] is an error.
    ///
    /// See [`Measurement`] for an example.
    pub fn new(spec: SignalSpec) -> Self {
        let loudness = channel_weights(&spec.channels)
            .map_err(|_| LoudnessError::UnknownSpeakers)
            .and_then(|weights| {
                LoudnessMeter::new(spec.sample_rate, &weights)
                    .map_err(|_| LoudnessError::UnsupportedRate)
            });
        Self {
            spec,
            loudness,
            true_peak: TruePeakMeter::new(spec.channels.channels()),
            sample_peak: F::ZERO,
            position: 0,
        }
    }

    /// Measures the next block.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::ChannelCountMismatch`] if `block` has the wrong number of channels,
    /// or [`ProcessError::InvalidSample`] if a sample is not a number or too large. The block is
    /// then not measured.
    ///
    /// # Examples
    ///
    /// See [`Measurement`] for an example.
    pub fn write(&mut self, block: Planes<'_, F>) -> Result<(), ProcessError> {
        let expected = self.spec.channels.channels();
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
        self.position += block.frames().get() as u64;
        // The filter of the true peak returns less than the peak of a single loud sample.
        self.sample_peak = block
            .iter()
            .flatten()
            .fold(self.sample_peak, |peak, sample| peak.max(sample.abs()));
        self.measure(block);
        Ok(())
    }

    /// Measures the next block of interleaved audio, such as that of a
    /// [`Processor`](crate::Processor).
    ///
    /// In *interleaved* audio the samples of one frame are next to each other: left, right, left,
    /// right.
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
    /// use tutti_buffers::{ChannelCount, ChannelMap, Interleaved, SignalSpec};
    /// use tutti_export::Measurement;
    /// use tutti_units::SampleRate;
    ///
    /// let spec = SignalSpec::new(ChannelMap::STEREO, SampleRate::HZ_48000);
    /// let mut measurement = Measurement::<f32>::new(spec);
    /// // Left 0.0, right 1.0, left 0.0, right 0.0.
    /// let block = [0.0, 1.0, 0.0, 0.0];
    /// measurement.write_interleaved(Interleaved::new(&block, ChannelCount::STEREO)?)?;
    /// assert!(measurement.finish().true_peak.get() > -0.1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn write_interleaved(&mut self, block: Interleaved<'_, F>) -> Result<(), ProcessError> {
        self.write(PlanesBuf::from_interleaved(block).as_planes())
    }

    /// Returns the levels of all blocks.
    ///
    /// See [`Measurement`] for an example.
    #[must_use]
    #[expect(clippy::missing_panics_doc, reason = "the silence has all channels")]
    pub fn finish(mut self) -> Levels {
        // The peak between the last samples is only known after the delay of its filter. The silence
        // does not count for the loudness.
        let channels = self.spec.channels.channels();
        let silence = vec![F::ZERO; PEAK_FILTER_DELAY * channels.count()];
        let silence = Planes::new(&silence, channels).expect("the silence has all channels");
        self.true_peak
            .process(&silence)
            .expect("the silence has the channels of the audio");
        let loudness = self.loudness.and_then(|meter| {
            let error = if self.position < min_frames(self.spec.sample_rate) {
                LoudnessError::TooShort
            } else {
                LoudnessError::TooQuiet
            };
            meter.integrated().ok_or(error)
        });
        let sample_peak = Db::from_amplitude(Amplitude::clamped(self.sample_peak.to_f64()));
        let true_peak = self.true_peak.peak();
        Levels {
            integrated_loudness: loudness,
            true_peak: if sample_peak > true_peak {
                sample_peak
            } else {
                true_peak
            },
        }
    }

    fn measure(&mut self, block: Planes<'_, F>) {
        let same_channels = "the block has the channels of the audio";
        if let Ok(meter) = &mut self.loudness {
            meter.process(&block).expect(same_channels);
        }
        self.true_peak.process(&block).expect(same_channels);
    }
}

/// Returns the length of the first block that the loudness meter measures, 4 steps of 0.1 seconds.
fn min_frames(rate: SampleRate) -> u64 {
    4 * (rate.get() / 10.0).round() as u64
}
