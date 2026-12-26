//! The gain for a target level.

use tutti_units::Db;

use crate::{Levels, LoudnessError};

/// The highest gain in decibels. The loudest samples with it are still finite as `f32`.
pub(crate) const MAX_GAIN: f64 = 200.0;

/// A target level for files, from which the gain of an export is calculated.
///
/// *Normalizing* makes a file louder or quieter as a whole until it reaches a level. Without a
/// target [`loudness`](Self::loudness), the highest true peak reaches the maximum. With one, the
/// file gets that loudness, unless its peaks would pass the maximum.
///
/// Measure the audio with the channels and sample rate of the file, and give the gain of the
/// [`Adjustment`] to [`ExportOptions::gain`](crate::ExportOptions::gain).
///
/// # Examples
///
/// A sound whose peak is at half of full scale gets 6 dB of gain to reach 0 dB:
///
/// ```
/// use tutti_buffers::AudioBuf;
/// use tutti_export::{Levels, Normalization};
/// use tutti_units::{Db, SampleRate};
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.0f32, 0.5, 0.0]);
/// let levels = Levels::of(&audio)?;
/// let adjustment = Normalization::new(Db::new(0.0)).adjustment(&levels)?;
/// assert!((adjustment.gain.get() - 6.02).abs() < 0.01);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Exporting at -16 LUFS, with peaks of at most -1 dB:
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
/// let (_, report) = options.export(Cursor::new(Vec::new()), &audio)?;
/// assert_eq!(report.clipped_samples, 0);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Peaks of the file
///
/// The file can have peaks above the maximum, so the maximum should leave some space below 0 dB:
///
/// - **All files:** by the error of [`Levels::true_peak`].
/// - **Integers:** by the dither, which is 0.001 dB for 16 bits. It matters for 8 bits, with 0.1 dB
///   near full scale and more for quieter files.
/// - **Ogg Vorbis:** by the errors of the encoder. At the default quality they are often below 0.5
///   dB, but can be 1 to 3 dB for limited or clipped audio, and more than 4 dB at a low quality.
///   Measure the decoded file to know its peaks.
/// - **MP3:** by the errors of the encoder. At the default bit rate they are often below 0.5 dB,
///   but can be 1 to 2 dB for limited audio, and about 4 dB for clipped audio at a low bit rate.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Normalization {
    max_true_peak: Db,
    loudness: Option<Db>,
}

/// The change that a [`Normalization`] asks for, for one file or a group of files.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Adjustment {
    /// The gain for all files, for [`ExportOptions::gain`](crate::ExportOptions::gain).
    pub gain: Db,
    /// Whether the files are quieter than the target loudness, because the peaks would otherwise be
    /// too high. It is `false` without a target loudness.
    pub is_limited_by_peak: bool,
}

/// Why there is no gain for a [`Normalization`].
///
/// # Examples
///
/// Silence has no peak to raise:
///
/// ```
/// use tutti_buffers::AudioBuf;
/// use tutti_export::{Levels, Normalization, NormalizationError};
/// use tutti_units::{Db, SampleRate};
///
/// let silence = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.0f32; 100]);
/// let levels = Levels::of(&silence)?;
/// let result = Normalization::new(Db::new(-1.0)).adjustment(&levels);
/// assert_eq!(result, Err(NormalizationError::TooQuiet));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NormalizationError {
    /// The loudness is not known.
    #[error("the loudness is not known")]
    Loudness(#[from] LoudnessError),
    /// The audio is silent, or it needs a gain of more than 200 dB.
    #[error("the audio is too quiet")]
    TooQuiet,
}

impl Normalization {
    /// Creates a target where the highest true peak is `max_true_peak`, relative to full scale.
    ///
    /// See [`Normalization`] for an example.
    #[must_use]
    pub fn new(max_true_peak: Db) -> Self {
        Self {
            max_true_peak,
            loudness: None,
        }
    }

    /// Sets the target loudness in LUFS.
    ///
    /// The maximum peak is then only a limit: the gain is lower than for this loudness if the peaks
    /// would exceed it, and [`Adjustment::is_limited_by_peak`] says so.
    ///
    /// See [`Normalization`] for an example.
    #[must_use]
    pub fn loudness(mut self, loudness: Db) -> Self {
        self.loudness = Some(loudness);
        self
    }

    /// Returns the gain for one file.
    ///
    /// # Errors
    ///
    /// Returns [`NormalizationError::Loudness`] if there is a target loudness, but that of the file
    /// is not known, or [`NormalizationError::TooQuiet`] if the gain would be more than 200 dB.
    ///
    /// # Examples
    ///
    /// See [`Normalization`] for an example.
    pub fn adjustment(&self, levels: &Levels) -> Result<Adjustment, NormalizationError> {
        self.adjustment_for_group(levels, &[])
    }

    /// Returns one gain for a group of files, so that they keep their balance.
    ///
    /// The loudness is that of `whole`, and no peak of `whole` and `files` exceeds the maximum:
    ///
    /// - **A mix and its stems:** `whole` has the levels of the mix, and `files` those of the
    ///   stems.
    /// - **An album:** `whole` has the levels of all songs in one
    ///   [`Measurement`](crate::Measurement), one after the other, and `files` those of each song.
    ///   The songs need the same channels and sample rate. The levels of each song are necessary,
    ///   because its peaks at the start and end are different without the other songs.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`adjustment`](Self::adjustment), for the loudness of `whole` and the
    /// highest peak.
    ///
    /// # Examples
    ///
    /// The louder file of two sets the gain of both:
    ///
    /// ```
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{Levels, Normalization};
    /// use tutti_units::{Db, SampleRate};
    ///
    /// let levels = |peak: f32| {
    ///     Levels::of(&AudioBuf::from_mono(SampleRate::HZ_48000, &[0.0, peak, 0.0]))
    /// };
    /// let (quiet, loud) = (levels(0.25)?, levels(0.5)?);
    /// let normalization = Normalization::new(Db::new(0.0));
    /// let adjustment = normalization.adjustment_for_group(&quiet, &[loud])?;
    /// assert!((adjustment.gain.get() - 6.02).abs() < 0.01);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn adjustment_for_group(
        &self,
        whole: &Levels,
        files: &[Levels],
    ) -> Result<Adjustment, NormalizationError> {
        let peak = files
            .iter()
            .map(|levels| levels.true_peak.get())
            .fold(whole.true_peak.get(), f64::max);
        let max_gain = self.max_true_peak.get() - peak;
        let (gain, is_limited_by_peak) = match self.loudness {
            None => (max_gain, false),
            Some(loudness) => {
                let gain = loudness.get() - whole.integrated_loudness?.get();
                // A maximum that is not a number makes the gain invalid, which is an error of the
                // export.
                if gain > max_gain || max_gain.is_nan() {
                    (max_gain, true)
                } else {
                    (gain, false)
                }
            }
        };
        if gain > MAX_GAIN {
            return Err(NormalizationError::TooQuiet);
        }
        Ok(Adjustment {
            gain: Db::new(gain),
            is_limited_by_peak,
        })
    }
}
