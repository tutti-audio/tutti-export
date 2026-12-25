//! Conversion of the sample rate of a stream of blocks.

use rubato::{Fft, FixedSync, Resampler as _, WindowFunction};
use tutti_buffers::{ChannelCount, Interleaved, InterleavedMut};
use tutti_units::SampleRate;

use crate::RenderSample;

/// The minimum number of frames in a block at the lower of the two rates. Longer blocks have a
/// steeper filter.
const MIN_BLOCK_LEN: usize = 4096;
/// The maximum number of frames in a block at either rate.
const MAX_BLOCK_LEN: usize = 1 << 22;
/// The maximum number of samples of all channels in a block at either rate.
const MAX_SAMPLES_PER_BLOCK: usize = 1 << 26;

/// Two sample rates as a fraction in lowest terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ratio {
    input: usize,
    output: usize,
}

impl Ratio {
    /// Returns `None` if a rate is not a whole number of hertz.
    pub(crate) fn new(input: SampleRate, output: SampleRate) -> Option<Self> {
        if input == output {
            return Some(Self {
                input: 1,
                output: 1,
            });
        }
        let (input, output) = (whole_hertz(input)?, whole_hertz(output)?);
        let divisor = greatest_common_divisor(input, output);
        Some(Self {
            input: input / divisor,
            output: output / divisor,
        })
    }

    /// Returns whether the rates are different.
    pub(crate) fn changes_rate(self) -> bool {
        self.input != self.output
    }

    /// Returns the first frame of the output that is not before `frame` of the input.
    pub(crate) fn output_position(self, frame: u64) -> u64 {
        let position = (u128::from(frame) * self.output as u128).div_ceil(self.input as u128);
        u64::try_from(position).unwrap_or(u64::MAX)
    }
}

fn whole_hertz(rate: SampleRate) -> Option<usize> {
    let hertz = rate.get();
    (hertz.fract() == 0.0 && hertz <= f64::from(u32::MAX)).then_some(hertz as usize)
}

fn greatest_common_divisor(mut first: usize, mut second: usize) -> usize {
    while second != 0 {
        (first, second) = (second, first % second);
    }
    first
}

/// Resamples interleaved frames, without a delay between the input and the output.
pub(crate) struct Resampler<F: RenderSample> {
    fft: Fft<F>,
    channels: ChannelCount,
    /// The block of input frames that is being filled.
    input: Vec<F>,
    /// The number of samples in `input`.
    input_len: usize,
    output: Vec<F>,
    /// The number of samples still to be removed from the start of the output, which are the delay.
    delay_len: usize,
}

impl<F: RenderSample> Resampler<F> {
    /// Returns `None` if there is no block of a reasonable size for `ratio` and `channels`.
    pub(crate) fn new(ratio: Ratio, channels: ChannelCount) -> Option<Self> {
        // With an even number of repetitions, the delay of half a block is a whole number of frames.
        let repetitions = MIN_BLOCK_LEN
            .div_ceil(ratio.input.min(ratio.output))
            .next_multiple_of(2);
        let input_frames = repetitions.checked_mul(ratio.input)?;
        let output_frames = repetitions.checked_mul(ratio.output)?;
        let block_len = input_frames.max(output_frames);
        let samples = block_len.checked_mul(channels.count())?;
        if block_len > MAX_BLOCK_LEN || samples > MAX_SAMPLES_PER_BLOCK {
            return None;
        }
        let fft = Fft::new_custom(
            ratio.input,
            ratio.output,
            input_frames,
            1,
            channels.count(),
            WindowFunction::BlackmanHarris2,
            FixedSync::Both,
        )
        .ok()?;
        Some(Self {
            input: vec![F::default(); input_frames * channels.count()],
            input_len: 0,
            output: vec![F::default(); output_frames * channels.count()],
            delay_len: fft.output_delay() * channels.count(),
            fft,
            channels,
        })
    }

    /// Returns the number of input frames after which the first `output_frames` frames of the output
    /// are complete. [`u64::MAX`] stands for all larger numbers.
    pub(crate) fn needed_frames(&self, output_frames: u64) -> u64 {
        if output_frames == u64::MAX {
            return u64::MAX;
        }
        let channels = self.channels.count() as u64;
        let delay = self.fft.output_delay() as u64;
        let blocks = output_frames
            .saturating_add(delay)
            .div_ceil(self.output.len() as u64 / channels);
        blocks.saturating_mul(self.input.len() as u64 / channels)
    }

    /// Resamples `samples` and appends all complete blocks to `output`.
    pub(crate) fn process(&mut self, mut samples: &[F], output: &mut Vec<F>) {
        while !samples.is_empty() {
            let free = &mut self.input[self.input_len..];
            let (block, rest) = samples.split_at(samples.len().min(free.len()));
            free[..block.len()].copy_from_slice(block);
            self.input_len += block.len();
            samples = rest;
            if self.input_len == self.input.len() {
                self.process_block(output);
            }
        }
    }

    /// Resamples the current block, followed by silence if it is not complete.
    pub(crate) fn process_block(&mut self, output: &mut Vec<F>) {
        self.input[self.input_len..].fill(F::default());
        self.input_len = 0;
        let input =
            Interleaved::new(&self.input, self.channels).expect("the block has all channels");
        let mut block = InterleavedMut::new(&mut self.output, self.channels)
            .expect("the block has all channels");
        self.fft
            .process_into_buffer(&input, &mut block, None)
            .expect("the blocks have the size of the resampler");
        let delay_len = self.delay_len.min(self.output.len());
        self.delay_len -= delay_len;
        output.extend_from_slice(&self.output[delay_len..]);
    }
}
