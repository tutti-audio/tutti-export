//! The sound after the end of a song, cut to what belongs in the file.

use std::fmt;

use tutti_buffers::{Planes, PlanesBuf, Sample, SignalSpec};
use tutti_units::{Frame, Samples, Seconds};

use crate::processor::find_invalid_sample;
use crate::{ExportTail, ProcessError, RenderSample};

/// The default of [`TailTrimmer::max_silence`].
const DEFAULT_MAX_SILENCE: Seconds = Seconds::new(2.0);

/// Takes the sound that rings on after the end of a song, such as that of a reverb, and drops what
/// does not belong in the file.
///
/// That sound is the *tail*, and an [`ExportTail`] says how much of it the file gets. After the
/// last frame of the song, render more blocks and pass each to [`process`](Self::process), which
/// returns the frames that belong in the file. Stop when [`is_finished`](Self::is_finished) returns
/// `true`.
///
/// With [`ExportTail::UntilQuiet`], the tail ends after the last frame that is louder than the
/// threshold. This frame is only known after enough silence, so quiet frames are kept until a loud
/// one follows, and left out if none does. The size of the blocks does not change the result. The
/// other modes return the frames of the block as they are, without a copy.
///
/// # Examples
///
/// A song of 1000 frames, and then a sound that fades away:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::{ExportOptions, ExportTail, TailTrimmer, WavOptions, WavSampleFormat};
/// use tutti_units::{Db, Frame, SampleRate, Seconds};
///
/// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
/// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::F32));
/// let mut exporter = options.create::<_, f32>(Cursor::new(Vec::new()), spec)?;
/// exporter.write(Planes::mono(&[0.5; 1000]))?; // the song
///
/// let mut level = 0.5;
/// let tail = ExportTail::UntilQuiet {
///     below: Db::new(-90.0),
///     max_length: Seconds::new(30.0),
/// };
/// let mut trimmer = TailTrimmer::new(spec, tail);
/// while !trimmer.is_finished() {
///     // The next block of the render, which decays.
///     let block = [(); 512].map(|()| {
///         level *= 0.99;
///         level
///     });
///     exporter.write(trimmer.process(Planes::mono(&block))?)?;
/// }
/// let (_, report) = exporter.finish()?;
/// // 962 frames of the tail are louder than -90 dB.
/// assert_eq!(report.output_frames, Frame::new(1000 + 962));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Long silences
///
/// A sound that returns after [`max_silence`](Self::max_silence) quiet frames or more is lost, such
/// as that of a very long echo.
///
/// # Latency and ranges
///
/// With a [latency](crate::Render::latency), the song ends that many frames later in the render.
/// Pass the exporter all frames up to there, and only the ones after them to the trimmer. The
/// [range](crate::Render::range) of the exporter must have no end.
#[must_use = "a trimmer does nothing until audio is passed to it"]
#[derive(Clone)]
pub struct TailTrimmer<F: RenderSample> {
    spec: SignalSpec,
    /// Whether the end is where the sound gets quiet. Otherwise it is after `max_len` frames.
    until_quiet: bool,
    /// The largest value of a quiet sample.
    threshold: F,
    max_silence: Samples,
    max_len: Samples,
    /// The number of frames so far.
    position: u64,
    /// The number of quiet frames since the last loud one.
    silence: usize,
    /// The quiet frames since the last loud one.
    kept: PlanesBuf<F>,
    /// The frames that `process` returns.
    returned: PlanesBuf<F>,
    has_ended: bool,
}

impl<F: RenderSample> TailTrimmer<F> {
    /// Creates a trimmer for audio with the channels and sample rate of `spec`.
    ///
    /// A frame is quiet if no channel of it is louder than the threshold of `tail`. The level is
    /// that of the render, before the exporter changes its gain.
    ///
    /// See [`TailTrimmer`] and [`ExportTail`] for examples.
    pub fn new(spec: SignalSpec, tail: ExportTail) -> Self {
        let channels = spec.channels.channels();
        let (until_quiet, threshold, length) = match tail {
            ExportTail::Cut => (false, F::ZERO, Seconds::new(0.0)),
            ExportTail::Length(length) => (false, F::ZERO, length),
            ExportTail::UntilQuiet { below, max_length } => {
                let threshold = <F as Sample>::from_f64(below.to_amplitude().get());
                (true, threshold, max_length)
            }
        };
        Self {
            spec,
            until_quiet,
            threshold,
            max_silence: DEFAULT_MAX_SILENCE.to_samples(spec.sample_rate),
            max_len: length.to_samples(spec.sample_rate),
            position: 0,
            silence: 0,
            kept: PlanesBuf::new(channels),
            returned: PlanesBuf::new(channels),
            has_ended: false,
        }
    }

    /// Sets the number of quiet frames in a row that end the tail. The default is 2 seconds.
    ///
    /// It must be longer than the longest echo. Zero is the same as one. Set it before the first
    /// block. It only matters with [`ExportTail::UntilQuiet`].
    ///
    /// # Examples
    ///
    /// With three quiet frames allowed, a sound that returns after three is lost:
    ///
    /// ```
    /// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
    /// use tutti_export::{ExportTail, TailTrimmer};
    /// use tutti_units::{Db, SampleRate, Samples, Seconds};
    ///
    /// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
    /// let tail = ExportTail::UntilQuiet {
    ///     below: Db::new(-90.0),
    ///     max_length: Seconds::new(1.0),
    /// };
    /// let mut trimmer = TailTrimmer::<f32>::new(spec, tail).max_silence(Samples::new(3));
    /// // Loud, two quiet (kept), loud, three quiet (the end), loud (too late).
    /// let block = [0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.5];
    /// let kept = trimmer.process(Planes::mono(&block))?;
    /// assert_eq!(kept.plane(0), [0.5, 0.0, 0.0, 0.5]);
    /// assert!(trimmer.is_finished());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn max_silence(mut self, max_silence: Samples) -> Self {
        self.max_silence = max_silence;
        self
    }

    /// Returns whether the tail has ended. More audio does not change it.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.has_ended || self.position >= self.max_len.get() as u64
    }

    /// Passes the next block, and returns the frames that are now known to belong in the file.
    ///
    /// Their number differs between calls. It can be zero, or more than the length of the block.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::ChannelCountMismatch`] if `block` has the wrong number of channels.
    /// With [`ExportTail::UntilQuiet`] it returns [`ProcessError::InvalidSample`] if a sample is
    /// not a number or too large, also after the end of the tail; the other modes do not read the
    /// samples, which the exporter checks. After an error the block is ignored.
    ///
    /// # Examples
    ///
    /// See [`TailTrimmer`] for an example.
    #[expect(
        clippy::missing_panics_doc,
        reason = "all blocks have the same channels"
    )]
    pub fn process<'a>(&'a mut self, block: Planes<'a, F>) -> Result<Planes<'a, F>, ProcessError> {
        let expected = self.spec.channels.channels();
        if block.channels() != expected {
            return Err(ProcessError::ChannelCountMismatch {
                expected,
                found: block.channels(),
            });
        }
        let remaining = (self.max_len.get() as u64).saturating_sub(self.position);
        let frames = usize::try_from(remaining).unwrap_or(usize::MAX);
        let frames = frames.min(block.frames().get());
        if !self.until_quiet {
            self.position += frames as u64;
            return Ok(block.slice(..frames));
        }
        if let Some((frame, channel)) = find_invalid_sample(&block) {
            return Err(ProcessError::InvalidSample {
                frame: Frame::new(self.position + frame as u64),
                channel,
            });
        }
        self.returned = PlanesBuf::new(expected);
        if self.is_finished() {
            return Ok(self.returned.as_planes());
        }

        // One past the last loud frame of the block.
        let mut loud_end = 0;
        for frame in 0..frames {
            if block
                .iter()
                .any(|plane| plane[frame].abs() > self.threshold)
            {
                loud_end = frame + 1;
                self.silence = 0;
            } else {
                self.silence += 1;
                if self.silence >= self.max_silence.get() {
                    self.has_ended = true;
                    break;
                }
            }
        }
        self.position += frames as u64;
        self.has_ended |= self.position >= self.max_len.get() as u64;

        let same_channels = "the buffers have the channels of the block";
        if loud_end > 0 {
            std::mem::swap(&mut self.kept, &mut self.returned);
            let loud = block.slice(..loud_end);
            self.returned.append_planes(loud).expect(same_channels);
        }
        if self.is_finished() {
            self.kept = PlanesBuf::new(expected);
        } else {
            let quiet = block.slice(loud_end..frames);
            self.kept.append_planes(quiet).expect(same_channels);
        }
        Ok(self.returned.as_planes())
    }
}

impl<F: RenderSample> fmt::Debug for TailTrimmer<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TailTrimmer")
            .field("spec", &self.spec)
            .field("until_quiet", &self.until_quiet)
            .field("threshold", &self.threshold)
            .field("max_silence", &self.max_silence)
            .field("max_len", &self.max_len)
            .field("position", &self.position)
            .field("silence", &self.silence)
            .field("is_finished", &self.is_finished())
            .finish_non_exhaustive()
    }
}
