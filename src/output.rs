//! The steps from converted audio to the file.

use std::io::{Seek, Write};

use tutti_buffers::{ChannelCount, Float, Interleaved};
use tutti_dsp_quantization::Quantizer;
use tutti_units::Frame;

use crate::fades::{FadeIn, FadeOut};
use crate::file_writer::FileWriter;
use crate::peak_limiter::PeakLimiter;
use crate::{ExportError, Format, Report};

/// Changes the levels of converted audio and writes it to a file.
pub(crate) struct Output<W> {
    pub(crate) channels: ChannelCount,
    /// The index in the converted audio for each channel of the file.
    pub(crate) order: Vec<usize>,
    /// The factor of all samples.
    pub(crate) gain: f64,
    pub(crate) limiter: Option<PeakLimiter>,
    pub(crate) fade_in: Option<FadeIn>,
    pub(crate) fade_out: Option<FadeOut>,
    /// The samples are quantized as `f64`, because `f32` is too coarse for the dither of more than
    /// 16 bits.
    pub(crate) quantizer: Quantizer<f64>,
    pub(crate) writer: FileWriter<W>,
    pub(crate) samples: Vec<f64>,
    pub(crate) frames: u64,
    pub(crate) clipped_samples: u64,
}

impl<W: Write + Seek> Output<W> {
    /// Writes the next block.
    pub(crate) fn write<F: Float>(
        &mut self,
        converted: Interleaved<'_, F>,
    ) -> Result<(), ExportError> {
        self.fill(converted);
        if let Some(limiter) = &mut self.limiter {
            limiter.process(&mut self.samples);
        }
        self.fade();
        self.encode()
    }

    /// Writes the last block and completes the file. `format` has the metadata, if it has changed.
    /// Returns `report` with what was written.
    pub(crate) fn finish<F: Float>(
        mut self,
        converted: Interleaved<'_, F>,
        format: Option<&Format>,
        mut report: Report,
    ) -> Result<(W, Report), ExportError> {
        self.fill(converted);
        if let Some(limiter) = &mut self.limiter {
            limiter.append_silence(&mut self.samples);
            limiter.process(&mut self.samples);
            report.max_gain_reduction = limiter.max_gain_reduction();
        }
        self.fade();
        self.encode()?;
        if let Some(fade) = &mut self.fade_out {
            fade.finish();
        }
        // The fade can be long, so it is also written in blocks.
        while let Some(fade) = &mut self.fade_out
            && fade.take(&mut self.samples)
        {
            self.encode()?;
        }
        if let Some(format) = format {
            self.writer.set_metadata(format)?;
        }
        report.output_frames = Frame::new(self.frames);
        report.clipped_samples = self.clipped_samples;
        Ok((self.writer.finish()?, report))
    }

    /// Moves the channels to the order of the file and applies the gain.
    fn fill<F: Float>(&mut self, converted: Interleaved<'_, F>) {
        self.samples.clear();
        for frame in converted.iter() {
            let channels = self.order.iter().map(|&channel| frame[channel].to_f64());
            self.samples
                .extend(channels.map(|sample| sample * self.gain));
        }
    }

    fn fade(&mut self) {
        if let Some(fade) = &mut self.fade_in {
            fade.process(&mut self.samples);
        }
        if let Some(fade) = &mut self.fade_out {
            fade.process(&mut self.samples);
        }
    }

    fn encode(&mut self) -> Result<(), ExportError> {
        let block = Interleaved::new(&self.samples, self.channels)
            .expect("the samples are those of whole frames");
        self.clipped_samples += self.writer.encode(block, &mut self.quantizer)?;
        self.frames += block.frames().get() as u64;
        Ok(())
    }
}
