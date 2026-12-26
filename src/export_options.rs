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

/// The settings of an export: the file format, and how the audio is converted on the way.
///
/// Start here to write a file. Make the options for a format, change what you need, and then call
/// [`export`](Self::export) for a whole buffer or [`create`](Self::create) for blocks. One set of
/// options can be used for many files.
///
/// The options of each [`Format`] also set the metadata of the file, such as its title and markers.
///
/// # Examples
///
/// A mono buffer at 48 kHz becomes a stereo file at 44.1 kHz:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::{AudioBuf, ChannelMap};
/// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
/// use tutti_units::{Frame, SampleRate};
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 480]); // 10 ms
/// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
/// options.channels(ChannelMap::STEREO).sample_rate(SampleRate::HZ_44100);
/// let (file, report) = options.export(Cursor::new(Vec::new()), &audio)?;
/// assert!(file.into_inner().starts_with(b"RIFF"));
/// assert_eq!(report.output_frames, Frame::new(441)); // still 10 ms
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
    /// Creates options for a file of the given format.
    ///
    /// The file has the channels and sample rate of the input. If its samples are integers, they
    /// get triangular [`dither`](Self::dither).
    ///
    /// See [`ExportOptions`] for an example.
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
    /// The channels are converted as by [`ProcessorOptions::channels`]. They are stored in the
    /// order that the format requires, which [`Exporter::output_spec`] returns.
    ///
    /// If a channel of the input has no speaker, all channels are converted by their index, also
    /// those that have one.
    ///
    /// See [`ExportOptions`] for an example.
    pub fn channels(&mut self, channels: impl Into<ChannelMap>) -> &mut Self {
        self.processor.channels(channels);
        self
    }

    /// Sets the sample rate of the file, in frames per second. The default is that of the input.
    ///
    /// See [`ExportOptions`] for an example.
    pub fn sample_rate(&mut self, sample_rate: SampleRate) -> &mut Self {
        self.processor.sample_rate(sample_rate);
        self
    }

    /// Sets the number of frames to remove from the start of the input, as
    /// [`ProcessorOptions::latency`] does.
    ///
    /// # Examples
    ///
    /// Three frames of silence come before the sound, and the file does not have them:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
    /// use tutti_units::{Frame, SampleRate, Samples};
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.0f32, 0.0, 0.0, 0.5, 0.25]);
    /// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::F32));
    /// options.latency(Samples::new(3));
    /// let (_, report) = options.export(Cursor::new(Vec::new()), &audio)?;
    /// assert_eq!(report.input_frames, Frame::new(5));
    /// assert_eq!(report.output_frames, Frame::new(2));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn latency(&mut self, latency: Samples) -> &mut Self {
        self.processor.latency(latency);
        self
    }

    /// Sets the part of the audio to export, as [`ProcessorOptions::range`] does.
    ///
    /// If the range has an end, the length of the file is known. Then [`create`](Self::create)
    /// returns an error if it is too long for the format, or if the format cannot store the
    /// position of a marker or loop in it.
    ///
    /// Without an end, such markers and loops are left out, and regions are limited to 2^32 - 1
    /// frames, which is 24 hours at 48 kHz.
    ///
    /// The length of Ogg Vorbis and MP3 files is not checked at the start. An MP3 file can have
    /// more than three years of audio.
    ///
    /// # Examples
    ///
    /// Exporting the second second of three, such as one bar of a song:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
    /// use tutti_units::{Frame, SampleRate};
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &vec![0.5f32; 3 * 48_000]);
    /// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    /// options.range(Frame::new(48_000)..Frame::new(96_000));
    /// let (_, report) = options.export(Cursor::new(Vec::new()), &audio)?;
    /// assert_eq!(report.output_frames, Frame::new(48_000));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn range(&mut self, range: impl RangeBounds<Frame>) -> &mut Self {
        self.processor.range(range);
        self
    }

    /// Sets the gain: how much louder or quieter, in decibels (dB), the file is than the input.
    ///
    /// The default is 0 dB, which does not change the samples. It can be at most 200 dB. Negative
    /// infinity makes the file silent, except for the [`dither`](Self::dither). A
    /// [`Normalization`](crate::Normalization) calculates the gain for a target level.
    ///
    /// # Examples
    ///
    /// A gain of -20 dB is a tenth of the level:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat, tutti_wav};
    /// use tutti_units::{Db, SampleRate};
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 4]);
    /// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::F32));
    /// options.gain(Db::new(-20.0));
    /// let (file, _) = options.export(Cursor::new(Vec::new()), &audio)?;
    ///
    /// // Read the file back.
    /// let written = AudioBuf::<f32>::try_from(tutti_wav::decode(file.get_ref())?)?;
    /// assert!((written.as_planes().plane(0)[0] - 0.05).abs() < 1e-6);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn gain(&mut self, gain: Db) -> &mut Self {
        self.gain = gain;
        self
    }

    /// Sets the highest peak of the file in dB relative to full scale, or `None` for no maximum.
    ///
    /// *Full scale* (0 dB) is the loudest sample that an integer file can store. The *true peak*
    /// also counts the level between two samples, which can be higher than both. The default is
    /// `None`.
    ///
    /// A *limiter* lowers the gain of all channels around higher peaks, after the
    /// [`gain`](Self::gain) is applied. The gain falls in the 5 ms before a peak and returns in
    /// about 0.5 s after it. A file that starts or ends suddenly has a true peak there that is
    /// higher than its samples.
    ///
    /// Audio is not changed if its true peak is at least 1 dB below the maximum. Closer to it, the
    /// gain can be lowered by up to about 1 dB, because the limiter measures true peaks less
    /// exactly than [`Levels`](crate::Levels). So do not set a maximum if the gain of a
    /// [`Normalization`](crate::Normalization) already keeps the peaks below it.
    ///
    /// [`create`](Self::create) returns an error for a maximum that is not from -200 to 200 dB, or
    /// if the file has a sample rate of more than 2 MHz.
    ///
    /// # Reaching a loudness that the peaks do not allow
    ///
    /// Set the gain to the difference between the loudness and
    /// [`Levels::integrated_loudness`](crate::Levels::integrated_loudness). The limiter makes the
    /// file quieter than that. Measure the file to know by how much, and add the difference to the
    /// gain to get closer. Some audio cannot become that loud.
    ///
    /// # Limits
    ///
    /// - **Peaks between samples:** no sample exceeds the maximum before the file is encoded, but
    ///   the audio between them can. [`Levels`](crate::Levels) of music are usually less than 0.2
    ///   dB higher, and those of noise less than 1 dB.
    /// - **Encoding:** the peaks can become higher, as [`Normalization`](crate::Normalization)
    ///   describes. With a maximum of 0 dB, some samples of integer formats can be clipped, because
    ///   0 dB is one step above their highest value. A maximum of -0.1 dB is enough for 16 bits or
    ///   more.
    /// - **Adjacent ranges:** the limiter does not know the audio outside the range. So files of
    ///   adjacent ranges can have different gains where they join. Export the whole audio if they
    ///   must join.
    /// - **Stems:** the limited stems of a song (its parts, such as the drums alone) do not add up
    ///   to its limited mix.
    ///
    /// # Examples
    ///
    /// A tone at full scale, kept below -6 dB:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat, tutti_wav};
    /// use tutti_units::{Db, SampleRate};
    ///
    /// // One second of a 1 kHz tone, as loud as a file can be.
    /// let tone: Vec<f32> = (0..48_000)
    ///     .map(|n| (std::f32::consts::TAU * 1000.0 * n as f32 / 48_000.0).sin())
    ///     .collect();
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &tone);
    /// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::F32));
    /// options.max_true_peak(Db::new(-6.0));
    /// let (file, report) = options.export(Cursor::new(Vec::new()), &audio)?;
    ///
    /// // The report says by how much the gain was lowered.
    /// assert!(report.max_gain_reduction.get() > 5.9);
    /// let written = AudioBuf::<f32>::try_from(tutti_wav::decode(file.get_ref())?)?;
    /// // -6 dB is 0.501 of full scale.
    /// assert!(written.as_planes().plane(0).iter().all(|s| s.abs() <= 0.502));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn max_true_peak(&mut self, max: impl Into<Option<Db>>) -> &mut Self {
        self.max_true_peak = max.into();
        self
    }

    /// Fades the start of the file in: it begins silent and rises to its full level.
    ///
    /// `len` is the length of the fade in frames of the input, and `law` is the shape of its curve.
    /// A length of 0 is no fade, which is the default. If the file is shorter than the fade, it has
    /// only the start of the fade, because its length is not known when the fade starts.
    ///
    /// # Examples
    ///
    /// A fade in of three frames, and a fade out of three frames:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, FadeLaw, WavOptions, WavSampleFormat, tutti_wav};
    /// use tutti_units::{SampleRate, Samples};
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[1.0f32; 7]);
    /// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::F32));
    /// options
    ///     .fade_in(Samples::new(3), FadeLaw::EqualAmplitude)
    ///     .fade_out(Samples::new(3), FadeLaw::EqualAmplitude);
    /// let (file, _) = options.export(Cursor::new(Vec::new()), &audio)?;
    ///
    /// let written = AudioBuf::<f32>::try_from(tutti_wav::decode(file.get_ref())?)?;
    /// let samples = written.as_planes().plane(0);
    /// assert_eq!(samples[1], 0.5); // half way up
    /// assert_eq!(samples[3], 1.0); // between the fades
    /// assert_eq!(samples[5], 0.5); // half way down
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn fade_in(&mut self, len: Samples, law: FadeLaw) -> &mut Self {
        self.fade_in = Some(Fade { len, law });
        self
    }

    /// Fades the end of the file out: its level falls until the file ends.
    ///
    /// `len` is the length of the fade in frames of the input. A length of 0 is no fade, which is
    /// the default. If the file is shorter, the fade has the length of the file.
    ///
    /// The exporter keeps the frames of the fade in memory until the audio ends.
    ///
    /// See [`fade_in`](Self::fade_in) for an example.
    pub fn fade_out(&mut self, len: Samples, law: FadeLaw) -> &mut Self {
        self.fade_out = Some(Fade { len, law });
        self
    }

    /// Sets the noise that is added before samples are rounded to integers, or `None` for no noise.
    ///
    /// An integer file has a fixed set of levels, so each sample is rounded to one of them. Without
    /// noise, the error of the rounding depends on the signal, and is audible as distortion of
    /// quiet audio. This faint noise, the *dither*, turns it into a steady hiss. The default is
    /// [`DitherShape::Triangular`].
    ///
    /// Audio that already has the samples of the file is only stored exactly without noise. No
    /// noise is added to floats.
    ///
    /// # Examples
    ///
    /// Without dither, each file of the same audio stores the nearest levels:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat, tutti_wav};
    /// use tutti_units::SampleRate;
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 100]);
    /// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    /// options.dither(None);
    /// let (file, _) = options.export(Cursor::new(Vec::new()), &audio)?;
    ///
    /// let written = AudioBuf::<i16>::try_from(tutti_wav::decode(file.get_ref())?)?;
    /// // Half of the 32768 levels above zero, in every sample.
    /// assert!(written.as_planes().plane(0).iter().all(|&s| s == 16_384));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn dither(&mut self, shape: impl Into<Option<DitherShape>>) -> &mut Self {
        self.dither = shape.into();
        self
    }

    /// Sets the seed of the dither, the number that decides which noise it is. The default is 0.
    ///
    /// The same seed adds the same noise. Files that are later mixed, such as the stems of a song,
    /// need different seeds, or their noise adds up to more.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
    /// use tutti_units::SampleRate;
    ///
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.1f32; 1000]);
    /// let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    /// let export = |options: &ExportOptions| {
    ///     options
    ///         .export(Cursor::new(Vec::new()), &audio)
    ///         .map(|(file, _)| file.into_inner())
    /// };
    ///
    /// let drums = export(&options)?;
    /// assert_eq!(export(&options)?, drums); // the same seed, the same bytes
    /// options.dither_seed(1);
    /// assert_ne!(export(&options)?, drums);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn dither_seed(&mut self, seed: u64) -> &mut Self {
        self.seed = seed;
        self
    }

    /// Creates an exporter that writes to `writer`, for audio with the channels and sample rate of
    /// `input`.
    ///
    /// It writes the initial header of the file at once. An Ogg Vorbis file has none, and is only
    /// written later. `writer` must be empty, such as a file from
    /// [`File::create`](std::fs::File::create).
    ///
    /// # Errors
    ///
    /// Returns [`ExportError`] if:
    ///
    /// - the audio cannot be converted with these options,
    /// - the format cannot store it,
    /// - `writer` is not empty, or
    /// - the header cannot be written.
    ///
    /// Only the last one writes anything.
    ///
    /// # Examples
    ///
    /// A writer that already has data is refused:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::{ChannelMap, SignalSpec};
    /// use tutti_export::{ExportError, ExportOptions, WavOptions, WavSampleFormat};
    /// use tutti_units::SampleRate;
    ///
    /// let spec = SignalSpec::new(ChannelMap::STEREO, SampleRate::HZ_48000);
    /// let options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    ///
    /// let used = Cursor::new(b"an older file".to_vec());
    /// let error = options.create::<_, f32>(used, spec).unwrap_err();
    /// assert!(matches!(error, ExportError::NotEmpty));
    /// ```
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
    /// Use [`create`](Self::create) instead if the audio is rendered block by block.
    ///
    /// # Errors
    ///
    /// Returns [`ExportError`] if the audio cannot be converted with these options, if the format
    /// cannot store it, if `writer` is not empty, or if the file cannot be written.
    ///
    /// # Examples
    ///
    /// See [`ExportOptions`] for an example.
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
