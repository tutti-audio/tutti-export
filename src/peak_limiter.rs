//! A limiter without a delay.

use tutti_buffers::{Block, ChannelCount, Planes, PlanesMut, SignalSpec};
use tutti_dsp_dynamics::{Limiter, LimiterControls, LimiterSignals, Lookahead};
use tutti_dsp_interpolation::{Modulation, Offset};
use tutti_units::{Db, Seconds};

/// The time in which most of the gain comes back after a peak.
const RELEASE: Seconds = Seconds::new(0.1);
/// The largest absolute value of the maximum, and of the target of a normalization, in decibels.
pub(crate) const MAX_LEVEL: f64 = 200.0;

/// The highest sample rate. The limiter needs memory in proportion to the rate, and `SampleRate`
/// can be much higher than those of audio.
const MAX_RATE: f64 = 2_000_000.0;

/// Lowers the gain around peaks. The delay of the limiter is removed.
pub(crate) struct PeakLimiter {
    limiter: Limiter<f64>,
    channels: ChannelCount,
    latency: usize,
    /// The number of frames of the delay that are still to be removed.
    remaining_latency: usize,
    input: Vec<f64>,
    output: Vec<f64>,
    /// The signal for controls that do not change.
    zeros: Vec<f64>,
}

impl PeakLimiter {
    /// Returns whether a limiter supports the maximum.
    pub(crate) fn supports(max_true_peak: Db) -> bool {
        max_true_peak.get().abs() <= MAX_LEVEL
    }

    /// Creates a limiter, or returns `None` if it does not support the sample rate.
    pub(crate) fn new(spec: SignalSpec, max_true_peak: Db) -> Option<Self> {
        if spec.sample_rate.get() > MAX_RATE {
            return None;
        }
        let channels = spec.channels.channels();
        let mut limiter =
            Limiter::true_peak(channels, spec.sample_rate, Lookahead::DEFAULT).ok()?;
        // With the same threshold, audio below the maximum is not changed.
        limiter
            .retarget(&LimiterControls {
                threshold: max_true_peak,
                ceiling: max_true_peak,
                release: RELEASE,
            })
            .expect("the maximum is supported");
        let latency = limiter.latency().get().get();
        Some(Self {
            limiter,
            channels,
            latency,
            remaining_latency: latency,
            input: Vec::new(),
            output: Vec::new(),
            zeros: Vec::new(),
        })
    }

    /// Replaces the interleaved `samples` by those that are complete.
    pub(crate) fn process(&mut self, samples: &mut Vec<f64>) {
        let frames = samples.len() / self.channels.count();
        self.input.resize(samples.len(), 0.0);
        self.output.resize(samples.len(), 0.0);
        self.zeros.resize(frames, 0.0);
        PlanesMut::new(&mut self.input, self.channels)
            .expect("whole frames")
            .deinterleave_from(samples)
            .expect("the buffer has the size of `samples`");
        let input = Planes::new(&self.input, self.channels).expect("whole frames");
        let output = PlanesMut::new(&mut self.output, self.channels).expect("whole frames");
        let mut block = Block::new(input, output).expect("the buffers have the same size");
        let unchanged = Modulation {
            law: Offset::Linear,
            frames: self.zeros.as_slice(),
        };
        let signals = LimiterSignals {
            threshold: unchanged,
            ceiling: unchanged,
            release: unchanged,
        };
        self.limiter
            .process(signals, &mut block)
            .expect("the block has the channels of the limiter");
        let start = self.remaining_latency.min(frames);
        self.remaining_latency -= start;
        samples.truncate((frames - start) * self.channels.count());
        Planes::new(&self.output, self.channels)
            .expect("whole frames")
            .slice(start..frames)
            .interleave_into(samples)
            .expect("`samples` has the size of the complete frames");
    }

    /// Returns by how many decibels the gain was lowered at most.
    pub(crate) fn max_gain_reduction(&mut self) -> Db {
        self.limiter.take_deepest()
    }

    /// Appends silence to the interleaved `samples`, so that the next call of [`Self::process`]
    /// returns the rest.
    pub(crate) fn append_silence(&self, samples: &mut Vec<f64>) {
        samples.resize(samples.len() + self.latency * self.channels.count(), 0.0);
    }
}
