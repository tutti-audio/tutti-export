//! Tests of the limiter.

use std::io::Cursor;

use tutti_buffers::{AudioBuf, ChannelCount, ChannelMap, Interleaved, Origin, Planes, SignalSpec};
use tutti_export::{
    ExportError, ExportOptions, FadeLaw, Levels, WavOptions, WavSampleFormat, tutti_wav,
};
use tutti_units::{Db, SampleRate, Samples};

const RATE: SampleRate = SampleRate::HZ_48000;

fn options() -> ExportOptions {
    ExportOptions::new(WavOptions::new(WavSampleFormat::F32))
}

fn mono(samples: &[f32]) -> AudioBuf<f32> {
    AudioBuf::from_mono(RATE, samples)
}

fn decode(file: Cursor<Vec<u8>>) -> AudioBuf<f32> {
    let file = tutti_wav::decode(&file.into_inner()).unwrap();
    file.into_audio_buf::<f32>()
}

fn export(options: &ExportOptions, audio: &AudioBuf<f32>) -> AudioBuf<f32> {
    let (file, report) = options.export(Cursor::new(Vec::new()), audio).unwrap();
    let file = decode(file);
    assert_eq!(report.output_frames.get(), file.frames().get() as u64);
    file
}

fn export_mono(options: &ExportOptions, samples: &[f32]) -> Vec<f32> {
    export(options, &mono(samples))
        .as_planes()
        .plane(0)
        .to_vec()
}

/// Returns noise with loud and quiet parts, whose samples are up to `peak`.
fn noise(frames: usize, peak: f32) -> Vec<f32> {
    let mut state = 1u32;
    (0..frames)
        .map(|frame| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let level = if frame / 2000 % 2 == 0 {
                peak
            } else {
                0.1 * peak
            };
            state.cast_signed() as f32 / 2f32.powi(31) * level
        })
        .collect()
}

#[test]
fn peaks_are_limited() {
    let mut options = options();
    options.max_true_peak(Db::new(-6.0));
    let input = noise(20_000, 4.0);
    let output = export(&options, &mono(&input));
    assert_eq!(output.frames().get(), input.len());
    let max = 10f32.powf(-6.0 / 20.0) * 1.000_001;
    let samples = output.as_planes().plane(0);
    assert!(samples.iter().all(|sample| sample.abs() <= max));
    let peak = Levels::of(&output).unwrap().true_peak.get();
    assert!((-6.5..-5.0).contains(&peak), "{peak}");
    // The gain changes the level, but not the sign or the time of a sample.
    for (input, output) in input.iter().zip(samples) {
        assert!(input * output >= 0.0);
    }
    // Without the limiter, the file has the samples of the audio.
    options.max_true_peak(None);
    assert_eq!(export_mono(&options, &input), input);
}

/// The delay of the limiter is removed, and audio below the maximum is the same.
#[test]
fn quiet_audio_is_not_changed_by_the_limiter() {
    let mut options = options();
    options.max_true_peak(Db::new(-1.0));
    for frames in [0, 1, 239, 240, 241, 277, 278, 279, 10_000, 40_000] {
        let input = noise(frames, 0.4);
        assert_eq!(export_mono(&options, &input), input, "{frames} frames");
    }
}

/// All channels have the same gain, which is after that of the options.
#[test]
fn limiter_links_the_channels() {
    let input: Vec<f32> = noise(10_000, 1.0)
        .into_iter()
        .flat_map(|sample| [sample, 0.25 * sample])
        .collect();
    let spec = SignalSpec::new(ChannelMap::STEREO, RATE);
    let mut audio = AudioBuf::with_spec(spec, Origin::Stated);
    let block = Interleaved::new(&input, ChannelCount::STEREO).unwrap();
    audio.append(block).unwrap();
    let mut options = options();
    options.gain(Db::new(12.0)).max_true_peak(Db::new(0.0));
    let output = export(&options, &audio);
    let (left, right) = (output.as_planes().plane(0), output.as_planes().plane(1));
    let peak = left
        .iter()
        .fold(0f32, |peak, sample| peak.max(sample.abs()));
    assert!((0.7..=1.000_001).contains(&peak), "{peak}");
    for (left, right) in left.iter().zip(right) {
        assert!((0.25 * left - right).abs() < 1e-6);
    }
}

#[test]
fn invalid_maximum() {
    for max in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 201.0] {
        let mut file = Cursor::new(Vec::new());
        let mut options = options();
        options.max_true_peak(Db::new(max));
        let result = options.export(&mut file, &mono(&[0.0]));
        assert!(matches!(result, Err(ExportError::InvalidMaxTruePeak(_))));
        assert!(file.into_inner().is_empty());
    }
}

/// Returns the gain for each frame of a constant with one high sample.
fn gains_around_a_peak(rate: SampleRate, frames: usize, peak: usize) -> Vec<f32> {
    let mut input = vec![0.25; frames];
    input[peak] = 4.0;
    let mut options = options();
    options.max_true_peak(Db::new(0.0));
    let output = export(&options, &AudioBuf::from_mono(rate, &input));
    let output = output.as_planes().plane(0);
    let gains = output
        .iter()
        .zip(&input)
        .map(|(output, input)| output / input);
    gains.collect()
}

/// The times of the limiter do not depend on the sample rate.
#[test]
fn gain_around_a_peak() {
    for (rate, frames_per_ms) in [(RATE, 48), (SampleRate::new(192_000.0).unwrap(), 192)] {
        let peak = 100 * frames_per_ms;
        let gains = gains_around_a_peak(rate, 1500 * frames_per_ms, peak);
        // The gain falls in the 5 ms before the peak.
        assert!((gains[peak - 11 * frames_per_ms / 2] - 1.0).abs() < 1e-6);
        assert!(gains[peak - 9 * frames_per_ms / 2] < 0.99);
        assert!(gains[peak] <= 0.250_001);
        // The gain changes slowly, so there is no click.
        let steps = gains.windows(2).map(|gains| (gains[1] - gains[0]).abs());
        let max_step = steps.fold(0.0, f32::max);
        assert!(max_step < 0.3 / frames_per_ms as f32, "{max_step}");
        // The difference to 1 falls to 1/e in 100 ms.
        let after = gains[peak + 105 * frames_per_ms];
        assert!((0.68..0.75).contains(&after), "{after}");
        assert!(gains[peak + 1000 * frames_per_ms] > 0.9999);
    }
}

#[test]
fn report_has_the_gain_reduction() {
    let reduction_at = |options: &ExportOptions, peak: f32, position: usize| {
        let mut input = [0.0; 1000];
        input[position] = peak;
        let (_, report) = options
            .export(Cursor::new(Vec::new()), &mono(&input))
            .unwrap();
        report.max_gain_reduction.get()
    };
    let reduction = |options: &ExportOptions, peak| reduction_at(options, peak, 500);
    let mut options = options();
    assert_eq!(reduction(&options, 4.0), 0.0);
    options.max_true_peak(Db::new(-6.0));
    assert_eq!(reduction(&options, 0.4), 0.0);
    for position in [0, 500, 999] {
        let reduction = reduction_at(&options, 2.0, position);
        assert!((reduction - 12.02).abs() < 0.3, "{reduction}");
    }
}

#[test]
fn extreme_rates() {
    for rate in [2.1e6, 1e12, 1e300] {
        let rate = SampleRate::new(rate).unwrap();
        let mut file = Cursor::new(Vec::new());
        let mut options = options();
        options.max_true_peak(Db::new(0.0));
        let result = options.export(&mut file, &AudioBuf::from_mono(rate, &[0.0f32]));
        assert!(result.is_err());
        assert!(file.into_inner().is_empty());
    }
    // This is the highest rate.
    let audio = AudioBuf::from_mono(SampleRate::new(2e6).unwrap(), &[0.0f32]);
    let mut options = options();
    options.max_true_peak(Db::new(0.0));
    options.export(Cursor::new(Vec::new()), &audio).unwrap();
}

/// The fades follow the limiter, so it does not make them louder. They are complete in audio that is
/// shorter than the delay of the limiter.
#[test]
fn fades_follow_the_limiter() {
    let law = FadeLaw::EqualAmplitude;
    for frames in [10, 20_000] {
        let mut options = options();
        options.max_true_peak(Db::new(0.0));
        let mut expected = export_mono(&options, &vec![4.0; frames]);
        let len = Samples::new(8);
        for index in 0..8 {
            let (fade_out, fade_in) = law.gains::<f64>(Samples::new(index), len);
            expected[index] *= fade_in as f32;
            expected[frames - 8 + index] *= fade_out as f32;
        }
        options.fade_in(len, law).fade_out(len, law);
        for (found, expected) in export_mono(&options, &vec![4.0; frames])
            .iter()
            .zip(expected)
        {
            assert!((found - expected).abs() < 1e-6, "{found}, {expected}");
        }
    }
}

#[test]
fn block_size_does_not_change_the_file() {
    let input = noise(30_000, 2.0);
    let mut options = options();
    options.max_true_peak(Db::new(-1.0));
    let expected = export_mono(&options, &input);
    for block_len in [1, 100, 7777] {
        let spec = SignalSpec::new(ChannelMap::MONO, RATE);
        let file = Cursor::new(Vec::new());
        let mut exporter = options.create::<_, f32>(file, spec).unwrap();
        for block in input.chunks(block_len) {
            exporter.write(Planes::mono(block)).unwrap();
        }
        let file = decode(exporter.finish().unwrap().0);
        assert_eq!(file.as_planes().plane(0), expected, "{block_len}");
    }
}

/// A maximum slightly below 0 dB prevents clipping, also with dither.
#[test]
fn integers_are_not_clipped() {
    let input = mono(&noise(48_000, 4.0));
    for format in [WavSampleFormat::I16, WavSampleFormat::I24] {
        let mut options = ExportOptions::new(WavOptions::new(format));
        options.max_true_peak(Db::new(-0.1));
        let (_, report) = options.export(Cursor::new(Vec::new()), &input).unwrap();
        assert_eq!(report.clipped_samples, 0);
    }
}
