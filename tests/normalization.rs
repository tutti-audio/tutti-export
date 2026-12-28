//! Tests of levels and of the gain for a target.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};
use std::io::Cursor;

use tutti_buffers::{
    AudioBuf, ChannelCount, ChannelMap, Float, Interleaved, Origin, Planes, SignalSpec, SoundSystem,
};
use tutti_export::{
    ExportError, ExportOptions, Levels, LoudnessError, Measurement, Normalization,
    NormalizationError, ProcessError, WavOptions, WavSampleFormat,
};
use tutti_units::{Db, Frame, SampleRate};

const RATE: SampleRate = SampleRate::HZ_48000;

/// Returns a sine of 997 Hz in all channels.
fn sine<F: Float>(channels: ChannelMap, seconds: f64, decibels: f64) -> AudioBuf<F> {
    let amplitude = 10f64.powf(decibels / 20.0);
    let count = channels.channels();
    let samples: Vec<F> = (0..(seconds * RATE.get()) as usize)
        .map(|frame| F::from_f64((frame as f64 * TAU * 997.0 / RATE.get()).sin() * amplitude))
        .flat_map(|sample| std::iter::repeat_n(sample, count.count()))
        .collect();
    let mut audio = AudioBuf::with_spec(SignalSpec::new(channels, RATE), Origin::Stated);
    audio
        .append(Interleaved::new(&samples, count).unwrap())
        .unwrap();
    audio
}

fn levels<F: tutti_export::RenderSample>(audio: &AudioBuf<F>) -> Levels {
    Levels::of(audio).unwrap()
}

#[track_caller]
fn assert_close(found: Db, expected: f64) {
    assert!(
        (found.get() - expected).abs() < 0.05,
        "{found:?}, {expected}"
    );
}

/// ITU-R BS.1770-5: a sine of 997 Hz at full scale in one channel has -3.01 LUFS.
#[test]
fn loudness_of_a_sine() {
    let mono = levels(&sine::<f64>(ChannelMap::MONO, 2.0, 0.0));
    assert_close(mono.integrated_loudness.unwrap(), -3.01);
    assert_close(mono.true_peak, 0.0);
    let stereo = levels(&sine::<f32>(ChannelMap::STEREO, 2.0, -23.0));
    assert_close(stereo.integrated_loudness.unwrap(), -23.0);
    assert_close(stereo.true_peak, -23.0);
    // The low-frequency channel does not count, and the surround channels count 1.41 times.
    let surround = levels(&sine::<f32>(SoundSystem::Surround51.into(), 2.0, -23.0));
    let expected = -23.0 - 3.01 + 10.0 * (3.0 + 2.0 * 1.41f64).log10();
    assert_close(surround.integrated_loudness.unwrap(), expected);
}

#[test]
fn block_size_does_not_change_the_levels() {
    let audio = sine::<f32>(ChannelMap::STEREO, 1.0, -10.0);
    let expected = levels(&audio);
    let mut samples = vec![0.0; 2 * audio.frames().get()];
    audio.as_planes().interleave_into(&mut samples).unwrap();
    for block_len in [1, 777, 48_000] {
        let mut planes = Measurement::new(audio.spec());
        let mut interleaved = Measurement::<f32>::new(audio.spec());
        for start in (0..48_000).step_by(block_len) {
            let end = 48_000.min(start + block_len);
            planes.write(audio.as_planes().slice(start..end)).unwrap();
            let block = Interleaved::new(&samples[2 * start..2 * end], ChannelCount::STEREO);
            interleaved.write_interleaved(block.unwrap()).unwrap();
        }
        assert_eq!(planes.finish(), expected);
        assert_eq!(interleaved.finish(), expected);
    }
}

/// The highest peak can be between two samples, at a single sample, and at the end of the audio.
#[test]
fn true_peak() {
    // The samples of this tone are at 45 degrees from its peaks, which are 3 dB higher.
    let tone: Vec<f64> = (0..1000)
        .map(|frame| (f64::from(frame) * FRAC_PI_2 + FRAC_PI_4).sin())
        .collect();
    // The sudden start makes the peak slightly higher.
    let peak = levels(&AudioBuf::from_mono(RATE, &tone)).true_peak.get();
    assert!((0.0..0.1).contains(&peak), "{peak}");

    for frame in [0, 50, 99] {
        let mut samples = [0.0f32; 100];
        samples[frame] = -1.0;
        let levels = levels(&AudioBuf::from_mono(RATE, &samples));
        assert_eq!(levels.true_peak, Db::new(0.0), "frame {frame}");
    }

    // The peak is between the last two samples.
    let mut samples = [0.0f64; 100];
    let peak = |samples: &[f64]| levels(&AudioBuf::from_mono(RATE, samples)).true_peak;
    samples[50..52].fill(0.5);
    let expected = peak(&samples);
    assert!(expected.get() > -5.0, "{expected:?}");
    samples.rotate_left(52);
    assert_eq!(peak(&samples), expected);

    // Silence after the audio does not change the peak.
    let mut state = 1u32;
    for _ in 0..200 {
        let mut samples: Vec<f64> = (0..12)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                f64::from(state.cast_signed()) / 2f64.powi(31)
            })
            .collect();
        let expected = peak(&samples);
        samples.extend([0.0; 20]);
        assert_eq!(peak(&samples), expected);
    }

    let mut samples = [0.0f32; 40];
    samples[21] = 1.0;
    let mut stereo = AudioBuf::with_spec(SignalSpec::new(ChannelMap::STEREO, RATE), Origin::Stated);
    let block = Interleaved::new(&samples, ChannelCount::STEREO).unwrap();
    stereo.append(block).unwrap();
    assert_eq!(levels(&stereo).true_peak, Db::new(0.0));

    let silence = levels(&AudioBuf::from_mono(RATE, &[0.0f32; 100]));
    assert_eq!(silence.true_peak.get(), f64::NEG_INFINITY);
}

#[test]
fn audio_without_loudness() {
    let error = |audio: AudioBuf<f32>| levels(&audio).integrated_loudness.unwrap_err();
    let mono = |frames: usize| AudioBuf::from_mono(RATE, &vec![0.5f32; frames]);
    assert_eq!(error(mono(0)), LoudnessError::TooShort);
    assert_eq!(error(mono(19_199)), LoudnessError::TooShort);
    assert!(
        levels(&sine::<f32>(ChannelMap::MONO, 0.4, -10.0))
            .integrated_loudness
            .is_ok()
    );
    assert_eq!(
        error(sine(ChannelMap::MONO, 1.0, -80.0)),
        LoudnessError::TooQuiet
    );
    let discrete = ChannelMap::Discrete(ChannelCount::STEREO);
    let audio = sine::<f32>(discrete, 1.0, -10.0);
    assert_eq!(error(audio.clone()), LoudnessError::UnknownSpeakers);
    assert_close(levels(&audio).true_peak, -10.0);
    // The steps of the measurement are rounded to 1103 frames at this rate.
    let rate = SampleRate::new(11_025.0).unwrap();
    let audio = |frames: usize| AudioBuf::from_mono(rate, &vec![0.5f32; frames]);
    assert_eq!(error(audio(4411)), LoudnessError::TooShort);
    assert_ne!(
        levels(&audio(4412)).integrated_loudness,
        Err(LoudnessError::TooShort)
    );
    let slow = AudioBuf::from_mono(SampleRate::new(3000.0).unwrap(), &[0.5f32; 3000]);
    assert_eq!(error(slow), LoudnessError::UnsupportedRate);
}

#[test]
fn invalid_blocks() {
    let mut measurement = Measurement::<f32>::new(SignalSpec::new(ChannelMap::MONO, RATE));
    measurement.write(Planes::mono(&[0.1; 10])).unwrap();
    let stereo = Planes::new(&[1.0, 1.0], ChannelCount::STEREO).unwrap();
    assert!(matches!(
        measurement.write(stereo),
        Err(ProcessError::ChannelCountMismatch { .. })
    ));
    let error = measurement.write(Planes::mono(&[1.0, f32::NAN]));
    let Err(ProcessError::InvalidSample { frame, .. }) = error else {
        panic!("{error:?}");
    };
    assert_eq!(frame, Frame::new(11));
    // The blocks with errors do not count.
    assert!(measurement.finish().true_peak.get() < -15.0);
}

/// The gain is that of the mix, limited by the highest peak of all files.
#[test]
fn gain() {
    let mix = levels(&sine::<f32>(ChannelMap::STEREO, 1.0, -20.0));
    let stem = levels(&sine::<f32>(ChannelMap::STEREO, 1.0, -12.0));
    let gain = |normalization: Normalization, others: &[Levels]| {
        let adjustment = normalization.adjustment_for_group(&mix, others).unwrap();
        (adjustment.gain, adjustment.is_limited_by_peak)
    };
    let peak = Normalization::new(Db::new(-1.0));
    let (found, is_limited) = gain(peak, &[]);
    assert_close(found, 19.0);
    assert!(!is_limited);
    assert_close(gain(peak, &[mix, stem]).0, 11.0);

    let loudness = peak.loudness(Db::new(-14.0));
    let (found, is_limited) = gain(loudness, &[]);
    assert_close(found, 6.0);
    assert!(!is_limited);
    let (found, is_limited) = gain(peak.loudness(Db::new(-5.0)), &[stem]);
    assert_close(found, 11.0);
    assert!(is_limited);
    assert_close(gain(peak.loudness(Db::new(-30.0)), &[stem]).0, -10.0);

    let silence = levels(&AudioBuf::from_mono(RATE, &[0.0f32; 48_000]));
    assert_eq!(peak.adjustment(&silence), Err(NormalizationError::TooQuiet));
    assert!(peak.adjustment_for_group(&silence, &[mix]).is_ok());
    assert_eq!(
        loudness.adjustment_for_group(&silence, &[mix]),
        Err(NormalizationError::Loudness(LoudnessError::TooQuiet))
    );
}

/// A target of minus infinity would make a silent file, and one that is not a number no gain.
#[test]
fn a_target_that_is_no_level_is_refused() {
    let tone = levels(&sine::<f32>(ChannelMap::STEREO, 1.0, -20.0));
    let peak = Normalization::new(Db::new(-1.0));
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 201.0, -201.0] {
        let target = Normalization::new(Db::new(invalid));
        for target in [target, target.loudness(Db::new(-14.0))] {
            let result = target.adjustment(&tone);
            assert!(
                matches!(result, Err(NormalizationError::InvalidMaxTruePeak(_))),
                "{invalid}: {result:?}"
            );
        }
        let result = peak.loudness(Db::new(invalid)).adjustment(&tone);
        assert!(
            matches!(result, Err(NormalizationError::InvalidLoudness(_))),
            "{invalid}: {result:?}"
        );
    }
    let lowest = Normalization::new(Db::new(-200.0)).adjustment(&tone);
    assert_close(lowest.unwrap().gain, -180.0);
}

/// The peak between the last sample of a song and the silence after it is not in the whole album.
#[test]
fn album() {
    let first: Vec<f64> = (0..48_000)
        .map(|frame| 0.9 * (f64::from(frame) / 1000.0).min(1.0))
        .collect();
    let second: Vec<f64> = first.iter().rev().copied().collect();
    let mut whole = Measurement::new(SignalSpec::new(ChannelMap::MONO, RATE));
    let songs = [first, second].map(|song| {
        whole.write(Planes::mono(&song)).unwrap();
        levels(&AudioBuf::from_mono(RATE, &song))
    });
    let whole = whole.finish();
    assert!(songs[0].true_peak.get() > whole.true_peak.get() + 0.5);
    let target = Normalization::new(Db::new(-1.0));
    let gain = target.adjustment_for_group(&whole, &songs).unwrap().gain;
    assert_close(songs[0].true_peak + gain, -1.0);
}

/// The gain of almost silent audio is an error here, and not later in the export.
#[test]
fn highest_gain() {
    let target = Normalization::new(Db::new(0.0));
    let adjustment = |sample| {
        let levels = levels(&AudioBuf::from_mono(RATE, &[sample; 1]));
        target.adjustment(&levels)
    };
    assert_eq!(adjustment(1e-11f64), Err(NormalizationError::TooQuiet));
    assert!(adjustment(1e-9).is_ok());
}

/// An exported file has the target level, also with other channels and another sample rate.
#[test]
fn exported_files_have_the_target_level() {
    let audio = sine::<f32>(ChannelMap::MONO, 2.0, -40.0);
    let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::I24));
    options
        .channels(ChannelMap::STEREO)
        .sample_rate(SampleRate::HZ_44100);
    let export = |options: &ExportOptions| {
        let (file, report) = options.export(Cursor::new(Vec::new()), &audio).unwrap();
        assert_eq!(report.clipped_samples, 0);
        let file = tutti_wav::decode(&file.into_inner()).unwrap();
        levels(&file.into_audio_buf::<f32>())
    };
    let before = export(&options);
    let target = Normalization::new(Db::new(-1.0)).loudness(Db::new(-16.0));
    options.gain(target.adjustment(&before).unwrap().gain);
    assert_close(export(&options).integrated_loudness.unwrap(), -16.0);
    let target = Normalization::new(Db::new(-1.0));
    options.gain(target.adjustment(&before).unwrap().gain);
    assert_close(export(&options).true_peak, -1.0);
}

#[test]
fn gain_of_files() {
    let audio = AudioBuf::from_mono(RATE, &[0.25f32, -0.1, 0.3]);
    let mut options = ExportOptions::new(WavOptions::new(WavSampleFormat::F32));
    let export = |options: &ExportOptions| {
        let (file, _) = options.export(Cursor::new(Vec::new()), &audio).unwrap();
        let file = tutti_wav::decode(&file.into_inner()).unwrap();
        file.into_audio_buf::<f32>().as_planes().plane(0).to_vec()
    };
    assert_eq!(export(options.gain(Db::new(0.0))), [0.25, -0.1, 0.3]);
    assert_eq!(export(options.gain(Db::new(f64::NEG_INFINITY))), [0.0; 3]);
    let samples = export(options.gain(Db::new(20.0)));
    assert!((samples[0] - 2.5).abs() < 1e-6 && (samples[1] + 1.0).abs() < 1e-6);

    options.gain(Db::new(200.0));
    let loud = AudioBuf::from_mono(RATE, &[1e18f32]);
    let (file, _) = options.export(Cursor::new(Vec::new()), &loud).unwrap();
    let file = tutti_wav::decode(&file.into_inner()).unwrap();
    assert!(file.into_audio_buf::<f32>().as_planes().plane(0)[0].is_finite());
    for gain in [200.1, f64::INFINITY, f64::NAN] {
        let mut file = Cursor::new(Vec::new());
        let result = options.gain(Db::new(gain)).export(&mut file, &audio);
        assert!(matches!(result, Err(ExportError::InvalidGain(_))), "{gain}");
        assert!(file.into_inner().is_empty());
    }
}
