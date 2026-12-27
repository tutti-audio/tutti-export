//! What a file has after the end of a song.

use tutti_units::{Db, Seconds};

/// The `max_silence` of [`ExportTail::until_quiet`].
const DEFAULT_MAX_SILENCE: Seconds = Seconds::new(2.0);

/// The `max_length` of [`ExportTail::until_quiet`].
const DEFAULT_MAX_LENGTH: Seconds = Seconds::new(30.0);

/// What a file has after the end of a song, where reverbs and echoes still sound.
///
/// A [`TailTrimmer`](crate::TailTrimmer) takes the blocks of the render from there and returns
/// those frames.
///
/// A time of [`f64::INFINITY`] seconds is no limit. One that is negative, negative infinity or not
/// a number is zero.
///
/// With the `serde` feature it can be saved. A format without infinite numbers, such as JSON, has
/// `null` for an infinite time, or a level of negative infinity. A level of positive infinity is an
/// error to save.
///
/// # Examples
///
/// The sound until it is quiet, and two frames of what comes after the song:
///
/// ```
/// use tutti_buffers::{ChannelMap, Planes, SignalSpec};
/// use tutti_export::{ExportTail, TailTrimmer};
/// use tutti_units::{Db, SampleRate, Seconds};
///
/// let quiet = ExportTail::until_quiet(Db::new(-90.0));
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
    /// The sound until it is quiet. [`until_quiet`](Self::until_quiet) makes one with the usual
    /// times.
    UntilQuiet {
        /// The level below which it is quiet, relative to full scale. -90 dB is about the smallest
        /// level of a file with 16 bits. With negative infinity, or a level that is not a number,
        /// only samples of zero are quiet.
        #[cfg_attr(
            feature = "serde",
            serde(
                serialize_with = "serialize_level",
                deserialize_with = "deserialize_level"
            )
        )]
        below: Db,
        /// The time for which it has to be quiet to have ended. That silence is not in the file,
        /// and a sound that returns after it is lost, so it must be longer than the longest echo.
        /// Less than one frame is one frame.
        ///
        /// The quiet frames are kept in memory until a loud one follows.
        #[cfg_attr(
            feature = "serde",
            serde(
                serialize_with = "serialize_time",
                deserialize_with = "deserialize_time"
            )
        )]
        max_silence: Seconds,
        /// The time after which the file ends although it is not quiet.
        ///
        /// A short [fade](crate::ExportOptions::fade_out) avoids a click there.
        #[cfg_attr(
            feature = "serde",
            serde(
                serialize_with = "serialize_time",
                deserialize_with = "deserialize_time"
            )
        )]
        max_length: Seconds,
    },
    /// The sound of this time, also if it is silent.
    Length(
        #[cfg_attr(
            feature = "serde",
            serde(
                serialize_with = "serialize_time",
                deserialize_with = "deserialize_time"
            )
        )]
        Seconds,
    ),
}

impl ExportTail {
    /// Creates the tail that ends when it is quieter than `below` for 2 seconds, or after 30
    /// seconds.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_export::ExportTail;
    /// use tutti_units::{Db, Seconds};
    ///
    /// let below = Db::new(-90.0);
    /// assert_eq!(
    ///     ExportTail::until_quiet(below),
    ///     ExportTail::UntilQuiet {
    ///         below,
    ///         max_silence: Seconds::new(2.0),
    ///         max_length: Seconds::new(30.0),
    ///     }
    /// );
    /// ```
    #[must_use]
    pub const fn until_quiet(below: Db) -> Self {
        Self::UntilQuiet {
            below,
            max_silence: DEFAULT_MAX_SILENCE,
            max_length: DEFAULT_MAX_LENGTH,
        }
    }
}

/// Saves what a time means: one that is negative or not a number is zero. JSON writes an infinite
/// one as `null`.
#[cfg(feature = "serde")]
fn serialize_time<S: serde::Serializer>(time: &Seconds, serializer: S) -> Result<S::Ok, S::Error> {
    let seconds = if time.get() > 0.0 { time.get() } else { 0.0 };
    serializer.serialize_f64(seconds)
}

#[cfg(feature = "serde")]
fn deserialize_time<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Seconds, D::Error> {
    deserialize_number(deserializer, f64::INFINITY).map(Seconds::new)
}

/// As [`serialize_time`], for a level: one that is not a number is negative infinity. Positive
/// infinity is an error, as JSON would write it as the `null` of negative infinity.
#[cfg(feature = "serde")]
fn serialize_level<S: serde::Serializer>(level: &Db, serializer: S) -> Result<S::Ok, S::Error> {
    let decibels = level.get();
    if decibels == f64::INFINITY {
        return Err(serde::ser::Error::custom(
            "a level of positive infinity cannot be saved",
        ));
    }
    serializer.serialize_f64(if decibels.is_nan() {
        f64::NEG_INFINITY
    } else {
        decibels
    })
}

#[cfg(feature = "serde")]
fn deserialize_level<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Db, D::Error> {
    deserialize_number(deserializer, f64::NEG_INFINITY).map(Db::new)
}

/// Reads a number, or `infinity` where a format such as JSON has `null` for it.
///
/// A binary format does not say what comes next, so it is asked for a float.
#[cfg(feature = "serde")]
fn deserialize_number<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
    infinity: f64,
) -> Result<f64, D::Error> {
    if deserializer.is_human_readable() {
        deserializer.deserialize_any(NumberVisitor { infinity })
    } else {
        <f64 as serde::Deserialize>::deserialize(deserializer)
    }
}

#[cfg(feature = "serde")]
struct NumberVisitor {
    infinity: f64,
}

#[cfg(feature = "serde")]
impl serde::de::Visitor<'_> for NumberVisitor {
    type Value = f64;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a number or null")
    }

    fn visit_f64<E>(self, number: f64) -> Result<f64, E> {
        Ok(number)
    }

    fn visit_i64<E>(self, number: i64) -> Result<f64, E> {
        Ok(number as f64)
    }

    fn visit_u64<E>(self, number: u64) -> Result<f64, E> {
        Ok(number as f64)
    }

    fn visit_unit<E>(self) -> Result<f64, E> {
        Ok(self.infinity)
    }
}
