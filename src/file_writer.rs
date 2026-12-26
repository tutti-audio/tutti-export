//! One type for the writers of all formats and sample formats.

use std::io::{Seek, SeekFrom, Write};

use tutti_buffers::{I24, Interleaved, InterleavedMut, Sample, SignalSpec};
use tutti_dsp_quantization::Quantizer;
use tutti_units::{Frame, Samples};

use crate::{
    AiffOptions, AiffSampleFormat, ExportError, FlacOptions, FlacSampleFormat, Format, WavOptions,
    WavSampleFormat,
};

/// A writer with a buffer for its samples.
pub(crate) struct Buffered<T, S> {
    /// The writers have very different sizes.
    writer: Box<T>,
    samples: Vec<S>,
}

/// A writer of one sample format.
pub(crate) trait SampleWriter<S: Sample>: Sized {
    type Inner;

    fn encode(&mut self, block: Interleaved<'_, S>) -> Result<(), ExportError>;

    /// Replaces the metadata by that of `format` if it is written after the samples.
    fn set_metadata(&mut self, format: &Format) -> Result<(), ExportError>;
    fn finish(self) -> Result<Self::Inner, ExportError>;
}

macro_rules! convert_error {
    ($($function:ident: $format:ident, $variant:ident;)*) => {
        $(
            fn $function(error: $format::WriteError) -> ExportError {
                match error {
                    $format::WriteError::Io(error) => ExportError::Io(error),
                    $format::WriteError::Encode(error) => ExportError::$variant(error),
                    error => ExportError::Io(std::io::Error::other(error)),
                }
            }
        )*
    };
}

convert_error! {
    wav_error: tutti_wav, Wav;
    aiff_error: tutti_aiff, Aiff;
    flac_error: tutti_flac, Flac;
    vorbis_error: tutti_vorbis, Vorbis;
    mp3_error: tutti_mp3, Mp3;
}

/// Sets the metadata of an encoder or a writer, which have the same methods.
macro_rules! set_wav_metadata {
    ($target:expr, $options:expr) => {{
        let options: &WavOptions = $options;
        $target.set_markers(&options.markers)?;
        $target.set_info(&options.info)?;
        if let Some(instrument) = &options.instrument {
            $target.set_instrument(instrument)?;
        }
        if let Some(extension) = &options.broadcast_extension {
            $target.set_broadcast_extension(extension)?;
        }
    }};
}

/// Sets the metadata of an encoder or a writer, which have the same methods.
macro_rules! set_aiff_metadata {
    ($target:expr, $options:expr) => {{
        let options: &AiffOptions = $options;
        $target.set_markers(&options.markers)?;
        $target.set_text_chunks(&options.text_chunks)?;
        if let Some(instrument) = &options.instrument {
            $target.set_instrument(instrument)?;
        }
    }};
}

/// A FLAC file has its metadata before the samples.
macro_rules! no_metadata {
    ($target:expr, $options:expr) => {{
        let _: &FlacOptions = $options;
    }};
}

macro_rules! impl_sample_writer {
    ($($format:ident, $sample_trait:ident, $convert_error:ident, $variant:ident, $set_metadata:ident;)*) => {
        $(
            impl<W: Write + Seek, S: $format::$sample_trait> SampleWriter<S>
                for $format::Writer<W, S>
            {
                type Inner = W;

                fn encode(&mut self, block: Interleaved<'_, S>) -> Result<(), ExportError> {
                    $format::Writer::encode(self, block).map_err($convert_error)
                }

                fn set_metadata(&mut self, format: &Format) -> Result<(), ExportError> {
                    if let Format::$variant(options) = format {
                        $set_metadata!(self, options);
                    }
                    Ok(())
                }

                fn finish(self) -> Result<W, ExportError> {
                    $format::Writer::finish(self).map_err($convert_error)
                }
            }
        )*
    };
}

impl_sample_writer! {
    tutti_wav, WavSample, wav_error, Wav, set_wav_metadata;
    tutti_aiff, AiffSample, aiff_error, Aiff, set_aiff_metadata;
    tutti_flac, FlacSample, flac_error, Flac, no_metadata;
}

impl<W: Write> SampleWriter<f32> for tutti_vorbis::Writer<W> {
    type Inner = W;

    fn encode(&mut self, block: Interleaved<'_, f32>) -> Result<(), ExportError> {
        tutti_vorbis::Writer::encode(self, block).map_err(vorbis_error)
    }

    fn set_metadata(&mut self, _: &Format) -> Result<(), ExportError> {
        // The metadata precedes the samples.
        Ok(())
    }

    fn finish(self) -> Result<W, ExportError> {
        tutti_vorbis::Writer::finish(self).map_err(vorbis_error)
    }
}

impl<W: Write + Seek> SampleWriter<f32> for tutti_mp3::Writer<W> {
    type Inner = W;

    fn encode(&mut self, block: Interleaved<'_, f32>) -> Result<(), ExportError> {
        tutti_mp3::Writer::encode(self, block).map_err(mp3_error)
    }

    fn set_metadata(&mut self, _: &Format) -> Result<(), ExportError> {
        // The metadata precedes the samples.
        Ok(())
    }

    fn finish(self) -> Result<W, ExportError> {
        tutti_mp3::Writer::finish(self).map_err(mp3_error)
    }
}

impl<S: Sample, T: SampleWriter<S>> Buffered<T, S> {
    fn new(writer: T) -> Self {
        Self {
            writer: Box::new(writer),
            samples: Vec::new(),
        }
    }

    fn encode(
        &mut self,
        block: Interleaved<'_, f64>,
        quantizer: &mut Quantizer<f64>,
    ) -> Result<u64, ExportError> {
        self.samples.resize(block.samples().len(), S::SILENCE);
        let output = InterleavedMut::new(&mut self.samples, block.channels())
            .expect("the buffer has the samples of `block`");
        let clipped_samples = quantizer
            .process(block, output)
            .expect("both blocks have the channels of the file");
        let samples = Interleaved::new(&self.samples, block.channels())
            .expect("the buffer has the samples of `block`");
        self.writer.encode(samples)?;
        Ok(clipped_samples)
    }
}

macro_rules! file_writer {
    ($($variant:ident: $writer:ty, $sample:ty;)*) => {
        /// A writer of any supported file.
        pub(crate) enum FileWriter<W> {
            $($variant(Buffered<$writer, $sample>),)*
        }

        impl<W: Write + Seek> FileWriter<W> {
            /// Quantizes `block` and writes it. Returns the number of samples that were clipped.
            pub(crate) fn encode(
                &mut self,
                block: Interleaved<'_, f64>,
                quantizer: &mut Quantizer<f64>,
            ) -> Result<u64, ExportError> {
                match self {
                    $(Self::$variant(writer) => writer.encode(block, quantizer),)*
                }
            }

            /// Replaces the metadata by that of `format` if it is written after the samples.
            pub(crate) fn set_metadata(&mut self, format: &Format) -> Result<(), ExportError> {
                match self {
                    $(Self::$variant(writer) => writer.writer.set_metadata(format),)*
                }
            }

            /// Completes the file and returns the inner writer.
            pub(crate) fn finish(self) -> Result<W, ExportError> {
                match self {
                    $(Self::$variant(writer) => SampleWriter::finish(*writer.writer),)*
                }
            }
        }
    };
}

file_writer! {
    WavU8: tutti_wav::Writer<W, u8>, u8;
    WavI16: tutti_wav::Writer<W, i16>, i16;
    WavI24: tutti_wav::Writer<W, I24>, I24;
    WavI32: tutti_wav::Writer<W, i32>, i32;
    WavF32: tutti_wav::Writer<W, f32>, f32;
    WavF64: tutti_wav::Writer<W, f64>, f64;
    AiffI8: tutti_aiff::Writer<W, i8>, i8;
    AiffI16: tutti_aiff::Writer<W, i16>, i16;
    AiffI24: tutti_aiff::Writer<W, I24>, I24;
    AiffI32: tutti_aiff::Writer<W, i32>, i32;
    AiffF32: tutti_aiff::Writer<W, f32>, f32;
    AiffF64: tutti_aiff::Writer<W, f64>, f64;
    FlacI8: tutti_flac::Writer<W, i8>, i8;
    FlacI16: tutti_flac::Writer<W, i16>, i16;
    FlacI24: tutti_flac::Writer<W, I24>, I24;
    FlacI32: tutti_flac::Writer<W, i32>, i32;
    Vorbis: tutti_vorbis::Writer<W>, f32;
    Mp3: tutti_mp3::Writer<W>, f32;
}

impl<W: Write + Seek> FileWriter<W> {
    /// Creates a writer for a file with `len` frames, or `None` if the length is not known.
    ///
    /// Everything is checked before the header is written, except for the length of the lossy
    /// formats, whose limits are years of audio.
    pub(crate) fn create(
        mut writer: W,
        format: &Format,
        spec: SignalSpec,
        len: Option<Frame>,
    ) -> Result<Self, ExportError> {
        if writer.seek(SeekFrom::End(0))? != 0 {
            return Err(ExportError::NotEmpty);
        }
        Ok(match format {
            Format::Wav(options) => match options.sample_format {
                WavSampleFormat::U8 => Self::WavU8(wav(writer, spec, len, options)?),
                WavSampleFormat::I16 => Self::WavI16(wav(writer, spec, len, options)?),
                WavSampleFormat::I24 => Self::WavI24(wav(writer, spec, len, options)?),
                WavSampleFormat::I32 => Self::WavI32(wav(writer, spec, len, options)?),
                WavSampleFormat::F32 => Self::WavF32(wav(writer, spec, len, options)?),
                WavSampleFormat::F64 => Self::WavF64(wav(writer, spec, len, options)?),
            },
            Format::Aiff(options) => match options.sample_format {
                AiffSampleFormat::I8 => Self::AiffI8(aiff(writer, spec, len, options)?),
                AiffSampleFormat::I16 => Self::AiffI16(aiff(writer, spec, len, options)?),
                AiffSampleFormat::I24 => Self::AiffI24(aiff(writer, spec, len, options)?),
                AiffSampleFormat::I32 => Self::AiffI32(aiff(writer, spec, len, options)?),
                AiffSampleFormat::F32 => Self::AiffF32(aiff(writer, spec, len, options)?),
                AiffSampleFormat::F64 => Self::AiffF64(aiff(writer, spec, len, options)?),
            },
            Format::Vorbis(options) => {
                let writer = tutti_vorbis::EncoderOptions::new()
                    .quality(options.quality)
                    .comment_fields(&options.comment_fields)?
                    .writer(writer, spec)
                    .map_err(tutti_vorbis::EncodeError::from)?;
                Self::Vorbis(Buffered::new(writer))
            }
            Format::Mp3(options) => {
                let mut encoder = tutti_mp3::EncoderOptions::new();
                encoder.id3v2_frames(&options.id3v2_frames)?;
                if let Some(bit_rate) = options.bit_rate {
                    encoder.bit_rate(bit_rate);
                }
                Self::Mp3(Buffered::new(
                    encoder.writer(writer, spec).map_err(mp3_error)?,
                ))
            }
            Format::Flac(options) => {
                let mut encoder = tutti_flac::EncoderOptions::new();
                encoder
                    .compression_level(options.compression_level)
                    .comment_fields(&options.comment_fields)?;
                for picture in &options.pictures {
                    encoder.picture(picture)?;
                }
                match options.sample_format {
                    FlacSampleFormat::I8 => Self::FlacI8(flac(writer, spec, len, &encoder)?),
                    FlacSampleFormat::I16 => Self::FlacI16(flac(writer, spec, len, &encoder)?),
                    FlacSampleFormat::I24 => Self::FlacI24(flac(writer, spec, len, &encoder)?),
                    FlacSampleFormat::I32 => Self::FlacI32(flac(writer, spec, len, &encoder)?),
                }
            }
        })
    }
}

/// Creates a WAV writer. A file that is known to fit in 4 GiB does not reserve space for 64-bit
/// sizes.
fn wav<W: Write + Seek, S: tutti_wav::WavSample>(
    writer: W,
    spec: SignalSpec,
    len: Option<Frame>,
    options: &WavOptions,
) -> Result<Buffered<tutti_wav::Writer<W, S>, S>, ExportError> {
    // The encoder checks everything before the writer writes the header.
    let check = |is_rf64: bool| -> Result<(), ExportError> {
        let encoder = if is_rf64 {
            tutti_wav::Encoder::<S>::new_rf64(spec)
        } else {
            tutti_wav::Encoder::<S>::new(spec)
        };
        let mut encoder = encoder.map_err(tutti_wav::EncodeError::from)?;
        set_wav_metadata!(encoder, options);
        len.map_or(Ok(()), |len| check_len(len, encoder.remaining_frames()))
    };
    let is_rf64 = options.allows_rf64 && (len.is_none() || check(false).is_err());
    check(is_rf64)?;
    let writer = if is_rf64 {
        tutti_wav::Writer::new_rf64(writer, spec)
    } else {
        tutti_wav::Writer::new(writer, spec)
    };
    let mut writer = writer.map_err(wav_error)?;
    set_wav_metadata!(writer, options);
    Ok(Buffered::new(writer))
}

fn aiff<W: Write + Seek, S: tutti_aiff::AiffSample>(
    writer: W,
    spec: SignalSpec,
    len: Option<Frame>,
    options: &AiffOptions,
) -> Result<Buffered<tutti_aiff::Writer<W, S>, S>, ExportError> {
    let mut encoder = tutti_aiff::Encoder::<S>::new(spec).map_err(tutti_aiff::EncodeError::from)?;
    set_aiff_metadata!(encoder, options);
    if let Some(len) = len {
        check_len(len, encoder.remaining_frames())?;
    }
    let mut writer = tutti_aiff::Writer::new(writer, spec).map_err(aiff_error)?;
    set_aiff_metadata!(writer, options);
    Ok(Buffered::new(writer))
}

fn flac<W: Write + Seek, S: tutti_flac::FlacSample>(
    writer: W,
    spec: SignalSpec,
    len: Option<Frame>,
    options: &tutti_flac::EncoderOptions,
) -> Result<Buffered<tutti_flac::Writer<W, S>, S>, ExportError> {
    let encoder = options
        .encoder::<S>(spec)
        .map_err(tutti_flac::EncodeError::from)?;
    if let Some(len) = len {
        check_len(len, encoder.remaining_frames())?;
    }
    let writer = options.writer(writer, spec);
    Ok(Buffered::new(writer.map_err(flac_error)?))
}

/// Returns an error if a file of `len` frames is too long.
fn check_len(frames: Frame, max: Samples) -> Result<(), ExportError> {
    // The encoders return `usize::MAX` if the number does not fit in it.
    if max.get() == usize::MAX || frames.get() <= max.get() as u64 {
        return Ok(());
    }
    Err(ExportError::TooLong {
        frames,
        max: Frame::new(max.get() as u64),
    })
}
