//! What saving settings refuses: the metadata, which belongs to one file, while saved settings
//! are used for many.

use serde::ser::{Error, Serializer};
use tutti_aiff::TextChunks;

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
