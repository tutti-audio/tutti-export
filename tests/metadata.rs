//! Tests of texts, pictures, markers, loops and the broadcast extension.

use std::io::Cursor;
use std::ops::{Range, RangeBounds};

use tutti_buffers::{AudioBuf, Planes};
use tutti_export::{
    AiffOptions, AiffSampleFormat, ExportError, ExportOptions, FlacOptions, FlacSampleFormat,
    Format, Mp3Options, ProcessError, RenderSpec, Report, VorbisOptions, WavOptions,
    WavSampleFormat, tutti_aiff, tutti_flac, tutti_mp3, tutti_vorbis, tutti_wav,
};
use tutti_units::{Cents, Frame, SampleRate, Samples};

const RATE: SampleRate = SampleRate::HZ_48000;

fn frames(range: Range<u64>) -> Range<Frame> {
    Frame::new(range.start)..Frame::new(range.end)
}

fn wav_options() -> WavOptions {
    WavOptions::new(WavSampleFormat::I16)
}

fn aiff_options() -> AiffOptions {
    AiffOptions::new(AiffSampleFormat::I16)
}

/// Exports 1000 frames after a latency of 7.
fn export(options: &ExportOptions) -> Vec<u8> {
    export_after_latency(options, ..)
}

/// Exports the frames of `range` of 1000 frames after a latency of 7.
fn export_after_latency(options: &ExportOptions, range: impl RangeBounds<Frame>) -> Vec<u8> {
    let audio = AudioBuf::from_mono(RATE, &[0.1f32; 1007]);
    let render = RenderSpec::new(audio.spec())
        .latency(Samples::new(7))
        .range(range);
    let mut exporter = options.create(Cursor::new(Vec::new()), render).unwrap();
    exporter.write(audio.as_planes()).unwrap();
    let (file, _) = exporter.finish().unwrap();
    file.into_inner()
}

/// Exports the frames of `range` of `audio`.
fn export_range(
    options: &ExportOptions,
    audio: &AudioBuf<f32>,
    range: impl RangeBounds<Frame>,
) -> Result<(Cursor<Vec<u8>>, Report), ExportError> {
    let render = RenderSpec::new(audio.spec()).range(range);
    let mut exporter = options.create(Cursor::new(Vec::new()), render)?;
    exporter.write(audio.as_planes())?;
    exporter.finish()
}

fn wav_marker(position: u64, len: usize) -> tutti_wav::Marker {
    let mut marker = tutti_wav::Marker::new(Frame::new(position), format!("{position}+{len}"));
    marker.len = Samples::new(len);
    marker.comment = b"comment".to_vec();
    marker
}

/// Returns the name, position and length of each marker in the file.
fn wav_markers(file: &[u8]) -> Vec<(String, u64, usize)> {
    let Some(markers) = tutti_wav::Markers::parse(file).unwrap() else {
        return Vec::new();
    };
    assert_eq!(markers.faults, []);
    let markers = markers.markers.into_iter().map(|marker| {
        assert_eq!(marker.comment, b"comment");
        let name = String::from_utf8(marker.name).unwrap();
        (name, marker.position.get(), marker.len.get())
    });
    markers.collect()
}

#[test]
fn positions_follow_the_range() {
    let markers = [
        wav_marker(99, 0),
        wav_marker(100, 0),
        wav_marker(300, 0),
        wav_marker(301, 0),
        wav_marker(50, 50),
        wav_marker(50, 60),
        wav_marker(150, 20),
        wav_marker(290, 500),
        wav_marker(300, 5),
        wav_marker(0, 1000),
    ];
    let options = ExportOptions::new(wav_options().markers(markers));
    let expected = [
        ("100+0", 0, 0),
        ("300+0", 200, 0),
        ("50+60", 0, 10),
        ("150+20", 50, 20),
        ("290+500", 190, 10),
        ("0+1000", 0, 200),
    ];
    let expected = expected.map(|(name, position, len)| (name.to_owned(), position, len));
    let file = export_after_latency(&options, frames(100..300));
    assert_eq!(wav_markers(&file), expected);
}

/// Without an end of the range, the end of the audio decides which markers are in the file.
#[test]
fn positions_with_unknown_end() {
    let markers = [
        wav_marker(5, 0),
        wav_marker(1000, 0),
        wav_marker(1001, 0),
        wav_marker(990, 90),
    ];
    let options = ExportOptions::new(wav_options().markers(markers.clone()));
    let expected = [
        ("1000+0".to_owned(), 990, 0),
        ("990+90".to_owned(), 980, 10),
    ];
    let file = export_after_latency(&options, Frame::new(10)..);
    assert_eq!(wav_markers(&file), expected);

    let aiff = |position| tutti_aiff::Marker::new(Frame::new(position), "marker");
    let aiff_options = aiff_options().markers([aiff(5), aiff(1000), aiff(1001)]);
    let file = export_after_latency(&ExportOptions::new(aiff_options), Frame::new(10)..);
    let markers = tutti_aiff::Markers::parse(&file).unwrap().unwrap().markers;
    assert_eq!(markers, [aiff(990)]);

    // The audio ends before the range starts, inside a region.
    let options = ExportOptions::new(wav_options().markers([wav_marker(10, 5000)]));
    let audio = AudioBuf::from_mono(RATE, &[0.1f32; 1000]);
    let result = export_range(&options, &audio, Frame::new(2000)..);
    assert!(matches!(
        result,
        Err(ExportError::Process(ProcessError::TooFewFrames { .. }))
    ));
}

#[test]
fn positions_at_another_rate() {
    let markers = [
        wav_marker(100, 0),
        wav_marker(201, 100),
        wav_marker(1000, 0),
    ];
    let mut options = ExportOptions::new(wav_options().markers(markers));
    options.sample_rate(SampleRate::HZ_96000);
    let expected = [
        ("100+0".to_owned(), 0, 0),
        ("201+100".to_owned(), 202, 200),
        ("1000+0".to_owned(), 1800, 0),
    ];
    let file = export_after_latency(&options, Frame::new(100)..);
    assert_eq!(wav_markers(&file), expected);
}

/// The start is at 1.84 frames at the rate of the file, and the marker at 11.94. So they are at frames
/// 2 and 12, although they are more than 10 frames apart.
#[test]
fn positions_are_rounded_in_the_whole_audio() {
    let mut options = ExportOptions::new(wav_options().markers([wav_marker(13, 0)]));
    options.sample_rate(SampleRate::HZ_44100);
    assert_eq!(
        wav_markers(&export_after_latency(&options, Frame::new(2)..)),
        [("13+0".to_owned(), 10, 0)]
    );
}

/// Metadata that is far after the audio is not an error, also if the end is not known.
#[test]
fn far_positions() {
    let mut instrument = tutti_wav::Instrument::new(60);
    instrument.loops = vec![tutti_wav::Loop::new(frames(0..1 << 33))];
    let audio = AudioBuf::from_mono(RATE, &[0.1f32; 100]);
    for allows_rf64 in [true, false] {
        let markers = [wav_marker(0, usize::MAX), wav_marker(1 << 33, 0)];
        let format = wav_options()
            .allow_rf64(allows_rf64)
            .markers(markers)
            .instrument(instrument.clone());
        let options = ExportOptions::new(format);
        for has_end in [false, true] {
            let result = if has_end {
                export_range(&options, &audio, ..Frame::new(100))
            } else {
                export_range(&options, &audio, ..)
            };
            let (file, report) = result.unwrap();
            let markers = wav_markers(&file.into_inner());
            assert_eq!(markers, [(format!("0+{}", usize::MAX), 0, 100)]);
            assert_eq!((report.omitted_markers, report.omitted_loops), (1, 1));
        }
    }

    let mut instrument = tutti_aiff::Instrument::new(60);
    instrument.release_loop = Some(tutti_aiff::Loop::new(frames(0..1 << 33)));
    let format = aiff_options()
        .markers([tutti_aiff::Marker::new(Frame::new(1 << 33), "far")])
        .instrument(instrument);
    let options = ExportOptions::new(format);
    let (_, report) = options.export(Cursor::new(Vec::new()), &audio).unwrap();
    assert_eq!((report.omitted_markers, report.omitted_loops), (1, 1));
}

#[test]
fn audio_without_frames() {
    let format = wav_options().markers([wav_marker(0, 0), wav_marker(0, 5), wav_marker(1, 0)]);
    let audio = AudioBuf::from_mono(RATE, &[0.0f32; 0]);
    let options = ExportOptions::new(format);
    for has_end in [false, true] {
        let result = if has_end {
            export_range(&options, &audio, ..Frame::ZERO)
        } else {
            export_range(&options, &audio, ..)
        };
        let (file, report) = result.unwrap();
        let markers = wav_markers(&file.into_inner());
        assert_eq!(markers, [("0+0".to_owned(), 0, 0)]);
        assert_eq!(report.omitted_markers, 2);
    }
}

#[test]
fn wav_loops() {
    let region = |range| {
        let mut region = tutti_wav::Loop::new(frames(range));
        region.fraction = 0.25;
        region
    };
    let export = |range: Range<u64>, rate, loops: Vec<tutti_wav::Loop>| {
        let mut instrument = tutti_wav::Instrument::new(61);
        instrument.base_note_offset = Cents::new(25.0);
        instrument.loops = loops;
        let mut options = ExportOptions::new(wav_options().instrument(instrument));
        options.sample_rate(rate);
        let file = export_after_latency(&options, frames(range));
        let instrument = tutti_wav::Instrument::parse(&file).unwrap().unwrap();
        assert_eq!(instrument.base_note, Some(61));
        assert!((instrument.base_note_offset.get() - 25.0).abs() < 1e-6);
        let loops = instrument.loops.into_iter();
        loops
            .map(|region| (region.frames, region.fraction))
            .collect::<Vec<_>>()
    };
    let loops = vec![region(100..300), region(99..200), region(200..301)];
    assert_eq!(
        export(100..300, RATE, loops),
        [(frames(0..200), 0.25)],
        "loops that are cut are left out"
    );
    let loops = vec![region(150..250), region(151..152)];
    assert_eq!(
        export(100..300, SampleRate::new(24_000.0).unwrap(), loops),
        [(frames(25..75), 0.0)],
        "a loop without frames is left out"
    );
}

#[test]
fn broadcast_extension() {
    let mut extension = tutti_wav::BroadcastExtension::new();
    extension.description = b"Take 3".to_vec();
    extension.time_reference = Frame::new(48_000);
    let mut options = ExportOptions::new(wav_options().broadcast_extension(extension));
    let time_reference = |options: &ExportOptions, start: u64, end: Option<u64>| {
        let start = Frame::new(start);
        let file = match end {
            Some(end) => export_after_latency(options, start..Frame::new(end)),
            None => export_after_latency(options, start..),
        };
        let extension = tutti_wav::BroadcastExtension::parse(&file);
        let extension = extension.unwrap().unwrap();
        assert_eq!(extension.description, b"Take 3");
        extension.time_reference.get()
    };
    assert_eq!(time_reference(&options, 0, None), 48_000);
    assert_eq!(time_reference(&options, 480, None), 48_480);
    options.sample_rate(SampleRate::HZ_44100);
    assert_eq!(time_reference(&options, 480, None), 44_541);

    // The second file starts where the first one ends.
    let mut extension = tutti_wav::BroadcastExtension::new();
    extension.description = b"Take 3".to_vec();
    extension.time_reference = Frame::new(1);
    let mut options = ExportOptions::new(wav_options().broadcast_extension(extension));
    options.sample_rate(SampleRate::HZ_44100);
    // The first file has 12 frames, because the end is at 11.03.
    assert_eq!(time_reference(&options, 0, Some(12)), 1);
    assert_eq!(time_reference(&options, 12, None), 13);
}

#[test]
fn texts() {
    let texts = [tutti_wav::InfoText {
        id: tutti_wav::InfoId::NAME,
        text: b"Morning".to_vec(),
    }];
    let file = export(&ExportOptions::new(wav_options().info(texts.clone())));
    let info = tutti_wav::Info::parse(&file).unwrap().unwrap();
    assert_eq!(info.texts, texts);

    let mut texts = tutti_aiff::TextChunks::default();
    texts.name = Some(b"Morning".to_vec());
    let options = aiff_options().text_chunks(texts.clone());
    let file = export(&ExportOptions::new(options));
    assert_eq!(tutti_aiff::TextChunks::parse(&file).unwrap(), Some(texts));

    let picture =
        tutti_flac::Picture::new(tutti_flac::PictureKind::FrontCover, "image/png", [1; 9]);
    let options = FlacOptions::new(FlacSampleFormat::I16)
        .comment_fields([tutti_flac::CommentField::new("TITLE", "Morning")])
        .pictures([picture.clone()]);
    let file = export(&ExportOptions::new(options));
    let mut decoder = tutti_flac::Decoder::new(tutti_flac::SliceReader::new(&file)).unwrap();
    let comment = decoder.vorbis_comment().unwrap().unwrap();
    assert_eq!(comment.get("title"), Some("Morning"));
    assert_eq!(decoder.pictures().unwrap(), [picture]);

    let fields = [tutti_vorbis::CommentField::new("TITLE", "Morning")];
    let options = VorbisOptions::new().comment_fields(fields);
    let file = export(&ExportOptions::new(options));
    let mut decoder = tutti_vorbis::Decoder::new(tutti_vorbis::SliceReader::new(&file)).unwrap();
    assert_eq!(
        decoder.comment_header().unwrap().get("title"),
        Some("Morning")
    );

    let frames = [
        tutti_mp3::Id3v2Frame::text(*b"TIT2", "Morning"),
        tutti_mp3::Id3v2Frame::text(*b"TPE1", "Ada"),
    ];
    let options = Mp3Options::new().id3v2_frames(frames.clone());
    let file = export(&ExportOptions::new(options));
    let mut decoder = tutti_mp3::Decoder::new(tutti_mp3::SliceReader::new(&file)).unwrap();
    assert_eq!(decoder.id3v2_tag().unwrap().unwrap().frames, frames);
}

/// The sustain loop of an AIFF file is stored with markers of its own.
#[test]
fn aiff_loops() {
    let export = |sustain: Range<u64>, release: Range<u64>| {
        let mut instrument = tutti_aiff::Instrument::new(69);
        instrument.sustain_loop = Some(tutti_aiff::Loop::new(frames(sustain)));
        instrument.release_loop = Some(tutti_aiff::Loop::new(frames(release)));
        let options = aiff_options()
            .instrument(instrument)
            .markers([tutti_aiff::Marker::new(Frame::new(120), "Verse")]);
        let file = export_after_latency(&ExportOptions::new(options), Frame::new(100)..);
        let markers = tutti_aiff::Markers::parse(&file).unwrap().unwrap().markers;
        let verse = markers.iter().find(|marker| marker.name == b"Verse");
        assert_eq!(verse.unwrap().position, Frame::new(20));
        let instrument = tutti_aiff::Instrument::parse(&file).unwrap().unwrap();
        let frames = |region: Option<tutti_aiff::Loop>| region.map(|region| region.frames);
        (
            frames(instrument.sustain_loop),
            frames(instrument.release_loop),
        )
    };
    assert_eq!(
        export(100..200, 900..1000),
        (Some(frames(0..100)), Some(frames(800..900)))
    );
    assert_eq!(export(99..200, 900..1001), (None, None));
}

/// Metadata that the file cannot store is an error before anything is written.
#[test]
fn invalid_metadata() {
    let error = |format: Format| {
        let mut file = Cursor::new(Vec::new());
        let spec = AudioBuf::from_mono(RATE, &[0.0f32]).spec();
        let result = ExportOptions::new(format)
            .sample_rate(SampleRate::HZ_96000)
            .create::<_, f32>(&mut file, spec);
        let error = result.expect_err("the metadata is invalid");
        assert!(file.into_inner().is_empty());
        error
    };
    let wav = wav_options().markers([tutti_wav::Marker::new(Frame::new(1), "\0")]);
    assert!(matches!(error(wav.into()), ExportError::WavMetadata(_)));
    // A loop without frames, one that ends before its start, and one with an invalid fraction.
    for (start, end, fraction) in [(5, 5, 0.0), (9, 5, 0.0), (5, 9, 5.0), (5, 9, f64::NAN)] {
        let mut region = tutti_wav::Loop::new(frames(start..end));
        region.fraction = fraction;
        let mut instrument = tutti_wav::Instrument::new(60);
        instrument.loops = vec![region];
        let wav = wav_options().instrument(instrument);
        assert!(matches!(error(wav.into()), ExportError::WavMetadata(_)));
    }
    let mut instrument = tutti_aiff::Instrument::new(60);
    instrument.sustain_loop = Some(tutti_aiff::Loop::new(frames(5..5)));
    let aiff = aiff_options().instrument(instrument);
    assert!(matches!(error(aiff.into()), ExportError::AiffMetadata(_)));
    let flac = FlacOptions::new(FlacSampleFormat::I16)
        .comment_fields([tutti_flac::CommentField::new("=", "")]);
    assert!(matches!(error(flac.into()), ExportError::FlacMetadata(_)));
    let vorbis = VorbisOptions::new().comment_fields([tutti_vorbis::CommentField::new("=", "")]);
    assert!(matches!(
        error(vorbis.into()),
        ExportError::VorbisMetadata(_)
    ));
    let mp3 = Mp3Options::new().id3v2_frames([tutti_mp3::Id3v2Frame::text(*b"TIT2", "\0")]);
    assert!(matches!(error(mp3.into()), ExportError::Mp3Metadata(_)));
}

/// A file whose samples only just fit in 4 GiB becomes an RF64 file because of its metadata.
#[test]
fn metadata_counts_for_the_size() {
    let spec = AudioBuf::from_mono(RATE, &[0.0f32]).spec();
    let max = tutti_wav::Encoder::<i16>::new(spec)
        .unwrap()
        .remaining_frames();
    let header = |options: WavOptions| {
        let mut file = Cursor::new(Vec::new());
        let options = ExportOptions::new(options);
        let render = RenderSpec::new(spec).range(Frame::ZERO..Frame::new(max.get() as u64));
        let mut exporter = options.create::<_, f32>(&mut file, render)?;
        exporter.write(Planes::mono(&[0.0; 10]))?;
        drop(exporter);
        Ok::<_, ExportError>(file.into_inner())
    };
    let marker = || [wav_marker(1, 0)];
    let has_size_chunk = |file: &[u8]| file.windows(4).any(|id| id == b"JUNK" || id == b"ds64");
    assert!(!has_size_chunk(&header(wav_options()).unwrap()));
    assert!(has_size_chunk(
        &header(wav_options().markers(marker())).unwrap()
    ));
    assert!(matches!(
        header(wav_options().markers(marker()).allow_rf64(false)),
        Err(ExportError::TooLong { .. })
    ));
}
