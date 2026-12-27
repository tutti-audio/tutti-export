//! Tests of the files that are exported.

use std::cell::Cell;
use std::io::{self, Cursor, Seek, SeekFrom, Write};

use tutti_buffers::{
    AudioBuf, ChannelCount, ChannelMap, Float, I24, Interleaved, Origin, Planes, Sample,
    SignalSpec, SoundSystem, Speaker, SpeakerArrangement,
};
use tutti_export::{
    AiffOptions, AiffSampleFormat, BitRate, CompressionLevel, DitherShape, ExportError,
    ExportOptions, FlacOptions, FlacSampleFormat, Format, Mp3Options, ProcessError,
    ProcessorOptions, Quality, RenderSpec, SpecError, VorbisOptions, WavOptions, WavSampleFormat,
};
use tutti_units::{Frame, SampleRate, Samples};

const RATE: SampleRate = SampleRate::HZ_48000;

fn stereo() -> SignalSpec {
    SignalSpec::new(ChannelMap::STEREO, RATE)
}

/// Returns noise of half the full scale.
fn noise<F: Float>(spec: SignalSpec, frames: usize) -> AudioBuf<F> {
    let mut state = 1u32;
    let channels = spec.channels.channels();
    let samples: Vec<F> = (0..frames * channels.count())
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            F::from_f64(f64::from(state.cast_signed()) / 2f64.powi(32))
        })
        .collect();
    let mut audio = AudioBuf::with_spec(spec, Origin::Stated);
    audio
        .append(Interleaved::new(&samples, channels).unwrap())
        .unwrap();
    audio
}

fn interleave<S: Sample>(audio: &AudioBuf<S>) -> Vec<S> {
    let mut samples = vec![S::SILENCE; audio.frames().get() * audio.channels().count()];
    audio.as_planes().interleave_into(&mut samples).unwrap();
    samples
}

fn export<F: tutti_export::RenderSample>(options: &ExportOptions, audio: &AudioBuf<F>) -> Vec<u8> {
    let (file, report) = options.export(Cursor::new(Vec::new()), audio).unwrap();
    assert_eq!(report.input_frames.get(), audio.frames().get() as u64);
    file.into_inner()
}

fn wav(sample_format: WavSampleFormat) -> ExportOptions {
    ExportOptions::new(WavOptions::new(sample_format))
}

/// Each sample format is the one of the file, and has the samples rounded without dither.
#[test]
fn all_sample_formats() {
    fn check<S: Sample>(format: impl Into<Format>, decode: impl Fn(&[u8]) -> AudioBuf<S>) {
        let audio = noise::<f64>(stereo(), 10_000);
        let mut options = ExportOptions::new(format);
        let file = export(options.dither(None), &audio);
        let expected: Vec<S> = interleave(&audio)
            .iter()
            .map(|sample| sample.convert_to())
            .collect();
        let decoded = decode(&file);
        assert_eq!(decoded.spec(), audio.spec());
        assert!(interleave(&decoded) == expected, "{options:?}");
    }
    macro_rules! check {
        ($format:ident, $options:ident, $samples:ident: $($variant:ident $sample:ty),*) => {
            $(check::<$sample>($options::new($samples::$variant), |file| {
                let file = $format::decode(file).unwrap();
                assert_eq!(file.format(), <$sample>::FORMAT);
                file.into_audio_buf()
            });)*
        };
    }
    check!(tutti_wav, WavOptions, WavSampleFormat: U8 u8, I16 i16, I24 I24, I32 i32, F32 f32, F64 f64);
    check!(tutti_aiff, AiffOptions, AiffSampleFormat: I8 i8, I16 i16, I24 I24, I32 i32, F32 f32, F64 f64);
    check!(tutti_flac, FlacOptions, FlacSampleFormat: I8 i8, I16 i16, I24 I24, I32 i32);
}

/// A file has the samples of the processor with the same options.
#[test]
fn audio_is_converted() {
    let audio = noise::<f32>(stereo(), 20_000);
    let mut processor = ProcessorOptions::new();
    let mut options = wav(WavSampleFormat::F32);
    processor
        .channels(ChannelMap::MONO)
        .sample_rate(SampleRate::HZ_44100)
        .latency(Samples::new(100))
        .range(Frame::new(5000)..Frame::new(15_001));
    options
        .channels(ChannelMap::MONO)
        .sample_rate(SampleRate::HZ_44100);
    let expected = processor.convert(&audio).unwrap();
    let render = RenderSpec::new(audio.spec())
        .latency(Samples::new(100))
        .range(Frame::new(5000)..Frame::new(15_001));
    let mut exporter = options.create(Cursor::new(Vec::new()), render).unwrap();
    exporter.write(audio.as_planes()).unwrap();
    let (file, _) = exporter.finish().unwrap();
    let file = tutti_wav::decode(&file.into_inner()).unwrap();
    assert!(file.into_audio_buf::<f32>().as_planes() == expected.as_planes());
}

#[test]
fn block_size_does_not_change_the_file() {
    let audio = noise::<f32>(stereo(), 20_000);
    let formats: [Format; 5] = [
        WavOptions::new(WavSampleFormat::I16).into(),
        AiffOptions::new(AiffSampleFormat::I24).into(),
        FlacOptions::new(FlacSampleFormat::I16).into(),
        VorbisOptions::new().into(),
        Mp3Options::new().into(),
    ];
    for format in formats {
        let mut options = ExportOptions::new(format);
        options.sample_rate(SampleRate::HZ_44100);
        let expected = options.export(Cursor::new(Vec::new()), &audio).unwrap();
        for block_len in [1, 777, 20_000] {
            let mut exporter = options
                .create(Cursor::new(Vec::new()), audio.spec())
                .unwrap();
            for start in (0..20_000).step_by(block_len) {
                let end = 20_000.min(start + block_len);
                exporter.write(audio.as_planes().slice(start..end)).unwrap();
            }
            assert!(exporter.finish().unwrap() == expected, "{block_len} frames");
        }
    }
}

/// Dither makes the mean error of audio between two integers zero, and only depends on the seed.
#[test]
fn dither() {
    let step = 2f64.powi(-15);
    let audio = AudioBuf::from_mono(RATE, &[0.25 * step; 100_000]);
    let samples = |options: &mut ExportOptions| {
        let file = tutti_wav::decode(&export(options, &audio)).unwrap();
        interleave(&file.into_audio_buf::<i16>())
    };
    let mean = |samples: &[i16]| {
        samples.iter().map(|&sample| f64::from(sample)).sum::<f64>() / samples.len() as f64
    };
    let default = samples(&mut wav(WavSampleFormat::I16));
    assert!((mean(&default) - 0.25).abs() < 0.01);
    // The variance of the error is a quarter of a step squared with triangular noise.
    let errors = default
        .iter()
        .map(|&sample| (f64::from(sample) - 0.25).powi(2));
    assert!((errors.sum::<f64>() / 100_000.0 - 0.25).abs() < 0.01);
    assert!(samples(wav(WavSampleFormat::I16).dither(None)) == [0; 100_000]);
    assert!(samples(wav(WavSampleFormat::I16).dither_seed(0)) == default);
    assert!(samples(wav(WavSampleFormat::I16).dither_seed(1)) != default);
    assert!(samples(wav(WavSampleFormat::I16).dither(DitherShape::Rectangular)) != default);
}

/// `f32` audio has only 24 bits, but the dither of a 32-bit file is finer.
#[test]
fn dither_of_32_bit_integers() {
    let audio = AudioBuf::from_mono(RATE, &[0.75f32; 1000]);
    let file = export(&wav(WavSampleFormat::I32), &audio);
    let file = tutti_wav::decode(&file).unwrap().into_audio_buf::<i32>();
    let errors: Vec<i32> = interleave(&file)
        .iter()
        .map(|sample| sample - (3 << 29))
        .collect();
    assert!(errors.iter().all(|error| error.abs() <= 1));
    assert!(errors.contains(&-1) && errors.contains(&0) && errors.contains(&1));
}

#[test]
fn clipped_samples() {
    let audio = AudioBuf::from_mono(RATE, &[1.5f32, -1.5, -1.0, 0.5]);
    let report = |options: &mut ExportOptions| {
        let options = options.dither(None);
        options.export(Cursor::new(Vec::new()), &audio).unwrap().1
    };
    assert_eq!(report(&mut wav(WavSampleFormat::I16)).clipped_samples, 2);
    assert_eq!(report(&mut wav(WavSampleFormat::F32)).clipped_samples, 0);
    let mut resampled = wav(WavSampleFormat::I16);
    let report = report(resampled.sample_rate(SampleRate::HZ_96000));
    assert_eq!(report.input_frames, Frame::new(4));
    assert_eq!(report.output_frames, Frame::new(8));
}

/// WAV and FLAC files have the rear speakers of 7.1 before the side speakers, and AIFF any order.
#[test]
fn speakers_are_in_the_order_of_the_file() {
    use Speaker::{BackLeft, BackRight, SideLeft, SideRight};
    use Speaker::{FrontCenter, FrontLeft, FrontRight, LowFrequency};
    let arrangement = |rest: [Speaker; 4]| {
        let front = [FrontLeft, FrontRight, FrontCenter, LowFrequency];
        ChannelMap::from(SpeakerArrangement::new(front.into_iter().chain(rest)).unwrap())
    };
    let side_first = arrangement([SideLeft, SideRight, BackLeft, BackRight]);
    let back_first = arrangement([BackLeft, BackRight, SideLeft, SideRight]);
    let audio = noise::<f32>(SignalSpec::new(side_first, RATE), 100);
    let check =
        |options: &mut ExportOptions, channels, decoded: &dyn Fn(&[u8]) -> AudioBuf<i16>| {
            let options = options.dither(None);
            let exporter = options.create::<_, f32>(Cursor::new(Vec::new()), audio.spec());
            assert_eq!(exporter.unwrap().output_spec().channels, channels);
            let decoded = decoded(&export(options, &audio));
            assert_eq!(decoded.spec().channels, channels);
            let ChannelMap::Speakers(speakers) = channels else {
                unreachable!()
            };
            let ChannelMap::Speakers(input) = side_first else {
                unreachable!()
            };
            for (channel, speaker) in speakers.as_slice().iter().enumerate() {
                let from = input
                    .as_slice()
                    .iter()
                    .position(|other| other == speaker)
                    .unwrap();
                let expected = audio
                    .as_planes()
                    .plane(from)
                    .iter()
                    .map(|sample| sample.convert_to());
                assert!(
                    decoded
                        .as_planes()
                        .plane(channel)
                        .iter()
                        .copied()
                        .eq(expected)
                );
            }
        };
    let read_wav = |file: &[u8]| tutti_wav::decode(file).unwrap().into_audio_buf();
    let read_flac = |file: &[u8]| tutti_flac::decode(file).unwrap().into_audio_buf();
    let read_aiff = |file: &[u8]| tutti_aiff::decode(file).unwrap().into_audio_buf();
    let flac = || ExportOptions::new(FlacOptions::new(FlacSampleFormat::I16));
    check(&mut wav(WavSampleFormat::I16), back_first, &read_wav);
    check(&mut flac(), back_first, &read_flac);
    check(flac().channels(side_first), back_first, &read_flac);
    let mut aiff = ExportOptions::new(AiffOptions::new(AiffSampleFormat::I16));
    check(&mut aiff, side_first, &read_aiff);
}

/// The energy of the errors of `decoded` relative to that of the samples, for a channel of each.
///
/// It is about 0.2 for noise in an Ogg Vorbis file, and more than 1 for different channels.
fn error<F: Float>(audio: &AudioBuf<F>, from: usize, decoded: &AudioBuf<f32>, to: usize) -> f64 {
    let samples = audio.as_planes().plane(from).iter();
    let samples = samples.map(|sample| sample.to_f64());
    let decoded = decoded.as_planes().plane(to).iter();
    let errors = samples
        .clone()
        .zip(decoded)
        .map(|(sample, &decoded)| (sample - f64::from(decoded)).powi(2));
    errors.sum::<f64>() / samples.map(|sample| sample * sample).sum::<f64>()
}

/// An Ogg Vorbis file has the center before the right speaker, and the low frequencies at the end.
#[test]
fn speakers_of_vorbis_files() {
    use Speaker::{BackCenter, BackLeft, BackRight, SideLeft, SideRight};
    use Speaker::{FrontCenter, FrontLeft, FrontRight, LowFrequency};
    let layouts: [(&[Speaker], &[usize]); 8] = [
        (&[FrontCenter], &[0]),
        (&[FrontRight, FrontLeft], &[1, 0]),
        (&[FrontLeft, FrontRight, FrontCenter], &[0, 2, 1]),
        (&[BackLeft, BackRight, FrontLeft, FrontRight], &[2, 3, 0, 1]),
        (
            &[FrontLeft, FrontRight, FrontCenter, BackLeft, BackRight],
            &[0, 2, 1, 3, 4],
        ),
        (
            &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                LowFrequency,
                BackLeft,
                BackRight,
            ],
            &[0, 2, 1, 4, 5, 3],
        ),
        (
            &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                LowFrequency,
                BackCenter,
                SideLeft,
                SideRight,
            ],
            &[0, 2, 1, 5, 6, 4, 3],
        ),
        (
            &[
                FrontLeft,
                FrontRight,
                FrontCenter,
                LowFrequency,
                BackLeft,
                BackRight,
                SideLeft,
                SideRight,
            ],
            &[0, 2, 1, 6, 7, 4, 5, 3],
        ),
    ];
    let options = ExportOptions::new(VorbisOptions::new());
    for (speakers, order) in layouts {
        let input = SpeakerArrangement::new(speakers.iter().copied()).unwrap();
        let audio = noise::<f32>(SignalSpec::new(input.into(), RATE), 5000);
        let decoded = tutti_vorbis::decode(&export(&options, &audio)).unwrap();
        let expected = SpeakerArrangement::new(order.iter().map(|&from| speakers[from])).unwrap();
        assert_eq!(decoded.spec().channels, expected.into());
        assert_eq!(decoded.frames(), audio.frames());
        for (channel, &from) in order.iter().enumerate() {
            let error = error(&audio, from, &decoded, channel);
            assert!(error < 0.5, "{speakers:?} {channel}: {error}");
        }
    }
}

/// Channels without speakers get those of `channels`, and more than 8 have none.
#[test]
fn unnamed_channels_in_vorbis_files() {
    use Speaker::{BackLeft, BackRight, FrontCenter, FrontLeft, FrontRight};
    let discrete = |count: u16| ChannelMap::Discrete(ChannelCount::from(count));
    let speakers =
        |speakers: [Speaker; 5]| ChannelMap::from(SpeakerArrangement::new(speakers).unwrap());
    let check = |options: &ExportOptions, count, channels, order: &[usize]| {
        let audio = noise::<f32>(SignalSpec::new(discrete(count), RATE), 5000);
        let decoded = tutti_vorbis::decode(&export(options, &audio)).unwrap();
        assert_eq!(decoded.spec().channels, channels);
        for (channel, &from) in order.iter().enumerate() {
            let error = error(&audio, from, &decoded, channel);
            assert!(error < 0.5, "{channel}: {error}");
        }
    };
    let mut options = ExportOptions::new(VorbisOptions::new());
    check(&options, 9, discrete(9), &[0, 1, 2, 3, 4, 5, 6, 7, 8]);
    options.channels(speakers([
        FrontLeft,
        FrontRight,
        FrontCenter,
        BackLeft,
        BackRight,
    ]));
    let in_file = speakers([FrontLeft, FrontCenter, FrontRight, BackLeft, BackRight]);
    check(&options, 5, in_file, &[0, 2, 1, 3, 4]);
}

/// Nothing is written before there is enough audio, so a full disk is noticed later.
#[test]
fn full_disk_for_a_long_vorbis_file() {
    let audio = noise::<f32>(stereo(), 1 << 18);
    let disk = SmallDisk {
        file: Cursor::new(Vec::new()),
        max_len: 0,
    };
    let options = ExportOptions::new(VorbisOptions::new());
    let mut exporter = options.create::<_, f32>(disk, stereo()).unwrap();
    let error = (0..8).find_map(|_| exporter.write(audio.as_planes()).err());
    assert!(matches!(error, Some(ExportError::Io(_))), "{error:?}");
    let error = exporter.finish().map(drop).unwrap_err();
    assert!(matches!(error, ExportError::Incomplete));
}

/// The only surround speakers of an Ogg Vorbis file are at the back.
#[test]
fn side_speakers_in_vorbis_files() {
    use Speaker::{BackLeft, BackRight, FrontCenter, FrontLeft, FrontRight, LowFrequency};
    use Speaker::{SideLeft, SideRight};
    let speakers = |speakers: &[Speaker]| {
        ChannelMap::from(SpeakerArrangement::new(speakers.iter().copied()).unwrap())
    };
    let options = ExportOptions::new(VorbisOptions::new());
    let five = [FrontLeft, FrontCenter, FrontRight, BackLeft, BackRight];
    for (input, expected, order) in [
        (
            speakers(&[FrontLeft, FrontRight, SideLeft, SideRight]),
            speakers(&[FrontLeft, FrontRight, BackLeft, BackRight]),
            &[0, 1, 2, 3][..],
        ),
        (
            SoundSystem::Surround50.into(),
            speakers(&five),
            &[0, 2, 1, 3, 4],
        ),
        (
            SoundSystem::Surround51.into(),
            speakers(&[&five[..], &[LowFrequency]].concat()),
            &[0, 2, 1, 4, 5, 3],
        ),
    ] {
        let audio = noise::<f32>(SignalSpec::new(input, RATE), 5000);
        let exporter = options.create::<_, f32>(Cursor::new(Vec::new()), audio.spec());
        assert_eq!(exporter.unwrap().output_spec().channels, expected);
        let decoded = tutti_vorbis::decode(&export(&options, &audio)).unwrap();
        assert_eq!(decoded.spec().channels, expected);
        for (channel, &from) in order.iter().enumerate() {
            let error = error(&audio, from, &decoded, channel);
            assert!(error < 0.5, "{input:?} {channel}: {error}");
        }
    }
    // Other formats have both.
    let audio = noise::<f32>(SignalSpec::new(SoundSystem::Surround51.into(), RATE), 100);
    let file = tutti_wav::decode(&export(&wav(WavSampleFormat::I16), &audio)).unwrap();
    assert_eq!(file.spec(), audio.spec());
}

#[test]
fn quality_of_vorbis_files() {
    let audio = noise::<f64>(stereo(), 20_000);
    let export = |options: VorbisOptions| {
        let file = export(&ExportOptions::new(options), &audio);
        let decoded = tutti_vorbis::decode(&file).unwrap();
        (file.len(), error(&audio, 0, &decoded, 0))
    };
    let (len, error) = export(VorbisOptions::new());
    assert_eq!(
        (len, error),
        export(VorbisOptions::new().quality(Quality::default()))
    );
    let (min_len, max_error) = export(VorbisOptions::new().quality(Quality::MIN));
    let (max_len, min_error) = export(VorbisOptions::new().quality(Quality::MAX));
    assert!(min_len < len && len < max_len);
    assert!(min_error < error && error < max_error);
}

/// Loud samples are not clipped, up to the limit of the encoder.
#[test]
fn loud_vorbis_files() {
    let options = ExportOptions::new(VorbisOptions::new());
    let export = |sample: f32| {
        let audio = AudioBuf::from_mono(RATE, &[sample; 2000]);
        options.export(Cursor::new(Vec::new()), &audio)
    };
    let (file, report) = export(4.0).unwrap();
    assert_eq!(report.clipped_samples, 0);
    let decoded = tutti_vorbis::decode(&file.into_inner()).unwrap();
    assert!((decoded.as_planes().plane(0)[1000] - 4.0).abs() < 0.1);
    let Err(ExportError::Vorbis(error)) = export(1025.0) else {
        panic!("the sample is too loud");
    };
    assert_eq!(error, tutti_vorbis::EncodeError::InvalidSample);
}

/// An MP3 file has the exact length, and its channels in the order left, right.
#[test]
fn mp3_files() {
    let input = SpeakerArrangement::new([Speaker::FrontRight, Speaker::FrontLeft]).unwrap();
    let audio = noise::<f32>(SignalSpec::new(input.into(), RATE), 20_000);
    let export = |options: Mp3Options| {
        let file = export(&ExportOptions::new(options), &audio);
        let decoded = tutti_mp3::decode(&file).unwrap();
        assert_eq!(decoded.spec().channels, ChannelMap::STEREO);
        assert_eq!(decoded.frames(), audio.frames());
        let error = error(&audio, 1, &decoded, 0).max(error(&audio, 0, &decoded, 1));
        (file.len(), error)
    };
    let constant = |bit_rate| export(Mp3Options::new().bit_rate(BitRate::Constant(bit_rate)));
    let default = export(Mp3Options::new());
    assert_eq!(default, constant(256_000));
    assert!(default.1 < 0.5, "{}", default.1);
    let low_rate = |options: Mp3Options| {
        let audio = noise::<f32>(
            SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_22050),
            5000,
        );
        self::export(&ExportOptions::new(options), &audio)
    };
    let explicit = Mp3Options::new().bit_rate(BitRate::Constant(160_000));
    assert!(low_rate(Mp3Options::new()) == low_rate(explicit));
    let low = constant(128_000);
    assert!(low.0 < default.0 && low.1 > default.1);
    let variable = |quality| export(Mp3Options::new().bit_rate(BitRate::Variable(quality)));
    let (low, high) = (
        variable(tutti_mp3::Quality::MIN),
        variable(tutti_mp3::Quality::MAX),
    );
    assert!(low.0 < high.0 && low.1 > high.1);
}

/// Loud samples are not clipped, up to the limit of the encoder.
#[test]
fn loud_mp3_files() {
    let options = ExportOptions::new(Mp3Options::new());
    let export = |sample: f32| {
        let audio = AudioBuf::from_mono(RATE, &[sample; 4000]);
        options.export(Cursor::new(Vec::new()), &audio)
    };
    let (file, report) = export(4.0).unwrap();
    assert_eq!(report.clipped_samples, 0);
    let decoded = tutti_mp3::decode(&file.into_inner()).unwrap();
    assert!((decoded.as_planes().plane(0)[2000] - 4.0).abs() < 0.1);
    let Err(ExportError::Mp3(error)) = export(1025.0) else {
        panic!("the sample is too loud");
    };
    assert_eq!(error, tutti_mp3::EncodeError::InvalidSample);
}

/// Channels without speakers get those of the file by their index, before they are moved.
#[test]
fn unnamed_channels_are_moved_with_their_speakers() {
    use Speaker::{BackLeft, BackRight, FrontLeft, FrontRight, SideLeft, SideRight, Unassigned};
    let speakers = |speakers: &[Speaker]| {
        ChannelMap::from(SpeakerArrangement::new(speakers.iter().copied()).unwrap())
    };
    let check = |input: ChannelMap, output: Option<ChannelMap>, expected: &[(Speaker, usize)]| {
        let audio = noise::<f32>(SignalSpec::new(input, RATE), 100);
        let mut options = wav(WavSampleFormat::F32);
        if let Some(output) = output {
            options.channels(output);
        }
        let file = tutti_wav::decode(&export(&options, &audio)).unwrap();
        let file = file.into_audio_buf::<f32>();
        let ChannelMap::Speakers(found) = file.spec().channels else {
            panic!("the file has speakers");
        };
        for (channel, &(speaker, from)) in expected.iter().enumerate() {
            assert_eq!(found.as_slice()[channel], speaker);
            assert!(file.as_planes().plane(channel) == audio.as_planes().plane(from));
        }
    };
    let discrete = |count: u16| ChannelMap::Discrete(ChannelCount::from(count));
    let quad = speakers(&[SideLeft, SideRight, BackLeft, BackRight]);
    let quad_in_file = [(BackLeft, 2), (BackRight, 3), (SideLeft, 0), (SideRight, 1)];
    check(discrete(4), Some(quad), &quad_in_file);
    check(quad, None, &quad_in_file);
    let reversed = speakers(&[FrontRight, FrontLeft]);
    check(
        discrete(2),
        Some(reversed),
        &[(FrontLeft, 1), (FrontRight, 0)],
    );
    let reversed = speakers(&[Unassigned, FrontRight, Unassigned, FrontLeft]);
    let expected = [
        (FrontLeft, 3),
        (FrontRight, 1),
        (Unassigned, 0),
        (Unassigned, 2),
    ];
    check(reversed, None, &expected);
}

/// The encoder only accepts the speakers in the order of the mask.
#[test]
fn all_speakers_of_the_mask() {
    let mask = SpeakerArrangement::new([
        Speaker::TopBackRight,
        Speaker::TopBackCenter,
        Speaker::TopBackLeft,
        Speaker::TopFrontRight,
        Speaker::TopFrontCenter,
        Speaker::TopFrontLeft,
        Speaker::TopCenter,
        Speaker::SideRight,
        Speaker::SideLeft,
        Speaker::BackCenter,
        Speaker::FrontRightOfCenter,
        Speaker::FrontLeftOfCenter,
        Speaker::BackRight,
        Speaker::BackLeft,
        Speaker::LowFrequency,
        Speaker::FrontCenter,
        Speaker::FrontRight,
        Speaker::FrontLeft,
    ]);
    let audio = noise::<f32>(SignalSpec::new(mask.unwrap().into(), RATE), 10);
    export(&wav(WavSampleFormat::F32), &audio);
}

/// The length of a range is known, so the format is chosen or refused before anything is written.
#[test]
fn long_files() {
    let create = |format: Format, frames: Option<u64>| {
        let options = ExportOptions::new(format);
        let mut render = RenderSpec::new(stereo());
        if let Some(frames) = frames {
            render = render.range(..Frame::new(frames));
        }
        let mut file = Cursor::new(Vec::new());
        let result = options.create::<_, f32>(&mut file, render).map(drop);
        (result, file.into_inner())
    };
    let wav = WavOptions::new(WavSampleFormat::I16);
    let has_space = |file: &[u8]| file[12..16] == *b"JUNK";
    let six_hours = 6 * 60 * 60 * 48_000;
    let ten_hours = 10 * 60 * 60 * 48_000;
    let (result, file) = create(wav.clone().into(), None);
    assert!(result.is_ok() && has_space(&file));
    let (result, file) = create(wav.clone().into(), Some(six_hours));
    assert!(result.is_ok() && !has_space(&file));
    let (result, file) = create(wav.clone().into(), Some(ten_hours));
    assert!(result.is_ok() && has_space(&file));

    let short_wav = wav.allow_rf64(false);
    let (result, file) = create(short_wav.clone().into(), None);
    assert!(result.is_ok() && !has_space(&file));
    let aiff = AiffOptions::new(AiffSampleFormat::I16);
    // The sizes in an AIFF file are signed, so its limit is 2 GiB.
    for (format, limit) in [
        (Format::from(short_wav), 1 << 30),
        (Format::from(aiff), 1 << 29),
    ] {
        assert!(create(format.clone(), Some(limit - 200)).0.is_ok());
        let (result, file) = create(format, Some(ten_hours));
        let Err(ExportError::TooLong { frames, max }) = result else {
            panic!("{result:?}");
        };
        assert_eq!(frames, Frame::new(ten_hours));
        assert!((limit - 200..limit).contains(&max.get()), "{max:?}");
        assert!(file.is_empty());
    }
    let flac = FlacOptions::new(FlacSampleFormat::I16);
    assert!(create(flac.clone().into(), Some((1 << 36) - 1)).0.is_ok());
    assert!(create(flac.into(), Some(1 << 36)).0.is_err());
}

#[test]
fn compression_levels() {
    let samples: Vec<f32> = (0..20_000)
        .map(|frame| (frame as f32 * 0.05).sin() / 2.0)
        .collect();
    let audio = AudioBuf::from_mono(RATE, &samples);
    let len = |options: FlacOptions| export(ExportOptions::new(options).dither(None), &audio).len();
    let options = FlacOptions::new(FlacSampleFormat::I16);
    let fast = len(options.clone().compression_level(CompressionLevel::Fast));
    let standard = len(options
        .clone()
        .compression_level(CompressionLevel::Standard));
    assert!(standard < fast);
    assert_eq!(len(options), standard);
}

#[test]
fn unsupported_audio() {
    let create = |options: &ExportOptions, spec| {
        let mut file = Cursor::new(Vec::new());
        let error = options.create::<_, f32>(&mut file, spec).unwrap_err();
        assert!(file.into_inner().is_empty());
        error
    };
    let nine = SignalSpec::new(ChannelMap::Discrete(ChannelCount::from(9)), RATE);
    let flac = ExportOptions::new(FlacOptions::new(FlacSampleFormat::I16));
    assert!(matches!(create(&flac, nine), ExportError::Flac(_)));
    let fraction = SignalSpec::new(ChannelMap::MONO, SampleRate::new(44_100.5).unwrap());
    assert!(matches!(
        create(&wav(WavSampleFormat::I16), fraction),
        ExportError::Wav(_)
    ));
    let vorbis = ExportOptions::new(VorbisOptions::new());
    assert!(matches!(create(&vorbis, fraction), ExportError::Vorbis(_)));
    let height = SpeakerArrangement::new([Speaker::FrontLeft, Speaker::TopCenter]).unwrap();
    let height = SignalSpec::new(height.into(), RATE);
    assert!(matches!(create(&vorbis, height), ExportError::Vorbis(_)));
    let mut mp3 = ExportOptions::new(Mp3Options::new());
    let high_rate = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_96000);
    assert!(matches!(create(&mp3, high_rate), ExportError::Mp3(_)));
    let surround = SignalSpec::new(SoundSystem::Surround51.into(), RATE);
    assert!(matches!(create(&mp3, surround), ExportError::Mp3(_)));
    mp3 = ExportOptions::new(Mp3Options::new().bit_rate(BitRate::Constant(100_000)));
    let mono = SignalSpec::new(ChannelMap::MONO, RATE);
    assert!(matches!(create(&mp3, mono), ExportError::Mp3(_)));
    let mut aiff = ExportOptions::new(AiffOptions::new(AiffSampleFormat::I16));
    aiff.channels(ChannelMap::Discrete(ChannelCount::from(5)));
    assert!(matches!(
        create(&aiff, surround),
        ExportError::Spec(SpecError::Channels(_))
    ));
}

/// A file with missing audio cannot be finished.
#[test]
fn errors_are_permanent() {
    let new = || {
        let options = wav(WavSampleFormat::I16);
        options
            .create::<_, f32>(Cursor::new(Vec::new()), stereo())
            .unwrap()
    };
    let write_invalid = |exporter: &mut tutti_export::Exporter<_, f32>| {
        let error = exporter.write(Planes::mono(&[0.0])).unwrap_err();
        assert!(matches!(
            error,
            ExportError::Process(ProcessError::ChannelCountMismatch { .. })
        ));
    };
    let mut exporter = new();
    write_invalid(&mut exporter);
    let block = Planes::new(&[0.0, 0.0], ChannelCount::STEREO).unwrap();
    assert!(matches!(
        exporter.write(block),
        Err(ExportError::Incomplete)
    ));
    assert!(matches!(exporter.finish(), Err(ExportError::Incomplete)));

    let options = wav(WavSampleFormat::I16);
    let audio = noise::<f32>(stereo(), 1);
    let render = RenderSpec::new(audio.spec()).range(..Frame::new(2));
    let mut exporter = options.create(Cursor::new(Vec::new()), render).unwrap();
    exporter.write(audio.as_planes()).unwrap();
    let error = exporter.finish().unwrap_err();
    assert!(matches!(
        error,
        ExportError::Process(ProcessError::TooFewFrames { .. })
    ));
}

/// The samples that are complete only at the end are counted too.
#[test]
fn clipped_samples_of_resampled_audio() {
    let audio = AudioBuf::from_mono(RATE, &[2.0f64; 5000]);
    let converted = ProcessorOptions::new()
        .sample_rate(SampleRate::HZ_44100)
        .convert(&audio)
        .unwrap();
    let is_clipped = |sample: &&f64| sample.convert_to_clipped::<i16>().1;
    let expected = converted
        .as_planes()
        .plane(0)
        .iter()
        .filter(is_clipped)
        .count();
    let mut options = wav(WavSampleFormat::I16);
    options.dither(None).sample_rate(SampleRate::HZ_44100);
    let (_, report) = options.export(Cursor::new(Vec::new()), &audio).unwrap();
    assert!(expected > 4500);
    assert_eq!(report.clipped_samples, expected as u64);
}

#[test]
fn writer_with_data() {
    let audio = noise::<f32>(stereo(), 10);
    let file = Cursor::new(vec![1; 1000]);
    let error = wav(WavSampleFormat::I16).export(file, &audio).unwrap_err();
    assert!(matches!(error, ExportError::NotEmpty));
}

/// A file on a disk with little space.
struct SmallDisk {
    file: Cursor<Vec<u8>>,
    max_len: usize,
}

impl Write for SmallDisk {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.file.position() as usize + bytes.len() > self.max_len {
            return Err(io::ErrorKind::StorageFull.into());
        }
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for SmallDisk {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

#[test]
fn full_disk() {
    let audio = noise::<f32>(stereo(), 1000);
    let formats: [Format; 5] = [
        WavOptions::new(WavSampleFormat::I16).into(),
        AiffOptions::new(AiffSampleFormat::I16).into(),
        FlacOptions::new(FlacSampleFormat::I16).into(),
        VorbisOptions::new().into(),
        Mp3Options::new().into(),
    ];
    for format in formats {
        for max_len in [0, 1000] {
            let disk = SmallDisk {
                file: Cursor::new(Vec::new()),
                max_len,
            };
            let result = ExportOptions::new(format.clone()).export(disk, &audio);
            let Err(ExportError::Io(error)) = result.map(drop) else {
                panic!("the disk is full");
            };
            assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        }
    }
}

/// Space that becomes free again does not repair the file.
#[test]
fn full_disk_for_a_time() {
    struct Disk<'a>(&'a Cell<bool>, Cursor<Vec<u8>>);
    impl Write for Disk<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0.get() {
                return Err(io::ErrorKind::StorageFull.into());
            }
            self.1.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Disk<'_> {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.1.seek(position)
        }
    }
    let audio = noise::<f32>(stereo(), 1000);
    let is_full = Cell::new(false);
    let disk = Disk(&is_full, Cursor::new(Vec::new()));
    let mut exporter = wav(WavSampleFormat::I16).create(disk, stereo()).unwrap();
    is_full.set(true);
    assert!(matches!(
        exporter.write(audio.as_planes()),
        Err(ExportError::Io(_))
    ));
    is_full.set(false);
    assert!(matches!(
        exporter.write(audio.as_planes()),
        Err(ExportError::Incomplete)
    ));
    assert!(matches!(exporter.finish(), Err(ExportError::Incomplete)));
}

#[test]
fn empty_files() {
    let audio = noise::<f32>(stereo(), 0);
    let options = wav(WavSampleFormat::I16);
    let (file, report) = options.export(Cursor::new(Vec::new()), &audio).unwrap();
    assert_eq!(report.output_frames, Frame::ZERO);
    let file = tutti_wav::decode(&file.into_inner()).unwrap();
    assert_eq!(file.frames(), Samples::new(0));
}

/// An exporter can be sent to a thread that writes the file.
#[test]
fn exporter_is_send() {
    fn check<T: Send>() {}
    check::<tutti_export::Exporter<std::fs::File, f32>>();
}

#[test]
fn interleaved_blocks_give_the_same_file() {
    let audio = noise::<f32>(stereo(), 20_000);
    let options = wav(WavSampleFormat::I16);
    let planar = export(&options, &audio);
    let mut samples = vec![0.0; 40_000];
    audio.as_planes().interleave_into(&mut samples).unwrap();
    let mut exporter = options
        .create(Cursor::new(Vec::new()), audio.spec())
        .unwrap();
    for block in samples.chunks(2 * 333) {
        let block = Interleaved::new(block, ChannelCount::STEREO).unwrap();
        exporter.write_interleaved(block).unwrap();
    }
    let (file, _) = exporter.finish().unwrap();
    assert!(file.into_inner() == planar);
}
