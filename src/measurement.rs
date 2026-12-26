//! Measurement of loudness and peaks.

use tutti_buffers::{AudioBuf, Interleaved, Planes, PlanesBuf, SignalSpec};
use tutti_dsp_dynamics::{LoudnessMeter, TruePeakMeter, channel_weights};
use tutti_units::{Amplitude, Db, Frame, SampleRate};

use crate::processor::find_invalid_sample;
use crate::{ProcessError, RenderSample};

/// The number of frames after which the filter of the true peak has returned all of its input.
const PEAK_FILTER_DELAY: usize = 11;

/// Measures the loudness and the peak of audio in blocks.
///
/// [`Levels::of`] measures a buffer.
///
/// The loudness is the integrated one of ITU-R BS.1770-5, in LUFS, and the peak is the true peak, in
/// dB relative to full scale. The audio is passed in blocks of any size, which does not change the
/// result.
///
/// Measure the audio with the channels and sample rate of the file, because their conversion changes
/// both numbers. [`ProcessorOptions`](crate::ProcessorOptions) converts audio without a file.
///
/// # Examples
///
/// Export at -16 LUFS, with peaks of at most -1 dB:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::{ExportOptions, Levels, Normalization, WavOptions, WavSampleFormat};
/// use tutti_units::{Db, SampleRate};
///
/// let samples: Vec<f32> = (0..48_000).map(|index| (index as f32 * 0.1).sin() * 0.01).collect();
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &samples);
///
/// let levels = Levels::of(&audio)?;
/// let normalization = Normalization::new(Db::new(-1.0)).loudness(Db::new(-16.0));
/// let adjustment = normalization.adjustment(&levels)?;
/// assert!(!adjustment.is_limited_by_peak);
///
/// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
/// options.gain(adjustment.gain);
/// let (file, report) = options.export(Cursor::new(Vec::new()), &audio)?;
/// assert_eq!(report.clipped_samples, 0);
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

/// The loudness and peak of audio.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Levels {
    /// The integrated loudness of ITU-R BS.1770-5 in LUFS, or why it is not known.
    pub integrated_loudness: Result<Db, LoudnessError>,
    /// The highest level between or at the samples of any channel, relative to full scale. It is
    /// negative infinity for silence.
    ///
    /// It is measured with 4 times the sample rate, as in ITU-R BS.1770-5. The error is less than
    /// 0.7 dB for a tone. Dense audio, such as clipped noise, can have peaks that are more than 1 dB
    /// higher.
    pub true_peak: Db,
}

/// Audio has no loudness that can be measured.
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
    pub fn of<F: RenderSample>(audio: &AudioBuf<F>) -> Result<Self, ProcessError> {
        let mut measurement = Measurement::new(audio.spec());
        measurement.write(audio.as_planes())?;
        Ok(measurement.finish())
    }
}

impl<F: RenderSample> Measurement<F> {
    /// Creates a measurement of audio with the channels and sample rate of `spec`.
    ///
    /// The peak can be measured for all audio. If the loudness cannot, [`Levels::integrated_loudness`] is an
    /// error.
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
    /// Returns [`ProcessError::ChannelCountMismatch`] if `block` has the wrong number of channels, or
    /// [`ProcessError::InvalidSample`] if a sample is not a number or too large. The block is then
    /// not measured.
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
    /// # Errors
    ///
    /// Returns the errors of [`write`](Self::write).
    pub fn write_interleaved(&mut self, block: Interleaved<'_, F>) -> Result<(), ProcessError> {
        self.write(PlanesBuf::from_interleaved(block).as_planes())
    }

    /// Returns the levels of all blocks.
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
