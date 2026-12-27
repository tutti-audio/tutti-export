//! What saving settings does beyond the derives. It refuses the metadata, which belongs to one
//! file, while saved settings are used for many, and it names the setting of no dither.

use serde::de::{Deserialize, Deserializer};
use serde::ser::{Error, Serialize, Serializer};
use tutti_aiff::TextChunks;
use tutti_dsp_quantization::DitherShape;

/// The name of no dither.
#[derive(serde::Serialize, serde::Deserialize)]
enum NoDither {
    Off,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum SavedDither {
    Off(NoDither),
    Shape(DitherShape),
}

pub(crate) fn serialize_dither<S: Serializer>(
    dither: &Option<DitherShape>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match dither {
        Some(shape) => shape.serialize(serializer),
        None => NoDither::Off.serialize(serializer),
    }
}

pub(crate) fn deserialize_dither<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<DitherShape>, D::Error> {
    Ok(match SavedDither::deserialize(deserializer)? {
        SavedDither::Off(_) => None,
        SavedDither::Shape(shape) => Some(shape),
    })
}

fn refuse<S: Serializer>(kind: &str) -> Result<S::Ok, S::Error> {
    Err(S::Error::custom(format_args!(
        "settings with {kind} cannot be saved: {kind} belong to one file"
    )))
}

pub(crate) fn no_texts(texts: &TextChunks) -> bool {
    *texts == TextChunks::default()
}

pub(crate) fn markers<T: ?Sized, S: Serializer>(_: &T, _: S) -> Result<S::Ok, S::Error> {
    refuse::<S>("markers")
}

pub(crate) fn instrument<T: ?Sized, S: Serializer>(_: &T, _: S) -> Result<S::Ok, S::Error> {
    refuse::<S>("instruments")
}

pub(crate) fn broadcast_extension<T: ?Sized, S: Serializer>(
    _: &T,
    _: S,
) -> Result<S::Ok, S::Error> {
    refuse::<S>("broadcast extensions")
}

pub(crate) fn info<T: ?Sized, S: Serializer>(_: &T, _: S) -> Result<S::Ok, S::Error> {
    refuse::<S>("info texts")
}

pub(crate) fn text_chunks<T: ?Sized, S: Serializer>(_: &T, _: S) -> Result<S::Ok, S::Error> {
    refuse::<S>("text chunks")
}

pub(crate) fn comment_fields<T: ?Sized, S: Serializer>(_: &T, _: S) -> Result<S::Ok, S::Error> {
    refuse::<S>("comment fields")
}

pub(crate) fn pictures<T: ?Sized, S: Serializer>(_: &T, _: S) -> Result<S::Ok, S::Error> {
    refuse::<S>("pictures")
}

pub(crate) fn id3v2_frames<T: ?Sized, S: Serializer>(_: &T, _: S) -> Result<S::Ok, S::Error> {
    refuse::<S>("ID3v2 frames")
}
