//! What the `serde` feature saves of an export's settings: the JSON that pins their names, what
//! reads back, and the metadata that is refused.

#![cfg(feature = "serde")]

use std::fmt::Debug;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tutti_buffers::ChannelMap;
use tutti_export::{
    AiffOptions, AiffSampleFormat, BitRate, CompressionLevel, DitherShape, ExportOptions,
    ExportTail, FadeLaw, FlacOptions, FlacSampleFormat, Format, Mp3Options, Normalization,
    ProcessorOptions, Quality, VorbisOptions, WavOptions, WavSampleFormat, tutti_aiff, tutti_flac,
    tutti_mp3, tutti_vorbis, tutti_wav,
};
use tutti_units::{Db, Frame, SampleRate, Samples, Seconds};

fn saves_as<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T, json: &str) {
    assert_eq!(serde_json::to_string(&value).unwrap(), json);
    assert_eq!(serde_json::from_str::<T>(json).unwrap(), value);
}

#[test]
fn settings_save_by_name_and_read_back() {
    saves_as(
        Format::from(WavOptions::new(WavSampleFormat::I24).allow_rf64(false)),
        r#"{"Wav":{"sample_format":"I24","allows_rf64":false}}"#,
    );
    saves_as(
        Format::from(AiffOptions::new(AiffSampleFormat::F32)),
        r#"{"Aiff":{"sample_format":"F32"}}"#,
    );
    saves_as(
        Format::from(
            FlacOptions::new(FlacSampleFormat::I16).compression_level(CompressionLevel::Best),
        ),
        r#"{"Flac":{"sample_format":"I16","compression_level":"Best"}}"#,
    );
    saves_as(
        Format::from(VorbisOptions::new().quality(Quality::new(0.5).unwrap())),
        r#"{"Vorbis":{"quality":0.5}}"#,
    );
    saves_as(
        Format::from(Mp3Options::new().bit_rate(BitRate::Constant(192_000))),
        r#"{"Mp3":{"bit_rate":{"Constant":192000}}}"#,
    );
    saves_as(
        Normalization::new(Db::new(-1.0)).loudness(Db::new(-14.0)),
        r#"{"max_true_peak":-1.0,"loudness":-14.0}"#,
    );

    let mut processor = ProcessorOptions::new();
    processor
        .sample_rate(SampleRate::HZ_44100)
        .latency(Samples::new(7))
        .range(Frame::new(10)..Frame::new(20));
    saves_as(
        processor,
        r#"{"channels":null,"sample_rate":44100.0,"latency":7,"start":10,"end":20}"#,
    );

    let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    options
        .gain(Db::new(-3.0))
        .max_true_peak(Db::new(-1.0))
        .fade_in(Samples::new(480), FadeLaw::EqualPower)
        .dither(DitherShape::Triangular)
        .dither_seed(5);
    saves_as(ExportTail::Cut, r#""Cut""#);
    saves_as(
        ExportTail::UntilQuiet {
            below: Db::new(-90.0),
            max_length: Seconds::new(1.5),
        },
        r#"{"UntilQuiet":{"below":-90.0,"max_length":1.5}}"#,
    );
    saves_as(ExportTail::Length(Seconds::new(2.0)), r#"{"Length":2.0}"#);
    saves_as(
        options,
        concat!(
            r#"{"format":{"Wav":{"sample_format":"I16","allows_rf64":true}},"#,
            r#""channels":null,"sample_rate":null,"#,
            r#""gain":-3.0,"max_true_peak":-1.0,"fade_in":{"len":480,"law":"EqualPower"},"#,
            r#""fade_out":null,"dither":"Triangular","seed":5}"#,
        ),
    );
}

#[test]
fn a_channel_map_reads_back() {
    let mut options = ProcessorOptions::new();
    options.channels(ChannelMap::STEREO);
    let json = serde_json::to_string(&options).unwrap();
    assert_eq!(
        serde_json::from_str::<ProcessorOptions>(&json).unwrap(),
        options
    );
}

#[test]
fn settings_with_a_default_read_an_empty_map_as_it() {
    let read = |json| serde_json::from_str::<Mp3Options>(json).unwrap();
    assert_eq!(read("{}"), Mp3Options::default());
    let read = serde_json::from_str::<VorbisOptions>("{}").unwrap();
    assert_eq!(read, VorbisOptions::default());
    let read = serde_json::from_str::<ProcessorOptions>("{}").unwrap();
    assert_eq!(read, ProcessorOptions::default());
}

#[test]
fn a_setting_without_a_default_is_required() {
    let options = ExportOptions::new(WavOptions::new(WavSampleFormat::I16));
    let whole = serde_json::to_value(&options).unwrap();
    for name in [
        "format",
        "channels",
        "sample_rate",
        "gain",
        "dither",
        "seed",
    ] {
        let mut left_out = whole.clone();
        left_out.as_object_mut().unwrap().remove(name);
        let read = serde_json::from_value::<ExportOptions>(left_out);
        assert!(read.is_err(), "without {name}: {read:?}");
    }
    let read = serde_json::from_str::<WavOptions>(r#"{"sample_format":"I16"}"#);
    assert!(read.is_err(), "{read:?}");
}

#[test]
fn a_value_out_of_range_is_refused() {
    for bad in [
        r#"{"Flac":{"sample_format":"I16","compression_level":"Most"}}"#,
        r#"{"Vorbis":{"quality":2.0}}"#,
    ] {
        let read = serde_json::from_str::<Format>(bad);
        assert!(read.is_err(), "{bad} reads as {read:?}");
    }
}

#[test]
fn settings_with_metadata_are_refused_by_its_kind() {
    let wav = || WavOptions::new(WavSampleFormat::I16);
    let aiff = || AiffOptions::new(AiffSampleFormat::I16);
    let flac = || FlacOptions::new(FlacSampleFormat::I16);
    let mut texts = tutti_aiff::TextChunks::default();
    texts.name = Some(b"Morning".to_vec());
    let info = tutti_wav::InfoText {
        id: tutti_wav::InfoId::NAME,
        text: b"Morning".to_vec(),
    };
    let picture =
        tutti_flac::Picture::new(tutti_flac::PictureKind::FrontCover, "image/png", [1; 9]);
    let cases: [(Format, &str); 11] = [
        (
            wav()
                .markers([tutti_wav::Marker::new(Frame::new(1), "Verse")])
                .into(),
            "markers",
        ),
        (
            wav().instrument(tutti_wav::Instrument::new(60)).into(),
            "instruments",
        ),
        (
            wav()
                .broadcast_extension(tutti_wav::BroadcastExtension::new())
                .into(),
            "broadcast extensions",
        ),
        (wav().info([info]).into(), "info texts"),
        (
            aiff()
                .markers([tutti_aiff::Marker::new(Frame::new(1), "Verse")])
                .into(),
            "markers",
        ),
        (
            aiff().instrument(tutti_aiff::Instrument::new(60)).into(),
            "instruments",
        ),
        (aiff().text_chunks(texts).into(), "text chunks"),
        (
            flac()
                .comment_fields([tutti_flac::CommentField::new("TITLE", "Morning")])
                .into(),
            "comment fields",
        ),
        (flac().pictures([picture]).into(), "pictures"),
        (
            VorbisOptions::new()
                .comment_fields([tutti_vorbis::CommentField::new("TITLE", "Morning")])
                .into(),
            "comment fields",
        ),
        (
            Mp3Options::new()
                .id3v2_frames([tutti_mp3::Id3v2Frame::text(*b"TIT2", "Morning")])
                .into(),
            "ID3v2 frames",
        ),
    ];
    for (format, kind) in cases {
        let mut options = ExportOptions::new(format);
        options.gain(Db::new(-3.0));
        let error = serde_json::to_string(&options).unwrap_err().to_string();
        assert!(
            error.contains(&format!("settings with {kind} cannot be saved")),
            "{kind}: {error}"
        );
    }
}
