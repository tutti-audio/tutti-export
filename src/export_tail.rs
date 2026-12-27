//! What a file has after the end of a song.

use tutti_units::{Db, Seconds};

/// What a file has after the end of a song, where reverbs and echoes still sound.
///
/// A [`TailTrimmer`](crate::TailTrimmer) takes the blocks of the render from there and returns
/// those frames.
///
/// With the `serde` feature it can be saved.
///
/// # Examples
///
/// Two frames of what comes after the song:
///
/// ```
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::{ExportTail, TailTrimmer};
/// use tutti_units::{SampleRate, Seconds};
///
/// let spec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);
/// let tail = ExportTail::Length(Seconds::new(2.0 / 48_000.0));
/// let mut trimmer = TailTrimmer::<f32>::new(spec, tail);
/// assert_eq!(trimmer.process(Planes::mono(&[0.5; 10]))?.plane(0), [0.5; 2]);
/// assert!(trimmer.is_finished());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ExportTail {
    /// Nothing: the file ends with the song. This is for loops, and for parts that are joined
    /// again.
    #[default]
    Cut,
    /// The sound until it is quiet.
    UntilQuiet {
        /// The level below which it is quiet, relative to full scale. -90 dB is about the smallest
        /// level of a file with 16 bits. With negative infinity, only samples of zero are quiet.
        ///
        /// The sound ends once it was quiet for
        /// [`max_silence`](crate::TailTrimmer::max_silence), and that silence is not in the file.
        below: Db,
        /// The time after which the file ends although it is not quiet.
        ///
        /// A short [fade](crate::ExportOptions::fade_out) avoids a click there.
        max_length: Seconds,
    },
    /// The sound of this time, also if it is silent.
    Length(Seconds),
}
