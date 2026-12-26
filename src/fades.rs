//! Fades at the start and the end of a file.

use std::collections::VecDeque;

use tutti_buffers::ChannelCount;
use tutti_dsp_interpolation::FadeLaw;
use tutti_units::Samples;

/// The number of frames of the fade to write at a time.
const FRAMES_PER_BLOCK: usize = 1 << 14;

/// The length and the curve of a fade.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Fade {
    pub(crate) len: Samples,
    pub(crate) law: FadeLaw,
}

/// Fades the start of the audio.
#[derive(Debug)]
pub(crate) struct FadeIn {
    fade: Fade,
    channels: ChannelCount,
    /// The number of frames so far, up to the end of the fade.
    position: usize,
}

/// Fades the end of the audio. It keeps the frames of the fade until the audio ends.
#[derive(Debug)]
pub(crate) struct FadeOut {
    fade: Fade,
    channels: ChannelCount,
    samples: VecDeque<f64>,
}

impl FadeIn {
    pub(crate) fn new(fade: Fade, channels: ChannelCount) -> Self {
        Self {
            fade,
            channels,
            position: 0,
        }
    }

    pub(crate) fn process(&mut self, samples: &mut [f64]) {
        for frame in samples.chunks_exact_mut(self.channels.count()) {
            if self.position == self.fade.len.get() {
                break;
            }
            let position = Samples::new(self.position);
            let (_, gain) = self.fade.law.gains::<f64>(position, self.fade.len);
            frame.iter_mut().for_each(|sample| *sample *= gain);
            self.position += 1;
        }
    }
}

impl FadeOut {
    pub(crate) fn new(fade: Fade, channels: ChannelCount) -> Self {
        Self {
            fade,
            channels,
            samples: VecDeque::new(),
        }
    }

    /// Replaces `samples` by those that are before the fade, if the audio ends after them.
    pub(crate) fn process(&mut self, samples: &mut Vec<f64>) {
        self.samples.extend(samples.drain(..));
        let kept = self.fade.len.get().saturating_mul(self.channels.count());
        let complete = self.samples.len().saturating_sub(kept);
        samples.extend(self.samples.drain(..complete));
    }

    /// Fades the kept frames. If the audio is shorter than the fade, the fade has its length.
    pub(crate) fn finish(&mut self) {
        let channels = self.channels.count();
        let len = Samples::new(self.samples.len() / channels);
        for (index, sample) in self.samples.iter_mut().enumerate() {
            let position = Samples::new(index / channels);
            *sample *= self.fade.law.gains::<f64>(position, len).0;
        }
    }

    /// Replaces `samples` by the next kept frames. Returns `false` if there are none.
    pub(crate) fn take(&mut self, samples: &mut Vec<f64>) -> bool {
        let max = FRAMES_PER_BLOCK * self.channels.count();
        samples.clear();
        samples.extend(self.samples.drain(..max.min(self.samples.len())));
        !samples.is_empty()
    }
}
