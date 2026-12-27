//! Tests of the fades.

use std::io::Cursor;
use std::ops::RangeBounds;

use tutti_buffers::{AudioBuf, ChannelCount, ChannelMap, Interleaved, Origin, Planes, SignalSpec};
use tutti_export::{
    ExportError, ExportOptions, FadeLaw, RenderSpec, Report, WavOptions, WavSampleFormat, tutti_wav,
};
use tutti_units::{Frame, SampleRate, Samples};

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

/// Returns the frames of `range` of the file of mono `samples`.
fn export_mono_range(
    options: &ExportOptions,
    samples: &[f32],
    range: impl RangeBounds<Frame>,
) -> Vec<f32> {
    let (file, report) = export_range(options, &mono(samples), range).unwrap();
    let file = decode(file);
    assert_eq!(report.output_frames.get(), file.frames().get() as u64);
    file.as_planes().plane(0).to_vec()
}

fn export_mono(options: &ExportOptions, samples: &[f32]) -> Vec<f32> {
    export(options, &mono(samples))
        .as_planes()
        .plane(0)
        .to_vec()
}

const LAWS: [FadeLaw; 3] = [
    FadeLaw::EqualAmplitude,
    FadeLaw::EqualPower,
    FadeLaw::RaisedCosine,
];

/// Returns the gains of a fade in. Those of a fade out are the same in reverse.
fn fade_gains(law: FadeLaw, len: usize) -> Vec<f32> {
    let gains = (0..len).map(|frame| {
        let (_, gain) = law.gains::<f64>(Samples::new(frame), Samples::new(len));
        gain as f32
    });
    gains.collect()
}

#[track_caller]
fn assert_close(found: &[f32], expected: &[f32]) {
    assert_eq!(found.len(), expected.len());
    for (found, expected) in found.iter().zip(expected) {
        assert!((found - expected).abs() < 1e-6, "{found}, {expected}");
    }
}

#[test]
fn fades() {
    for law in LAWS {
        let mut options = options();
        options.fade_in(Samples::new(20), law);
        let mut expected = fade_gains(law, 20);
        expected.resize(100, 1.0);
        assert_close(&export_mono(&options, &[1.0; 100]), &expected);

        options.fade_out(Samples::new(30), law);
        let fade_out = fade_gains(law, 30);
        for (sample, gain) in expected.iter_mut().rev().zip(&fade_out) {
            *sample = *gain;
        }
        assert_close(&export_mono(&options, &[1.0; 100]), &expected);

        // The fades are at the ends of the range, which can be known or not.
        let open = export_mono_range(&options, &[1.0; 150], Frame::new(50)..);
        assert_close(&open, &expected);
        let range = Frame::new(50)..Frame::new(150);
        assert_close(&export_mono_range(&options, &[1.0; 400], range), &expected);
    }
}

/// All channels of a frame have the same gain.
#[test]
fn fades_of_stereo() {
    let law = FadeLaw::EqualPower;
    let spec = SignalSpec::new(ChannelMap::STEREO, RATE);
    let mut audio = AudioBuf::with_spec(spec, Origin::Stated);
    let samples = [1.0, -0.5].repeat(100);
    let block = Interleaved::new(&samples, ChannelCount::STEREO).unwrap();
    audio.append(block).unwrap();
    let mut options = options();
    options
        .fade_in(Samples::new(20), law)
        .fade_out(Samples::new(30), law);
    let output = export(&options, &audio);
    let mut expected = fade_gains(law, 20);
    expected.resize(70, 1.0);
    expected.extend(fade_gains(law, 30).iter().rev());
    assert_close(output.as_planes().plane(0), &expected);
    expected.iter_mut().for_each(|sample| *sample *= -0.5);
    assert_close(output.as_planes().plane(1), &expected);
}

#[test]
fn fades_that_are_longer_than_the_audio() {
    let law = FadeLaw::EqualAmplitude;
    let mut expected = fade_gains(law, 10);
    expected.reverse();
    let mut options = options();
    options.fade_out(Samples::new(usize::MAX), law);
    assert_close(&export_mono(&options, &[1.0; 10]), &expected);
    assert_close(&export_mono(&options, &[]), &[]);
    options.fade_in(Samples::new(usize::MAX), law);
    assert_close(&export_mono(&options, &[1.0; 10]), &[0.0; 10]);
    options
        .fade_in(Samples::ZERO, law)
        .fade_out(Samples::ZERO, law);
    assert_close(&export_mono(&options, &[1.0; 10]), &[1.0; 10]);
}

/// The length of a fade is a time, so it has more frames at a higher rate.
#[test]
fn fades_at_another_rate() {
    let law = FadeLaw::RaisedCosine;
    let mut options = options();
    options
        .sample_rate(SampleRate::HZ_96000)
        .fade_in(Samples::new(100), law)
        .fade_out(Samples::new(200), law);
    // The range is far from the ends of the audio, where the resampler has a step.
    let range = Frame::new(5000)..Frame::new(6000);
    let output = export_mono_range(&options, &[0.5; 11_000], range);
    let mut expected = vec![0.5; 2000];
    for (sample, gain) in expected.iter_mut().zip(fade_gains(law, 200)) {
        *sample *= gain;
    }
    for (sample, gain) in expected.iter_mut().rev().zip(fade_gains(law, 400)) {
        *sample *= gain;
    }
    for (found, expected) in output.iter().zip(&expected) {
        assert!((found - expected).abs() < 1e-4, "{found}, {expected}");
    }
}

/// The resampler returns such short audio only at the end.
#[test]
fn fade_of_short_resampled_audio() {
    let law = FadeLaw::EqualAmplitude;
    let mut options = options();
    options.sample_rate(SampleRate::HZ_96000);
    let mut expected = export_mono(&options, &[1.0; 10]);
    for (sample, gain) in expected.iter_mut().zip(fade_gains(law, 20)) {
        *sample *= gain;
    }
    options.fade_in(Samples::new(10), law);
    assert_close(&export_mono(&options, &[1.0; 10]), &expected);
}

#[test]
fn block_size_does_not_change_the_file() {
    let input: Vec<f32> = (0..30_000).map(|frame| (frame as f32).sin()).collect();
    let mut options = options();
    options
        .fade_in(Samples::new(500), FadeLaw::EqualPower)
        .fade_out(Samples::new(20_000), FadeLaw::EqualPower);
    let expected = export_mono(&options, &input);
    assert_eq!(expected.len(), input.len());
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
