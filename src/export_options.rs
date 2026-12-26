//! Options for an [`Exporter`].

use std::io::{Seek, Write};
use std::ops::RangeBounds;

use tutti_buffers::{AudioBuf, ChannelMap, SignalSpec};
use tutti_dsp_interpolation::FadeLaw;
use tutti_dsp_quantization::{DitherShape, Quantizer};
use tutti_units::{Db, Frame, SampleRate, Samples};

use crate::fades::{Fade, FadeIn, FadeOut};
use crate::file_writer::FileWriter;
use crate::normalization::MAX_GAIN;
use crate::output::Output;
use crate::peak_limiter::PeakLimiter;
use crate::{ExportError, Exporter, Format, ProcessorOptions, RenderSample, Report};

/// Options for how an [`Exporter`] converts audio and writes it to a file.
///
/// The options of each [`Format`] also set the metadata of the file, such as its title and markers.
///
/// # Examples
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::{AudioBuf, ChannelMap};
/// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
/// use tutti_units::{Frame, SampleRate};
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 480]);
/// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
/// options.channels(ChannelMap::STEREO).sample_rate(SampleRate::HZ_44100);
/// let (file, report) = options.export(Cursor::new(Vec::new()), &audio)?;
/// assert!(file.into_inner().starts_with(b"RIFF"));
/// assert_eq!(report.output_frames, Frame::new(441));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ExportOptions {
    format: Format,
    processor: ProcessorOptions,
    gain: Db,
    max_true_peak: Option<Db>,
    fade_in: Option<Fade>,
    fade_out: Option<Fade>,
    // Required: left out, it would read as no dither, which is not what `new` sets.
    #[cfg_attr(
        feature = "serde",
        serde(deserialize_with = "serde::Deserialize::deserialize")
    )]
    dither: Option<DitherShape>,
    seed: u64,
}

impl ExportOptions {
    /// Creates options for a file of the given format, with the channels and sample rate of the
    /// input, and with triangular dither if its samples are integers.
    #[must_use]
    pub fn new(format: impl Into<Format>) -> Self {
        Self {
            format: format.into(),
            processor: ProcessorOptions::new(),
            gain: Db::UNITY,
            max_true_peak: None,
            fade_in: None,
            fade_out: None,
            dither: Some(DitherShape::Triangular),
            seed: 0,
        }
    }

    /// Sets the channels of the file. The default is those of the input.
    ///
    /// The channels are converted as by [`ProcessorOptions::channels`]. They are stored in the order
    /// that the format requires, which [`Exporter::output_spec`] returns.
    ///
    /// If a channel of the input has no speaker, all channels are converted by their index, also those
    /// that have one.
    pub fn channels(&mut self, channels: impl Into<ChannelMap>) -> &mut Self {
        self.processor.channels(channels);
        self
    }

    /// Sets the sample rate of the file. The default is that of the input.
    pub fn sample_rate(&mut self, sample_rate: SampleRate) -> &mut Self {
        self.processor.sample_rate(sample_rate);
        self
    }

    /// Sets the number of frames to remove from the start of the input, as
    /// [`ProcessorOptions::latency`] does.
    pub fn latency(&mut self, latency: Samples) -> &mut Self {
        self.processor.latency(latency);
        self
    }

    /// Sets the part of the audio to export, as [`ProcessorOptions::range`] does.
    ///
    /// If the range has an end, the length of the file is known, and
    /// [`create`](Self::create) returns an error if it is too long for the format, or if the format
    /// cannot store the position of a marker or loop in it. Otherwise such markers and loops are left
    /// out, and regions are limited to 2^32 - 1 frames, which is 24 hours at 48 kHz.
    ///
    /// The length of Ogg Vorbis and MP3 files is not checked at the start. An MP3 file can have more than
    /// three years of audio.
    pub fn range(&mut self, range: impl RangeBounds<Frame>) -> &mut Self {
        self.processor.range(range);
        self
    }

    /// Sets the gain, such as that of a [`Normalization`](crate::Normalization). The default is 0 dB,
    /// which does not change the samples.
    ///
    /// It can be at most 200 dB. Negative infinity makes the file silent, except for the
    /// [`dither`](Self::dither).
    pub fn gain(&mut self, gain: Db) -> &mut Self {
        self.gain = gain;
        self
    }

    /// Sets the maximum true peak, relative to full scale, or `None` for no maximum. The default is
    /// `None`.
    ///
    /// A limiter lowers the gain of all channels around higher peaks, after the [`gain`](Self::gain) is
    /// applied. The gain falls in the 5 ms before a peak and returns in about 0.5 s after it. A file that
    /// starts or ends suddenly has a true peak there that is higher than its samples.
    ///
    /// Audio is not changed if its true peak is at least 1 dB below the maximum. Closer to it, the gain
    /// can be lowered by up to about 1 dB, because the limiter measures true peaks less exactly than
    /// [`Levels`](crate::Levels). So do not set a maximum if the gain of a
    /// [`Normalization`](crate::Normalization) already keeps the peaks below it.
    ///
    /// To export to a loudness that the peaks do not allow, set the gain to the difference between the
    /// loudness and [`Levels::integrated_loudness`](crate::Levels::integrated_loudness). The limiter
    /// makes the file quieter than that. Measure the file to know by how much, and add the difference to
    /// the gain to get closer. Some audio cannot become that loud.
    ///
    /// # Limits
    ///
    /// - **Peaks between samples:** no sample exceeds the maximum before the file is encoded, but the
    ///   audio between them can. [`Levels`](crate::Levels) of music are usually less than 0.2 dB higher,
    ///   and those of noise less than 1 dB.
    /// - **Encoding:** the peaks can become higher, as [`Normalization`](crate::Normalization) describes.
    ///   With a maximum of 0 dB, some samples of integer formats can be clipped, because 0 dB is one step
    ///   above their highest value. A maximum of -0.1 dB is enough for 16 bits or more.
    /// - **Adjacent ranges:** the limiter does not know the audio outside the range. So files of adjacent
    ///   ranges can have different gains where they join. Export the whole audio if they must join.
    /// - **Stems:** the limited stems of a song do not add up to its limited mix.
    pub fn max_true_peak(&mut self, max: impl Into<Option<Db>>) -> &mut Self {
        self.max_true_peak = max.into();
        self
    }

    /// Fades the start of the file in. `len` is the length of the fade in frames of the input. A length
    /// of 0 is no fade, which is the default. If the file is shorter, it has only the start of the
    /// fade, because its length is not known when the fade starts.
    pub fn fade_in(&mut self, len: Samples, law: FadeLaw) -> &mut Self {
        self.fade_in = Some(Fade { len, law });
        self
    }

    /// Fades the end of the file out. `len` is the length of the fade in frames of the input. A length
    /// of 0 is no fade, which is the default. If the file is shorter, the fade has the length of the
    /// file.
    ///
    /// The exporter keeps the frames of the fade in memory until the audio ends.
    pub fn fade_out(&mut self, len: Samples, law: FadeLaw) -> &mut Self {
        self.fade_out = Some(Fade { len, law });
        self
    }

    /// Sets the noise that is added before samples are rounded to integers, or `None` for no noise.
    /// The default is [`DitherShape::Triangular`].
    ///
    /// Without noise, the error of the rounding depends on the signal, and is audible as distortion
    /// of quiet audio. Audio that already has the samples of the file is only stored exactly without
    /// noise. No noise is added to floats.
    pub fn dither(&mut self, shape: impl Into<Option<DitherShape>>) -> &mut Self {
        self.dither = shape.into();
        self
    }

    /// Sets the seed of the dither. The default is 0.
    ///
    /// The same seed adds the same noise. Files that are later mixed, such as the stems of a song,
    /// need different seeds, or their noise adds up to more.
    pub fn dither_seed(&mut self, seed: u64) -> &mut Self {
        self.seed = seed;
        self
    }

    /// Creates an exporter for audio with the channels and sample rate of `input`, and writes the
    /// initial header of the file. An Ogg Vorbis file has none, and is only written later.
    ///
    /// `writer` must be empty, such as a file from [`File::create`](std::fs::File::create).
    ///
    /// # Errors
    ///
    /// Returns [`ExportError`] if the audio cannot be converted with these options, if the format
    /// cannot store it, if `writer` is not empty, or if the header cannot be written. Only the last
    /// one writes anything.
    pub fn create<W: Write + Seek, F: RenderSample>(
        &self,
        writer: W,
        input: SignalSpec,
    ) -> Result<Exporter<W, F>, ExportError> {
        if self.gain.get().is_nan() || self.gain.get() > MAX_GAIN {
            return Err(ExportError::InvalidGain(self.gain));
        }
        if let Some(max) = self.max_true_peak
            && !PeakLimiter::supports(max)
        {
            return Err(ExportError::InvalidMaxTruePeak(max));
        }
        let processor = self.processor.processor(input)?;
        // The channels are only moved after their conversion, which does not know the speakers of
        // unnamed channels.
        let mut spec = processor.output_spec();
        let (channels, order) = self.format.file_order(spec.channels);
        spec.channels = channels;
        let len = processor.range_len();
        let limiter = self.max_true_peak.map(|max| {
            PeakLimiter::new(spec, max).ok_or(ExportError::UnsupportedLimiterRate(spec.sample_rate))
        });
        let limiter = limiter.transpose()?;
        let positions = processor.positions();
        let convert_fade = |fade: Fade| Fade {
            len: positions.fade_len(fade.len),
            ..fade
        };
        let count = channels.channels();
        let quantizer = Quantizer::new(count, self.dither, self.seed);
        let (format, omitted) = positions.convert(&self.format);
        let writer = FileWriter::create(writer, &format, spec, len)?;
        // Without an end, it is only known later which markers are in the file.
        let unfinished_format = len.is_none().then(|| self.format.clone());
        let output = Output {
            channels: count,
            order,
            gain: self.gain.to_amplitude().get(),
            limiter,
            fade_in: self
                .fade_in
                .map(|fade| FadeIn::new(convert_fade(fade), count)),
            fade_out: self
                .fade_out
                .map(|fade| FadeOut::new(convert_fade(fade), count)),
            quantizer,
            writer,
            samples: Vec::new(),
            frames: 0,
            clipped_samples: 0,
        };
        Ok(Exporter::new(
            processor,
            spec,
            output,
            unfinished_format,
            omitted,
        ))
    }

    /// Exports a whole buffer to an empty writer, and returns the writer and what was exported.
    ///
    /// # Errors
    ///
    /// Returns [`ExportError`] if the audio cannot be converted with these options, if the format
    /// cannot store it, if `writer` is not empty, or if the file cannot be written.
    pub fn export<W: Write + Seek, F: RenderSample>(
        &self,
        writer: W,
        audio: &AudioBuf<F>,
    ) -> Result<(W, Report), ExportError> {
        let mut exporter = self.create(writer, audio.spec())?;
        exporter.write(audio.as_planes())?;
        exporter.finish()
    }
}
