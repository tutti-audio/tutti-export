//! The file formats and their settings.

use tutti_buffers::{ChannelMap, Speaker, SpeakerArrangement};
use tutti_flac::CompressionLevel;
use tutti_mp3::BitRate;
use tutti_vorbis::Quality;

/// A file format and its settings.
///
/// [`ExportOptions::new`](crate::ExportOptions::new) also takes the options of one format directly,
/// so this type is only needed to choose or keep a format at run time.
///
/// *Lossless* formats keep every sample. *Lossy* ones are much smaller, and keep a sound that is
/// close to the original.
///
/// # Examples
///
/// The same audio as a lossless and as a lossy file:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::{ExportOptions, FlacOptions, FlacSampleFormat, Format, VorbisOptions};
/// use tutti_units::SampleRate;
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 480]);
/// let formats = [
///     (Format::Flac(FlacOptions::new(FlacSampleFormat::I16)), b"fLaC"),
///     (Format::Vorbis(VorbisOptions::new()), b"OggS"),
/// ];
/// for (format, start) in formats {
///     let options = ExportOptions::new(format);
///     let (file, _) = options.export(Cursor::new(Vec::new()), &audio)?;
///     assert!(file.into_inner().starts_with(start));
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Format {
    /// WAV, lossless. A file of more than 4 GiB is RF64, the 64-bit form of WAV.
    Wav(WavOptions),
    /// AIFF, lossless, or AIFF-C for floats.
    Aiff(AiffOptions),
    /// FLAC, lossless and compressed.
    Flac(FlacOptions),
    /// Ogg Vorbis, lossy.
    Vorbis(VorbisOptions),
    /// MP3, lossy.
    Mp3(Mp3Options),
}

/// How a WAV file stores each sample.
///
/// More bits mean less rounding and a larger file. 16 bits are those of a CD, 24 bits are usual for
/// further work, and *floats* can also store levels above full scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum WavSampleFormat {
    /// Unsigned 8-bit integers.
    U8,
    /// Signed 16-bit integers.
    I16,
    /// Signed 24-bit integers.
    I24,
    /// Signed 32-bit integers.
    I32,
    /// 32-bit floats.
    F32,
    /// 64-bit floats.
    F64,
}

/// How an AIFF file stores each sample. See [`WavSampleFormat`] for how to choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AiffSampleFormat {
    /// Signed 8-bit integers.
    I8,
    /// Signed 16-bit integers.
    I16,
    /// Signed 24-bit integers.
    I24,
    /// Signed 32-bit integers.
    I32,
    /// 32-bit floats.
    F32,
    /// 64-bit floats.
    F64,
}

/// How a FLAC file stores each sample. FLAC cannot store floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum FlacSampleFormat {
    /// Signed 8-bit integers.
    I8,
    /// Signed 16-bit integers.
    I16,
    /// Signed 24-bit integers.
    I24,
    /// Signed 32-bit integers, which many programs cannot read.
    I32,
}

/// The settings of a WAV file: its samples and its metadata.
///
/// # Examples
///
/// A title and a marker, which is a named position such as the start of a verse. The positions of
/// markers are those in the audio to export:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::tutti_wav::{InfoId, InfoText, Marker, Markers};
/// use tutti_export::{ExportOptions, RenderSpec, WavOptions, WavSampleFormat};
/// use tutti_units::{Frame, SampleRate};
///
/// let title = InfoText { id: InfoId::NAME, text: b"Morning".to_vec() };
/// let format = WavOptions::new(WavSampleFormat::I24)
///     .info([title])
///     .markers([Marker::new(Frame::new(7200), "Verse")]);
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 9600]);
/// let mut options = ExportOptions::new(format);
/// options.sample_rate(SampleRate::HZ_96000);
/// // The file starts at frame 2400 of the audio and has twice the sample rate.
/// let render = RenderSpec::new(audio.spec()).range(Frame::new(2400)..);
/// let mut exporter = options.create(Cursor::new(Vec::new()), render)?;
/// exporter.write(audio.as_planes())?;
/// let (file, _) = exporter.finish()?;
///
/// let markers = Markers::parse(&file.into_inner())?.expect("the file has markers");
/// // (7200 - 2400) * 2
/// assert_eq!(markers.markers, [Marker::new(Frame::new(9600), "Verse")]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WavOptions {
    pub(crate) sample_format: WavSampleFormat,
    pub(crate) allows_rf64: bool,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Vec::is_empty",
            serialize_with = "crate::saved::markers"
        )
    )]
    pub(crate) markers: Vec<tutti_wav::Marker>,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Option::is_none",
            serialize_with = "crate::saved::instrument"
        )
    )]
    pub(crate) instrument: Option<tutti_wav::Instrument>,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Option::is_none",
            serialize_with = "crate::saved::broadcast_extension"
        )
    )]
    pub(crate) broadcast_extension: Option<Box<tutti_wav::BroadcastExtension>>,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Vec::is_empty",
            serialize_with = "crate::saved::info"
        )
    )]
    pub(crate) info: Vec<tutti_wav::InfoText>,
}

/// The settings of an AIFF file: its samples and its metadata.
///
/// # Examples
///
/// A name and a marker:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::tutti_aiff::{Marker, TextChunks};
/// use tutti_export::{AiffOptions, AiffSampleFormat, ExportOptions};
/// use tutti_units::{Frame, SampleRate};
///
/// let mut texts = TextChunks::default();
/// texts.name = Some(b"Morning".to_vec());
/// let format = AiffOptions::new(AiffSampleFormat::I24)
///     .text_chunks(texts)
///     // The audio ends at frame 100, so this marker is not in the file.
///     .markers([Marker::new(Frame::new(500), "Verse")]);
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 100]);
/// let options = ExportOptions::new(format);
/// let (file, report) = options.export(Cursor::new(Vec::new()), &audio)?;
/// assert!(file.into_inner().starts_with(b"FORM"));
/// assert_eq!(report.omitted_markers, 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AiffOptions {
    pub(crate) sample_format: AiffSampleFormat,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Vec::is_empty",
            serialize_with = "crate::saved::markers"
        )
    )]
    pub(crate) markers: Vec<tutti_aiff::Marker>,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Option::is_none",
            serialize_with = "crate::saved::instrument"
        )
    )]
    pub(crate) instrument: Option<tutti_aiff::Instrument>,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "crate::saved::no_texts",
            serialize_with = "crate::saved::text_chunks"
        )
    )]
    pub(crate) text_chunks: tutti_aiff::TextChunks,
}

/// The settings of a FLAC file: its samples, how hard it is compressed, and its metadata.
///
/// # Examples
///
/// A title, and the strongest compression:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::tutti_flac::CommentField;
/// use tutti_export::{CompressionLevel, ExportOptions, FlacOptions, FlacSampleFormat};
/// use tutti_units::SampleRate;
///
/// let format = FlacOptions::new(FlacSampleFormat::I24)
///     .compression_level(CompressionLevel::Best)
///     .comment_fields([CommentField::new("TITLE", "Morning")]);
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 480]);
/// let options = ExportOptions::new(format);
/// let (file, _) = options.export(Cursor::new(Vec::new()), &audio)?;
/// assert!(file.into_inner().starts_with(b"fLaC"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FlacOptions {
    pub(crate) sample_format: FlacSampleFormat,
    pub(crate) compression_level: CompressionLevel,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Vec::is_empty",
            serialize_with = "crate::saved::comment_fields"
        )
    )]
    pub(crate) comment_fields: Vec<tutti_flac::CommentField>,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Vec::is_empty",
            serialize_with = "crate::saved::pictures"
        )
    )]
    pub(crate) pictures: Vec<tutti_flac::Picture>,
}

/// The settings of an Ogg Vorbis file: its quality and its texts.
///
/// The samples are encoded as floats without dither. They can be from -1024 to 1024.
///
/// Nothing is written until the encoder has 10 to 40 seconds of common music, or more of quiet
/// audio. So an error of the writer, such as a full disk, can appear late.
///
/// # Examples
///
/// A high quality and a title:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::tutti_vorbis::CommentField;
/// use tutti_export::{ExportOptions, Quality, VorbisOptions};
/// use tutti_units::SampleRate;
///
/// let format = VorbisOptions::new()
///     .quality(Quality::MAX)
///     .comment_fields([CommentField::new("TITLE", "Morning")]);
///
/// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 480]);
/// let options = ExportOptions::new(format);
/// let (file, _) = options.export(Cursor::new(Vec::new()), &audio)?;
/// assert!(file.into_inner().starts_with(b"OggS"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Channels
///
/// A file with 1 to 8 channels has the speakers that the specification defines for their number.
/// One with 9 to 255 channels has a map that is [`Discrete`](tutti_buffers::ChannelMap::Discrete).
/// [`ExportOptions::channels`](crate::ExportOptions::channels) converts other audio, such as a few
/// channels without speakers.
///
/// Files with 4 to 6 channels have back speakers, but no side speakers. So the side speakers of a
/// layout such as [`Surround51`](tutti_buffers::SoundSystem::Surround51) become back speakers, with
/// the same samples.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct VorbisOptions {
    pub(crate) quality: Quality,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Vec::is_empty",
            serialize_with = "crate::saved::comment_fields"
        )
    )]
    pub(crate) comment_fields: Vec<tutti_vorbis::CommentField>,
}

/// The settings of an MP3 file: its bit rate and its tag.
///
/// The samples are encoded as floats without dither. They can be from -1024 to 1024.
///
/// The file can be mono or stereo, with a sample rate of 8, 11.025, 12, 16, 22.05, 24, 32, 44.1 or
/// 48 kHz. [`ExportOptions::channels`](crate::ExportOptions::channels) and
/// [`ExportOptions::sample_rate`](crate::ExportOptions::sample_rate) convert other audio.
///
/// # Examples
///
/// A constant bit rate of 192 kbit/s, and a title in the ID3 tag:
///
/// ```
/// use std::io::Cursor;
///
/// use tutti_buffers::AudioBuf;
/// use tutti_export::tutti_mp3::Id3v2Frame;
/// use tutti_export::{BitRate, ExportOptions, Mp3Options};
/// use tutti_units::SampleRate;
///
/// let format = Mp3Options::new()
///     .bit_rate(BitRate::Constant(192_000))
///     .id3v2_frames([Id3v2Frame::text(*b"TIT2", "Morning")]);
/// let audio = AudioBuf::from_mono(SampleRate::HZ_96000, &[0.5f32; 9600]);
/// let mut options = ExportOptions::new(format);
/// options.sample_rate(SampleRate::HZ_48000); // MP3 cannot store 96 kHz
/// let (file, _) = options.export(Cursor::new(Vec::new()), &audio)?;
/// # assert_eq!(tutti_export::tutti_mp3::decode(&file.into_inner())?.frames().get(), 4800);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Padding
///
/// MP3 needs some padding (extra silence) at the start and the end. The file states its size, so
/// that decoders can remove it, as [`tutti_mp3`] does.
///
/// FFmpeg and programs that use it only do this for encoders whose name they know. There the audio
/// starts 1105 frames late, which is about 25 ms at 44.1 kHz, and has more silence at the end.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Mp3Options {
    pub(crate) bit_rate: Option<BitRate>,
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_deserializing,
            skip_serializing_if = "Vec::is_empty",
            serialize_with = "crate::saved::id3v2_frames"
        )
    )]
    pub(crate) id3v2_frames: Vec<tutti_mp3::Id3v2Frame>,
}

impl WavOptions {
    /// Creates the settings of a file with the given samples.
    ///
    /// See [`WavOptions`] for an example.
    #[must_use]
    pub fn new(sample_format: WavSampleFormat) -> Self {
        Self {
            sample_format,
            allows_rf64: true,
            markers: Vec::new(),
            instrument: None,
            broadcast_extension: None,
            info: Vec::new(),
        }
    }

    /// Sets whether a file of more than 4 GiB becomes an RF64 file. The default is `true`.
    ///
    /// RF64 is the 64-bit form of WAV, which some programs cannot read. With `false`, such a file
    /// is an error instead.
    ///
    /// # Examples
    ///
    /// The setting only matters for large files. A small one is a normal WAV file either way:
    ///
    /// ```
    /// use std::io::Cursor;
    ///
    /// use tutti_buffers::AudioBuf;
    /// use tutti_export::{ExportOptions, WavOptions, WavSampleFormat};
    /// use tutti_units::SampleRate;
    ///
    /// let format = WavOptions::new(WavSampleFormat::I16).allow_rf64(false);
    /// let audio = AudioBuf::from_mono(SampleRate::HZ_48000, &[0.5f32; 100]);
    /// let (file, _) = ExportOptions::new(format).export(Cursor::new(Vec::new()), &audio)?;
    /// assert!(file.into_inner().starts_with(b"RIFF"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn allow_rf64(mut self, allows_rf64: bool) -> Self {
        self.allows_rf64 = allows_rf64;
        self
    }

    /// Sets the markers, instead of any previous ones. A marker names a position or a region.
    ///
    /// The positions are frames of the audio to export, without its latency, as those of
    /// [`RenderSpec::range`](crate::RenderSpec::range). They become the positions in the
    /// file, and are rounded up to whole frames.
    ///
    /// Markers outside the file are left out, but one at its end is not. A region is limited to its
    /// part in the file, and is left out if it has none.
    /// [`Report::omitted_markers`](crate::Report::omitted_markers) is the number of those that are
    /// left out.
    ///
    /// # Examples
    ///
    /// See [`WavOptions`] for an example.
    #[must_use]
    pub fn markers(mut self, markers: impl Into<Vec<tutti_wav::Marker>>) -> Self {
        self.markers = markers.into();
        self
    }

    /// Sets the instrument: the pitch and the loops that a sampler needs to play the file as notes.
    ///
    /// The positions of its loops are frames of the audio to export, as those of the
    /// [`markers`](Self::markers). A loop that is not completely in the file is left out, and
    /// counts in [`Report::omitted_loops`](crate::Report::omitted_loops).
    ///
    /// If the sample rate changes, the ends of the loops are rounded up to whole frames, which can
    /// be audible in short loops. Their [`fraction`](tutti_wav::Loop::fraction) becomes 0.
    ///
    /// # Examples
    ///
    /// The file is middle C (note 60):
    ///
    /// ```
    /// use tutti_export::tutti_wav::Instrument;
    /// use tutti_export::{WavOptions, WavSampleFormat};
    ///
    /// let instrument = Instrument::new(60);
    /// let format = WavOptions::new(WavSampleFormat::I24).instrument(instrument);
    /// ```
    #[must_use]
    pub fn instrument(mut self, instrument: tutti_wav::Instrument) -> Self {
        self.instrument = Some(instrument);
        self
    }

    /// Sets the broadcast extension, which has the origin of a recording and its position on a
    /// timeline.
    ///
    /// Its [`time_reference`](tutti_wav::BroadcastExtension::time_reference) is the position of the
    /// first frame of the audio to export after the latency, at the sample rate of that audio. The
    /// file has the position of its own first frame, at its own rate.
    ///
    /// # Examples
    ///
    /// A recording that starts one second into the timeline:
    ///
    /// ```
    /// use tutti_export::tutti_wav::BroadcastExtension;
    /// use tutti_export::{WavOptions, WavSampleFormat};
    /// use tutti_units::Frame;
    ///
    /// let mut extension = BroadcastExtension::default();
    /// extension.originator = b"My Studio".to_vec();
    /// extension.time_reference = Frame::new(48_000);
    /// let format = WavOptions::new(WavSampleFormat::I24).broadcast_extension(extension);
    /// ```
    #[must_use]
    pub fn broadcast_extension(mut self, extension: tutti_wav::BroadcastExtension) -> Self {
        self.broadcast_extension = Some(Box::new(extension));
        self
    }

    /// Sets the texts that describe the file, such as its title, instead of any previous ones.
    ///
    /// See [`WavOptions`] for an example.
    #[must_use]
    pub fn info(mut self, texts: impl Into<Vec<tutti_wav::InfoText>>) -> Self {
        self.info = texts.into();
        self
    }
}

impl AiffOptions {
    /// Creates the settings of a file with the given samples.
    ///
    /// See [`AiffOptions`] for an example.
    #[must_use]
    pub fn new(sample_format: AiffSampleFormat) -> Self {
        Self {
            sample_format,
            markers: Vec::new(),
            instrument: None,
            text_chunks: tutti_aiff::TextChunks::default(),
        }
    }

    /// Sets the markers, instead of any previous ones. A marker names a position.
    ///
    /// The positions are frames of the audio to export, without its latency, as those of
    /// [`RenderSpec::range`](crate::RenderSpec::range). They become the positions in the
    /// file, and are rounded up to whole frames.
    ///
    /// Markers outside the file are left out, but one at its end is not.
    /// [`Report::omitted_markers`](crate::Report::omitted_markers) is the number of those that are
    /// left out.
    ///
    /// # Examples
    ///
    /// See [`AiffOptions`] for an example.
    #[must_use]
    pub fn markers(mut self, markers: impl Into<Vec<tutti_aiff::Marker>>) -> Self {
        self.markers = markers.into();
        self
    }

    /// Sets the instrument: the pitch and the loops that a sampler needs to play the file as notes.
    ///
    /// The positions of its loops are frames of the audio to export, as those of the
    /// [`markers`](Self::markers). A loop that is not completely in the file is left out, and
    /// counts in [`Report::omitted_loops`](crate::Report::omitted_loops).
    ///
    /// If the sample rate changes, the ends of the loops are rounded up to whole frames, which can
    /// be audible in short loops.
    ///
    /// # Examples
    ///
    /// The file is middle C (note 60):
    ///
    /// ```
    /// use tutti_export::tutti_aiff::Instrument;
    /// use tutti_export::{AiffOptions, AiffSampleFormat};
    ///
    /// let instrument = Instrument::new(60);
    /// let format = AiffOptions::new(AiffSampleFormat::I24).instrument(instrument);
    /// ```
    #[must_use]
    pub fn instrument(mut self, instrument: tutti_aiff::Instrument) -> Self {
        self.instrument = Some(instrument);
        self
    }

    /// Sets the texts that describe the file, such as its name, instead of any previous ones.
    ///
    /// See [`AiffOptions`] for an example.
    #[must_use]
    pub fn text_chunks(mut self, texts: tutti_aiff::TextChunks) -> Self {
        self.text_chunks = texts;
        self
    }
}

impl FlacOptions {
    /// Creates the settings of a file with the given samples.
    ///
    /// See [`FlacOptions`] for an example.
    #[must_use]
    pub fn new(sample_format: FlacSampleFormat) -> Self {
        Self {
            sample_format,
            compression_level: CompressionLevel::default(),
            comment_fields: Vec::new(),
            pictures: Vec::new(),
        }
    }

    /// Sets how much time is spent to make the file smaller. The sound is the same at every level.
    ///
    /// See [`FlacOptions`] for an example.
    #[must_use]
    pub fn compression_level(mut self, level: CompressionLevel) -> Self {
        self.compression_level = level;
        self
    }

    /// Sets the texts that describe the file, such as its title, instead of any previous ones.
    ///
    /// See [`FlacOptions`] for an example.
    #[must_use]
    pub fn comment_fields(mut self, fields: impl Into<Vec<tutti_flac::CommentField>>) -> Self {
        self.comment_fields = fields.into();
        self
    }

    /// Sets the pictures, such as the front cover, instead of any previous ones.
    ///
    /// # Examples
    ///
    /// A front cover from the bytes of a PNG file:
    ///
    /// ```no_run
    /// use tutti_export::tutti_flac::{Picture, PictureKind};
    /// use tutti_export::{FlacOptions, FlacSampleFormat};
    ///
    /// fn with_cover(png: Vec<u8>) -> FlacOptions {
    ///     let cover = Picture::new(PictureKind::FrontCover, "image/png", png);
    ///     FlacOptions::new(FlacSampleFormat::I24).pictures([cover])
    /// }
    /// ```
    #[must_use]
    pub fn pictures(mut self, pictures: impl Into<Vec<tutti_flac::Picture>>) -> Self {
        self.pictures = pictures.into();
        self
    }
}

impl VorbisOptions {
    /// Creates the settings of a file with the default quality.
    ///
    /// See [`VorbisOptions`] for an example.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets how close the file sounds to the audio. A higher quality makes the file larger.
    ///
    /// See [`VorbisOptions`] for an example.
    #[must_use]
    pub fn quality(mut self, quality: Quality) -> Self {
        self.quality = quality;
        self
    }

    /// Sets the texts that describe the file, such as its title, and its pictures, instead of any
    /// previous ones.
    ///
    /// See [`VorbisOptions`] for an example.
    #[must_use]
    pub fn comment_fields(mut self, fields: impl Into<Vec<tutti_vorbis::CommentField>>) -> Self {
        self.comment_fields = fields.into();
        self
    }
}

impl Mp3Options {
    /// Creates the settings of a file with the default bit rate.
    ///
    /// See [`Mp3Options`] for an example.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the bit rate: how many bits a second of sound takes in the file.
    ///
    /// The default is 256000, or 160000 for sample rates below 32 kHz.
    ///
    /// The quality of a variable bit rate is a [`tutti_mp3::Quality`], and not the
    /// [`Quality`] of Ogg Vorbis files.
    ///
    /// See [`Mp3Options`] for an example.
    #[must_use]
    pub fn bit_rate(mut self, bit_rate: BitRate) -> Self {
        self.bit_rate = Some(bit_rate);
        self
    }

    /// Sets the frames of the ID3v2.4 tag, such as the title and pictures, instead of any previous
    /// ones.
    ///
    /// Any times in them are not converted to the range of the file.
    ///
    /// See [`Mp3Options`] for an example.
    #[must_use]
    pub fn id3v2_frames(mut self, frames: impl Into<Vec<tutti_mp3::Id3v2Frame>>) -> Self {
        self.id3v2_frames = frames.into();
        self
    }
}

impl From<WavOptions> for Format {
    fn from(options: WavOptions) -> Self {
        Self::Wav(options)
    }
}

impl From<AiffOptions> for Format {
    fn from(options: AiffOptions) -> Self {
        Self::Aiff(options)
    }
}

impl From<FlacOptions> for Format {
    fn from(options: FlacOptions) -> Self {
        Self::Flac(options)
    }
}

impl From<VorbisOptions> for Format {
    fn from(options: VorbisOptions) -> Self {
        Self::Vorbis(options)
    }
}

impl From<Mp3Options> for Format {
    fn from(options: Mp3Options) -> Self {
        Self::Mp3(options)
    }
}

/// The order of the speakers in WAV, FLAC and MP3 files, which is the one of the WAV channel mask.
const MASK_ORDER: [Speaker; 18] = [
    Speaker::FrontLeft,
    Speaker::FrontRight,
    Speaker::FrontCenter,
    Speaker::LowFrequency,
    Speaker::BackLeft,
    Speaker::BackRight,
    Speaker::FrontLeftOfCenter,
    Speaker::FrontRightOfCenter,
    Speaker::BackCenter,
    Speaker::SideLeft,
    Speaker::SideRight,
    Speaker::TopCenter,
    Speaker::TopFrontLeft,
    Speaker::TopFrontCenter,
    Speaker::TopFrontRight,
    Speaker::TopBackLeft,
    Speaker::TopBackCenter,
    Speaker::TopBackRight,
];

/// The order of the speakers in Ogg Vorbis files. Each layout of the specification has some of
/// them.
const VORBIS_ORDER: [Speaker; 9] = [
    Speaker::FrontLeft,
    Speaker::FrontCenter,
    Speaker::FrontRight,
    Speaker::SideLeft,
    Speaker::SideRight,
    Speaker::BackLeft,
    Speaker::BackRight,
    Speaker::BackCenter,
    Speaker::LowFrequency,
];

impl Format {
    /// Returns `channels` in the order in which a file stores them, and for each channel of the
    /// file its index in `channels`.
    pub(crate) fn file_order(&self, channels: ChannelMap) -> (ChannelMap, Vec<usize>) {
        let mut order: Vec<usize> = (0..channels.channels().count()).collect();
        let file_order: &[Speaker] = match self {
            Self::Wav(_) | Self::Flac(_) | Self::Mp3(_) => &MASK_ORDER,
            Self::Vorbis(_) => &VORBIS_ORDER,
            // An AIFF file can have any order.
            Self::Aiff(_) => return (channels, order),
        };
        let ChannelMap::Speakers(arrangement) = channels else {
            return (channels, order);
        };
        let mut speakers = arrangement.as_slice().to_vec();
        if matches!(self, Self::Vorbis(_)) {
            name_surround_back(&mut speakers);
        }
        // Speakers that the format does not have stay behind the others. The encoder decides whether
        // it supports them.
        order.sort_by_key(|&channel| {
            let mut positions = file_order.iter();
            let position = positions.position(|&speaker| speaker == speakers[channel]);
            position.unwrap_or(file_order.len())
        });
        let sorted = SpeakerArrangement::new(order.iter().map(|&channel| speakers[channel]))
            .expect("the speakers are those of another arrangement");
        (sorted.into(), order)
    }
}

/// Replaces side speakers by back speakers if there are none at the back.
fn name_surround_back(speakers: &mut [Speaker]) {
    let is_back = |speaker: &Speaker| {
        matches!(
            speaker,
            Speaker::BackLeft | Speaker::BackRight | Speaker::BackCenter
        )
    };
    if speakers.iter().any(is_back) {
        return;
    }
    for speaker in speakers {
        match speaker {
            Speaker::SideLeft => *speaker = Speaker::BackLeft,
            Speaker::SideRight => *speaker = Speaker::BackRight,
            _ => {}
        }
    }
}
