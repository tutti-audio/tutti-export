//! One type for the writers of all formats and sample formats.

use std::io::{Seek, SeekFrom, Write};

use tutti_buffers::{I24, Interleaved, InterleavedMut, Sample, SignalSpec};
use tutti_dsp_quantization::Quantizer;
use tutti_units::{Frame, Samples};

use crate::{AiffSampleFormat, ExportError, FlacSampleFormat, Format, WavSampleFormat};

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
}

macro_rules! impl_sample_writer {
    ($($format:ident, $sample_trait:ident, $convert_error:ident;)*) => {
        $(
            impl<W: Write + Seek, S: $format::$sample_trait> SampleWriter<S>
                for $format::Writer<W, S>
            {
                type Inner = W;

                fn encode(&mut self, block: Interleaved<'_, S>) -> Result<(), ExportError> {
                    $format::Writer::encode(self, block).map_err($convert_error)
                }

                fn finish(self) -> Result<W, ExportError> {
                    $format::Writer::finish(self).map_err($convert_error)
                }
            }
        )*
    };
}

impl_sample_writer! {
    tutti_wav, WavSample, wav_error;
    tutti_aiff, AiffSample, aiff_error;
    tutti_flac, FlacSample, flac_error;
}

impl<W: Write> SampleWriter<f32> for tutti_vorbis::Writer<W> {
    type Inner = W;

    fn encode(&mut self, block: Interleaved<'_, f32>) -> Result<(), ExportError> {
        tutti_vorbis::Writer::encode(self, block).map_err(vorbis_error)
    }

    fn finish(self) -> Result<W, ExportError> {
        tutti_vorbis::Writer::finish(self).map_err(vorbis_error)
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
}

impl<W: Write + Seek> FileWriter<W> {
    /// Creates a writer for a file with `len` frames, or `None` if the length is not known.
    ///
    /// Everything is checked before the header is written.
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
            Format::Wav(options) => {
                let rf64 = options.allows_rf64;
                match options.sample_format {
                    WavSampleFormat::U8 => Self::WavU8(wav(writer, spec, len, rf64)?),
                    WavSampleFormat::I16 => Self::WavI16(wav(writer, spec, len, rf64)?),
                    WavSampleFormat::I24 => Self::WavI24(wav(writer, spec, len, rf64)?),
                    WavSampleFormat::I32 => Self::WavI32(wav(writer, spec, len, rf64)?),
                    WavSampleFormat::F32 => Self::WavF32(wav(writer, spec, len, rf64)?),
                    WavSampleFormat::F64 => Self::WavF64(wav(writer, spec, len, rf64)?),
                }
            }
            Format::Aiff(options) => match options.sample_format {
                AiffSampleFormat::I8 => Self::AiffI8(aiff(writer, spec, len)?),
                AiffSampleFormat::I16 => Self::AiffI16(aiff(writer, spec, len)?),
                AiffSampleFormat::I24 => Self::AiffI24(aiff(writer, spec, len)?),
                AiffSampleFormat::I32 => Self::AiffI32(aiff(writer, spec, len)?),
                AiffSampleFormat::F32 => Self::AiffF32(aiff(writer, spec, len)?),
                AiffSampleFormat::F64 => Self::AiffF64(aiff(writer, spec, len)?),
            },
            Format::Vorbis(options) => {
                let writer = tutti_vorbis::Writer::new(writer, spec, options.quality)
                    .map_err(tutti_vorbis::EncodeError::from)?;
                Self::Vorbis(Buffered::new(writer))
            }
            Format::Flac(options) => {
                let level = options.compression_level;
                match options.sample_format {
                    FlacSampleFormat::I8 => Self::FlacI8(flac(writer, spec, len, level)?),
                    FlacSampleFormat::I16 => Self::FlacI16(flac(writer, spec, len, level)?),
                    FlacSampleFormat::I24 => Self::FlacI24(flac(writer, spec, len, level)?),
                    FlacSampleFormat::I32 => Self::FlacI32(flac(writer, spec, len, level)?),
                }
            }
        })
    }
}

/// Creates a WAV writer. A file that is known to fit in 4 GiB does not reserve space for 64-bit sizes.
fn wav<W: Write + Seek, S: tutti_wav::WavSample>(
    writer: W,
    spec: SignalSpec,
    len: Option<Frame>,
    allows_rf64: bool,
) -> Result<Buffered<tutti_wav::Writer<W, S>, S>, ExportError> {
    let encoder = tutti_wav::Encoder::<S>::new(spec).map_err(tutti_wav::EncodeError::from)?;
    let fits = len.map(|len| check_len(len, encoder.remaining_frames()));
    let writer = match fits {
        Some(Ok(())) => tutti_wav::Writer::new(writer, spec),
        _ if allows_rf64 => tutti_wav::Writer::new_rf64(writer, spec),
        Some(Err(error)) => return Err(error),
        None => tutti_wav::Writer::new(writer, spec),
    };
    Ok(Buffered::new(writer.map_err(wav_error)?))
}

fn aiff<W: Write + Seek, S: tutti_aiff::AiffSample>(
    writer: W,
    spec: SignalSpec,
    len: Option<Frame>,
) -> Result<Buffered<tutti_aiff::Writer<W, S>, S>, ExportError> {
    let encoder = tutti_aiff::Encoder::<S>::new(spec).map_err(tutti_aiff::EncodeError::from)?;
    if let Some(len) = len {
        check_len(len, encoder.remaining_frames())?;
    }
    let writer = tutti_aiff::Writer::new(writer, spec).map_err(aiff_error)?;
    Ok(Buffered::new(writer))
}

fn flac<W: Write + Seek, S: tutti_flac::FlacSample>(
    writer: W,
    spec: SignalSpec,
    len: Option<Frame>,
    level: tutti_flac::CompressionLevel,
) -> Result<Buffered<tutti_flac::Writer<W, S>, S>, ExportError> {
    let encoder = tutti_flac::Encoder::<S>::new(spec).map_err(tutti_flac::EncodeError::from)?;
    if let Some(len) = len {
        check_len(len, encoder.remaining_frames())?;
    }
    let writer = tutti_flac::Writer::with_compression_level(writer, spec, level);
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
