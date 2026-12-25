//! The file formats and their settings.

use tutti_buffers::{ChannelMap, Speaker, SpeakerArrangement};
use tutti_flac::CompressionLevel;

/// A file format and its settings.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Format {
    /// WAV, or RF64 for larger files.
    Wav(WavOptions),
    /// AIFF, or AIFF-C for floats.
    Aiff(AiffOptions),
    /// FLAC.
    Flac(FlacOptions),
}

/// A sample format of a WAV file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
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

/// A sample format of an AIFF file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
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

/// A sample format of a FLAC file, which cannot store floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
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

/// The settings of a WAV file.
#[derive(Clone, Debug, PartialEq)]
pub struct WavOptions {
    pub(crate) sample_format: WavSampleFormat,
    pub(crate) allows_rf64: bool,
}

/// The settings of an AIFF file.
#[derive(Clone, Debug, PartialEq)]
pub struct AiffOptions {
    pub(crate) sample_format: AiffSampleFormat,
}

/// The settings of a FLAC file.
#[derive(Clone, Debug, PartialEq)]
pub struct FlacOptions {
    pub(crate) sample_format: FlacSampleFormat,
    pub(crate) compression_level: CompressionLevel,
}

impl WavOptions {
    /// Creates the settings of a file with the given samples.
    #[must_use]
    pub fn new(sample_format: WavSampleFormat) -> Self {
        Self {
            sample_format,
            allows_rf64: true,
        }
    }

    /// Sets whether a file of more than 4 GiB becomes an RF64 file, which some programs cannot read.
    /// Otherwise such a file is an error. The default is `true`.
    #[must_use]
    pub fn allow_rf64(mut self, allows_rf64: bool) -> Self {
        self.allows_rf64 = allows_rf64;
        self
    }
}

impl AiffOptions {
    /// Creates the settings of a file with the given samples.
    #[must_use]
    pub fn new(sample_format: AiffSampleFormat) -> Self {
        Self { sample_format }
    }
}

impl FlacOptions {
    /// Creates the settings of a file with the given samples.
    #[must_use]
    pub fn new(sample_format: FlacSampleFormat) -> Self {
        Self {
            sample_format,
            compression_level: CompressionLevel::default(),
        }
    }

    /// Sets how much time is spent to make the file smaller.
    #[must_use]
    pub fn compression_level(mut self, level: CompressionLevel) -> Self {
        self.compression_level = level;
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

/// The order of the speakers in WAV and FLAC files, which is the one of the WAV channel mask.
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

impl Format {
    /// Returns `channels` in the order in which a file stores them, and for each channel of the file
    /// its index in `channels`.
    pub(crate) fn file_order(&self, channels: ChannelMap) -> (ChannelMap, Vec<usize>) {
        let mut order: Vec<usize> = (0..channels.channels().count()).collect();
        let (Self::Wav(_) | Self::Flac(_), ChannelMap::Speakers(arrangement)) = (self, channels)
        else {
            return (channels, order);
        };
        let speakers = arrangement.as_slice();
        // Speakers without a bit in the mask stay behind the others. The encoder decides whether it
        // supports them.
        order.sort_by_key(|&channel| {
            let mut positions = MASK_ORDER.iter();
            let position = positions.position(|&speaker| speaker == speakers[channel]);
            position.unwrap_or(MASK_ORDER.len())
        });
        let sorted = SpeakerArrangement::new(order.iter().map(|&channel| speakers[channel]))
            .expect("the speakers are those of another arrangement");
        (sorted.into(), order)
    }
}
