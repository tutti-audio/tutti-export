//! Positions of the input in the file.

use std::ops::Range;

use tutti_units::{Frame, Samples};

use crate::resampler::Ratio;
use crate::{AiffOptions, Format, WavOptions};

/// The highest position that most metadata can have, which is stored in 32 bits.
const MAX_POSITION: u64 = u32::MAX as u64;

/// Converts positions of the input, without its latency, to positions in the file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Positions {
    pub(crate) ratio: Ratio,
    /// The first frame in the file, and the one after the last if it is known.
    pub(crate) start: u64,
    pub(crate) end: Option<u64>,
    /// Whether the end was not known before the audio was written. An error would then be too late, so
    /// positions that the file cannot store are left out.
    pub(crate) is_open: bool,
}

/// The numbers of markers and loops that are not in the file.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Omitted {
    pub(crate) markers: usize,
    pub(crate) loops: usize,
}

impl Positions {
    /// Returns the position in the file of a frame that is not before the start.
    fn position(self, frame: u64) -> u64 {
        self.ratio.output_position(frame) - self.ratio.output_position(self.start)
    }

    /// Returns the length of a fade in the file. `FadeLaw` does not support `usize::MAX` frames.
    pub(crate) fn fade_len(self, len: Samples) -> Samples {
        let len = self.ratio.output_position(len.get() as u64);
        Samples::new(
            usize::try_from(len)
                .unwrap_or(usize::MAX)
                .min(usize::MAX - 1),
        )
    }

    /// Returns the part of a region that is in the file, or `None` if there is none. A region without
    /// frames can also be at the end of the file.
    fn region(self, position: Frame, len: Samples, max: u64) -> Option<(Frame, Samples)> {
        let start = position.get();
        let end = start.saturating_add(len.get() as u64);
        let is_outside = if len == Samples::ZERO {
            start < self.start || self.end.is_some_and(|last| start > last)
        } else {
            end <= self.start || self.end.is_some_and(|last| start >= last)
        };
        if is_outside {
            return None;
        }
        let start = self.position(start.max(self.start));
        let mut len = self.position(self.end.map_or(end, |last| end.min(last))) - start;
        if self.is_open {
            if start > max {
                return None;
            }
            len = len.min(MAX_POSITION);
        }
        let len = usize::try_from(len).unwrap_or(usize::MAX);
        Some((Frame::new(start), Samples::new(len)))
    }

    /// Converts the frames of a loop. Returns `false` if some of them are not in the file.
    fn convert_loop(self, frames: &mut Range<Frame>) -> bool {
        let (start, end) = (frames.start.get(), frames.end.get());
        if start >= end {
            // The encoder returns an error for it.
            return true;
        }
        if start < self.start || self.end.is_some_and(|last| end > last) {
            return false;
        }
        let (start, end) = (self.position(start), self.position(end));
        *frames = Frame::new(start)..Frame::new(end);
        start < end && !(self.is_open && end > MAX_POSITION)
    }

    /// Returns `format` with the positions in the file, and what is not in the file.
    pub(crate) fn convert(self, format: &Format) -> (Format, Omitted) {
        let mut format = format.clone();
        let omitted = match &mut format {
            Format::Wav(options) => self.convert_wav(options),
            Format::Aiff(options) => self.convert_aiff(options),
            Format::Flac(_) | Format::Vorbis(_) | Format::Mp3(_) => Omitted::default(),
        };
        (format, omitted)
    }

    fn convert_wav(self, options: &mut WavOptions) -> Omitted {
        let mut omitted = Omitted::default();
        // RF64 files have 64-bit positions of markers.
        let max = if options.allows_rf64 {
            u64::MAX
        } else {
            MAX_POSITION
        };
        options.markers.retain_mut(|marker| {
            let Some(region) = self.region(marker.position, marker.len, max) else {
                omitted.markers += 1;
                return false;
            };
            (marker.position, marker.len) = region;
            true
        });
        if let Some(instrument) = &mut options.instrument {
            instrument.loops.retain_mut(|region| {
                if self.ratio.changes_rate() && (0.0..1.0).contains(&region.fraction) {
                    region.fraction = 0.0;
                }
                let is_in_file = self.convert_loop(&mut region.frames);
                omitted.loops += usize::from(!is_in_file);
                is_in_file
            });
        }
        if let Some(extension) = &mut options.broadcast_extension {
            // Both are rounded on their own, so that adjacent files have adjacent times.
            let start = self.ratio.output_position(self.start);
            let reference = self.ratio.output_position(extension.time_reference.get());
            extension.time_reference = Frame::new(reference.saturating_add(start));
        }
        omitted
    }

    fn convert_aiff(self, options: &mut AiffOptions) -> Omitted {
        let mut omitted = Omitted::default();
        options.markers.retain_mut(|marker| {
            let Some((position, _)) = self.region(marker.position, Samples::ZERO, MAX_POSITION)
            else {
                omitted.markers += 1;
                return false;
            };
            marker.position = position;
            true
        });
        if let Some(instrument) = &mut options.instrument {
            for region in [&mut instrument.sustain_loop, &mut instrument.release_loop] {
                if region
                    .as_mut()
                    .is_some_and(|region| !self.convert_loop(&mut region.frames))
                {
                    *region = None;
                    omitted.loops += 1;
                }
            }
        }
        omitted
    }
}
