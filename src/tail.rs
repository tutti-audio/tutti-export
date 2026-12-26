//! The sound after the end of a range.

use std::fmt;

use tutti_buffers::{Planes, PlanesBuf, Sample, SignalSpec};
use tutti_units::{Db, Frame, Samples, Seconds};

use crate::processor::find_invalid_sample;
use crate::{ProcessError, RenderSample};

/// The default of [`Tail::max_silence`].
const DEFAULT_MAX_SILENCE: Seconds = Seconds::new(2.0);

/// The default of [`Tail::max_len`].
const DEFAULT_MAX_LEN: Seconds = Seconds::new(30.0);

/// Finds the end of the sound that rings on after the end of a song, such as that of a reverb.
///
/// That sound is the *tail*. After the last frame of the song, render more blocks and pass each to
/// [`process`](Self::process), which returns the frames that belong in the file. Stop when
/// [`is_finished`](Self::is_finished) returns `true`.
///
/// The tail ends after the last frame that is louder than a threshold. This frame is only known
/// after enough silence, so quiet frames are kept until a loud one follows, and left out if none
/// does. The size of the blocks does not change the result.
///
/// # Examples
///
/// A song of 1000 frames, and then a sound that fades away:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::{ExportOptions, Tail, WavOptions, WavSampleFormat};
/// use tutti_units::{Db, Frame, SampleRate};
///
/// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
/// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::F32));
/// let mut exporter = options.create::<_, f32>(Cursor::new(Vec::new()), spec)?;
/// exporter.write(Planes::mono(&[0.5; 1000]))?; // the song
///
/// let mut level = 0.5;
/// let mut tail = Tail::new(spec, Db::new(-90.0));
/// while !tail.is_finished() {
///     // The next block of the render, which decays.
///     let block = [(); 512].map(|()| {
///         level *= 0.99;
///         level
///     });
///     exporter.write(tail.process(Planes::mono(&block))?)?;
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
/// With a [latency](crate::ExportOptions::latency), the song ends that many frames later in the
/// render. Pass the exporter all frames up to there, and only the ones after them to the tail. The
/// [range](crate::ExportOptions::range) of the exporter must have no end.
#[must_use = "a tail does nothing until audio is passed to it"]
#[derive(Clone)]
pub struct Tail<F: RenderSample> {
    spec: SignalSpec,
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

impl<F: RenderSample> Tail<F> {
    /// Creates a tail for audio with the channels and sample rate of `spec`.
    ///
    /// A frame is quiet if no channel of it is louder than `threshold`, relative to full scale. -90
    /// dB is about the smallest level of a file with 16 bits. With negative infinity, only samples
    /// of zero are quiet. The level is that of the render, before the exporter changes its gain.
    ///
    /// See [`Tail`] for an example.
    pub fn new(spec: SignalSpec, threshold: Db) -> Self {
        let channels = spec.channels.channels();
        Self {
            spec,
            threshold: <F as Sample>::from_f64(threshold.to_amplitude().get()),
            max_silence: DEFAULT_MAX_SILENCE.to_samples(spec.sample_rate),
            max_len: DEFAULT_MAX_LEN.to_samples(spec.sample_rate),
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
    /// block.
    ///
    /// # Examples
    ///
    /// With three quiet frames allowed, a sound that returns after three is lost:
    ///
    /// ```
    /// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
    /// use tutti_export::Tail;
    /// use tutti_units::{Db, SampleRate, Samples};
    ///
    /// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
    /// let mut tail = Tail::<f32>::new(spec, Db::new(-90.0)).max_silence(Samples::new(3));
    /// // Loud, two quiet (kept), loud, three quiet (the end), loud (too late).
    /// let block = [0.5, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.5];
    /// let kept = tail.process(Planes::mono(&block))?;
    /// assert_eq!(kept.plane(0), [0.5, 0.0, 0.0, 0.5]);
    /// assert!(tail.is_finished());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn max_silence(mut self, max_silence: Samples) -> Self {
        self.max_silence = max_silence;
        self
    }

    /// Sets the number of frames after which the tail ends although it is still loud. The default
    /// is 30 seconds.
    ///
    /// A short [fade](crate::ExportOptions::fade_out) avoids a click there. The exporter fades the
    /// end of every file, so also that of a tail that ends in silence, or of the song if the tail
    /// is empty.
    ///
    /// Set it before the first block.
    ///
    /// # Examples
    ///
    /// A sound that never gets quiet is cut after four frames:
    ///
    /// ```
    /// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
    /// use tutti_export::Tail;
    /// use tutti_units::{Db, SampleRate, Samples};
    ///
    /// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
    /// let mut tail = Tail::<f32>::new(spec, Db::new(-90.0)).max_len(Samples::new(4));
    /// let kept = tail.process(Planes::mono(&[0.5; 10]))?;
    /// assert_eq!(kept.plane(0).len(), 4);
    /// assert!(tail.is_finished());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn max_len(mut self, max_len: Samples) -> Self {
        self.max_len = max_len;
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
    /// Returns [`ProcessError::ChannelCountMismatch`] if `block` has the wrong number of channels,
    /// or [`ProcessError::InvalidSample`] if a sample is not a number or too large, also after the
    /// end of the tail. The block is then ignored.
    ///
    /// # Examples
    ///
    /// See [`Tail`] for an example.
    #[expect(
        clippy::missing_panics_doc,
        reason = "all blocks have the same channels"
    )]
    pub fn process(&mut self, block: Planes<'_, F>) -> Result<Planes<'_, F>, ProcessError> {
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
        self.returned = PlanesBuf::new(expected);
        if self.is_finished() {
            return Ok(self.returned.as_planes());
        }

        let remaining = self.max_len.get() as u64 - self.position;
        let frames = usize::try_from(remaining).unwrap_or(usize::MAX);
        let frames = frames.min(block.frames().get());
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

impl<F: RenderSample> fmt::Debug for Tail<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Tail")
            .field("spec", &self.spec)
            .field("threshold", &self.threshold)
            .field("max_silence", &self.max_silence)
            .field("max_len", &self.max_len)
            .field("position", &self.position)
            .field("silence", &self.silence)
            .field("is_finished", &self.is_finished())
            .finish_non_exhaustive()
    }
}
