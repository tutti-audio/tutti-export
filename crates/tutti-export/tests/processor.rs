//! Tests of the conversion of channels, sample rate and range.

use std::ops::Bound;

use tutti_buffers::{
    AudioBuf, ChannelCount, ChannelIndex, ChannelMap, Float, Interleaved, Origin, Planes,
    PlanesBuf, SignalSpec, SoundSystem, Speaker, SpeakerArrangement,
};
use tutti_export::{
    ConvertError, ProcessError, Processor, ProcessorOptions, RenderSample, SpecError,
};
use tutti_nodes_stream::{Conversion, MemorySource};
use tutti_units::{Frame, SampleRate, Samples};

fn rate(hertz: u32) -> SampleRate {
    SampleRate::new(f64::from(hertz)).unwrap()
}

fn frames(range: std::ops::Range<u64>) -> std::ops::Range<Frame> {
    Frame::new(range.start)..Frame::new(range.end)
}

/// Returns noise with the given number of frames, which is different in each channel.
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

/// Returns the interleaved output for `audio` in blocks of `block_len` frames.
fn process(mut processor: Processor<f32>, audio: &AudioBuf<f32>, block_len: usize) -> Vec<f32> {
    let total = audio.frames().get();
    let mut output = Vec::new();
    for start in (0..total).step_by(block_len) {
        let block = audio.as_planes().slice(start..total.min(start + block_len));
        output.extend_from_slice(processor.process(block).unwrap().samples());
    }
    output.extend_from_slice(processor.finish().unwrap().as_interleaved().samples());
    output
}

fn interleave(audio: &AudioBuf<f32>) -> Vec<f32> {
    let mut samples = vec![0.0; audio.frames().get() * audio.channels().count()];
    audio.as_planes().interleave_into(&mut samples).unwrap();
    samples
}

#[test]
fn no_options_change_nothing() {
    // A rate that is not a whole number only matters if it is converted.
    let spec = SignalSpec::new(
        SoundSystem::Surround51.into(),
        SampleRate::new(44_099.5).unwrap(),
    );
    for frames in [0, 1, 5000] {
        let audio = noise::<f32>(spec, frames);
        assert!(ProcessorOptions::new().convert(&audio).unwrap() == audio);
    }
}

#[test]
fn same_samples_as_a_conversion_of_a_whole_buffer() {
    fn check<F: RenderSample + tutti_nodes_stream::rubato::Sample>(input: u32, output: u32) {
        for frames in [0, 1, 4095, 20_000] {
            let audio = noise::<F>(SignalSpec::new(ChannelMap::STEREO, rate(input)), frames);
            let sink = AudioBuf::new(ChannelCount::STEREO, rate(output));
            let conversion =
                Conversion::<F, _, _>::new(MemorySource::new(audio.clone()), sink).unwrap();
            let expected = conversion.run().unwrap();
            let mut options = ProcessorOptions::new();
            let converted = options.sample_rate(rate(output)).convert(&audio).unwrap();
            assert_eq!(converted.frames(), expected.frames());
            assert!(
                converted.as_planes() == expected.as_planes(),
                "{frames} frames"
            );
        }
    }
    for (input, output) in [
        (48_000, 44_100),
        (44_100, 48_000),
        (96_000, 48_000),
        (8000, 192_000),
        (44_100, 44_101),
    ] {
        check::<f32>(input, output);
        check::<f64>(input, output);
    }
}

#[test]
fn block_size_does_not_change_the_output() {
    let audio = noise(SignalSpec::new(ChannelMap::STEREO, rate(48_000)), 20_000);
    for output_rate in [48_000, 44_100] {
        let mut options = ProcessorOptions::new();
        options
            .channels(ChannelMap::MONO)
            .sample_rate(rate(output_rate))
            .latency(Samples::new(100))
            .range(frames(5000..15_001));
        let expected = interleave(&options.convert(&audio).unwrap());
        for block_len in [1, 63, 4096, 4097, 20_000] {
            let processor = options.processor(audio.spec()).unwrap();
            let output = process(processor, &audio, block_len);
            assert!(output == expected, "blocks of {block_len} frames");
        }
    }
}

/// A tone at the new rate has the values of the same tone at the same times.
#[test]
fn resampled_tone_has_no_delay() {
    let tone =
        |rate: f64, frame: usize| (frame as f64 / rate * 1000.0 * std::f64::consts::TAU).sin();
    let samples: Vec<f64> = (0..48_000).map(|frame| tone(48_000.0, frame)).collect();
    let audio = AudioBuf::from_mono(rate(48_000), &samples);
    let converted = ProcessorOptions::new()
        .sample_rate(rate(44_100))
        .convert(&audio)
        .unwrap();
    assert_eq!(converted.frames(), Samples::new(44_100));
    let planes = converted.as_planes();
    // The ends are affected by the silence around the tone.
    for (frame, sample) in planes.plane(0).iter().enumerate().skip(5000).take(34_000) {
        assert!(
            (sample - tone(44_100.0, frame)).abs() < 1e-8,
            "frame {frame}"
        );
    }
}

#[test]
fn adjacent_ranges_join_exactly() {
    let audio = noise(SignalSpec::new(ChannelMap::STEREO, rate(48_000)), 20_000);
    for output_rate in [48_000, 44_100, 96_000] {
        let convert = |start, end| {
            let mut options = ProcessorOptions::new();
            options
                .sample_rate(rate(output_rate))
                .range(frames(start..end));
            interleave(&options.convert(&audio).unwrap())
        };
        let positions = [0, 1, 2, 4096, 7777, 7777, 19_999, 20_000];
        let parts: Vec<f32> = positions
            .array_windows()
            .flat_map(|&[start, end]| convert(start, end))
            .collect();
        assert!(parts == convert(0, 20_000), "{output_rate} Hz");
    }
}

/// The bounds have the same meaning as for other ranges.
#[test]
fn kinds_of_ranges() {
    let audio = AudioBuf::from_mono(rate(48_000), &[0.0f32, 0.1, 0.2, 0.3]);
    let convert = |options: &mut ProcessorOptions| interleave(&options.convert(&audio).unwrap());
    let (one, two) = (Frame::new(1), Frame::new(2));
    assert_eq!(
        convert(ProcessorOptions::new().range(one..)),
        [0.1, 0.2, 0.3]
    );
    assert_eq!(convert(ProcessorOptions::new().range(..two)), [0.0, 0.1]);
    assert_eq!(
        convert(ProcessorOptions::new().range(one..=two)),
        [0.1, 0.2]
    );
    assert_eq!(convert(ProcessorOptions::new().range(one..one)), []);
    let after_one = (Bound::Excluded(one), Bound::Unbounded);
    assert_eq!(
        convert(ProcessorOptions::new().range(after_one)),
        [0.2, 0.3]
    );
    assert_eq!(
        convert(ProcessorOptions::new().range(one..).range(..)).len(),
        4
    );
}

/// The audio is the same as without the frames of the latency.
#[test]
fn latency_is_removed_before_resampling() {
    let audio = noise::<f32>(SignalSpec::new(ChannelMap::STEREO, rate(48_000)), 10_000);
    let rest = AudioBuf::from_planes(rate(48_000), audio.as_planes().slice(4321..));
    let mut options = ProcessorOptions::new();
    options.sample_rate(rate(44_100));
    let expected = options.convert(&rest).unwrap();
    let converted = options.latency(Samples::new(4321)).convert(&audio).unwrap();
    assert!(converted == expected);
}

/// The output is complete after the needed frames and not before. More audio changes nothing.
#[test]
fn needed_frames() {
    let audio = noise::<f32>(SignalSpec::new(ChannelMap::MONO, rate(48_000)), 40_000);
    let part = |frames| AudioBuf::from_planes(rate(48_000), audio.as_planes().slice(..frames));
    // The delay of the resampler needs another block for some of the ends.
    for end in (6000..16_000).step_by(500) {
        for output_rate in [48_000, 44_100, 96_000] {
            let mut options = ProcessorOptions::new();
            options
                .sample_rate(rate(output_rate))
                .latency(Samples::new(10))
                .range(frames(100..end));
            let processor = || options.processor::<f32>(audio.spec()).unwrap();
            let needed = processor().needed_frames().unwrap().get() as usize;
            let expected = interleave(&options.convert(&audio).unwrap());
            let returned = |frames| {
                let mut processor = processor();
                let block = processor
                    .process(audio.as_planes().slice(..frames))
                    .unwrap();
                block.samples().to_vec()
            };
            assert!(returned(needed) == expected);
            assert!(returned(needed - 1).len() < expected.len());

            let input_end = 10 + end as usize;
            let shorter = interleave(&options.convert(&part(input_end)).unwrap());
            assert_eq!(shorter.len(), expected.len());
            assert_eq!(shorter == expected, needed == input_end);
        }
    }
}

#[test]
fn needed_frames_of_other_ranges() {
    let spec = SignalSpec::new(ChannelMap::MONO, rate(48_000));
    let needed = |options: &mut ProcessorOptions| {
        let processor = options.sample_rate(rate(96_000)).processor::<f32>(spec);
        processor.unwrap().needed_frames()
    };
    assert_eq!(needed(&mut ProcessorOptions::new()), None);
    let mut empty = ProcessorOptions::new();
    empty.latency(Samples::new(10)).range(frames(5..5));
    assert_eq!(needed(&mut empty), Some(Frame::new(15)));
    let mut longest = ProcessorOptions::new();
    longest.range(frames(0..u64::MAX));
    assert_eq!(needed(&mut longest), Some(Frame::new(u64::MAX)));
}

/// The sums of the resampler do not overflow.
#[test]
fn largest_samples() {
    let samples = [[1e18f32, -1e18].repeat(5000), vec![1e18; 10_000]].concat();
    let surround = ChannelCount::from(6u16);
    let channels: Vec<Vec<f32>> = (0..surround.count()).map(|_| samples.clone()).collect();
    let audio = AudioBuf::from_parts(
        PlanesBuf::from_channels(&channels).unwrap(),
        SignalSpec::new(SoundSystem::Surround51.into(), rate(48_000)),
        Origin::Stated,
    );
    for output_rate in [44_100, 48_001, 192_000] {
        let mut options = ProcessorOptions::new();
        options
            .channels(ChannelMap::STEREO)
            .sample_rate(rate(output_rate));
        let converted = options.convert(audio.as_ref().unwrap()).unwrap();
        assert!(
            interleave(&converted)
                .iter()
                .all(|sample| sample.is_finite())
        );
    }
}

#[test]
fn output_frames() {
    for (output_rate, range) in [(44_100, 0..9000), (96_000, 77..8888), (48_000, 5..6)] {
        let mut options = ProcessorOptions::new();
        options
            .sample_rate(rate(output_rate))
            .latency(Samples::new(10))
            .range(frames(range));
        let audio = noise::<f32>(SignalSpec::new(ChannelMap::MONO, rate(48_000)), 9010);
        let processor = options.processor::<f32>(audio.spec()).unwrap();
        let expected = processor.output_frames(Frame::new(9010)).get();
        assert_eq!(
            options.convert(&audio).unwrap().frames().get() as u64,
            expected
        );
        assert_eq!(processor.output_frames(Frame::new(3)), Frame::ZERO);
    }
}

#[test]
fn surround_to_stereo() {
    let surround = ChannelMap::from(SoundSystem::Surround51);
    let audio = AudioBuf::from_parts(
        PlanesBuf::from_channels(&[[0.1f64], [0.2], [0.4], [0.8], [0.01], [0.02]].map(Vec::from))
            .unwrap(),
        SignalSpec::new(surround, rate(48_000)),
        Origin::Stated,
    )
    .unwrap();
    let stereo = ProcessorOptions::new()
        .channels(ChannelMap::STEREO)
        .convert(&audio)
        .unwrap();
    // The centre and the surround speaker of each side are 3 dB quieter (ITU-R BS.775).
    let expected = [
        0.1 + (0.4 + 0.01) * 0.5f64.sqrt(),
        0.2 + (0.4 + 0.02) * 0.5f64.sqrt(),
    ];
    for (channel, expected) in expected.into_iter().enumerate() {
        assert!((stereo.as_planes().plane(channel)[0] - expected).abs() < 1e-15);
    }
}

/// WAV files have the rear speakers of 7.1 before the side speakers.
#[test]
fn same_speakers_in_another_order() {
    use Speaker::{BackLeft, BackRight, SideLeft, SideRight};
    use Speaker::{FrontCenter, FrontLeft, FrontRight, LowFrequency};
    let front = [FrontLeft, FrontRight, FrontCenter, LowFrequency];
    let arrangement = |rest: [Speaker; 4]| {
        ChannelMap::from(SpeakerArrangement::new(front.into_iter().chain(rest)).unwrap())
    };
    let input = arrangement([SideLeft, SideRight, BackLeft, BackRight]);
    let output = arrangement([BackLeft, BackRight, SideLeft, SideRight]);
    let audio = noise::<f32>(SignalSpec::new(input, rate(48_000)), 10);
    let converted = ProcessorOptions::new()
        .channels(output)
        .convert(&audio)
        .unwrap();
    for (to, from) in [0, 1, 2, 3, 6, 7, 4, 5].into_iter().enumerate() {
        assert_eq!(
            converted.as_planes().plane(to),
            audio.as_planes().plane(from)
        );
    }
}

#[test]
fn unsupported_specs() {
    let spec = SignalSpec::new(ChannelMap::STEREO, rate(48_000));
    let error = |options: &mut ProcessorOptions, spec| options.processor::<f32>(spec).unwrap_err();
    let three_channels = ChannelMap::Discrete(ChannelCount::from(3u16));
    assert!(matches!(
        error(ProcessorOptions::new().channels(three_channels), spec),
        SpecError::Channels(_)
    ));
    let mut empty = spec;
    empty.channels = ChannelMap::EMPTY;
    assert!(matches!(
        error(&mut ProcessorOptions::new(), empty),
        SpecError::Channels(_)
    ));
    // The second one is a prime number, so the shortest block has as many frames.
    for output in [44_100.5, 4_294_967_291.0] {
        let output = SampleRate::new(output).unwrap();
        assert_eq!(
            error(ProcessorOptions::new().sample_rate(output), spec),
            SpecError::UnsupportedRates {
                input: spec.sample_rate,
                output
            }
        );
    }
    // Blocks of these would need gigabytes.
    let many_channels = ChannelMap::Discrete(ChannelCount::from(u16::MAX));
    let (input, output) = (rate(48_000), rate(44_100));
    assert_eq!(
        error(
            ProcessorOptions::new().sample_rate(output),
            SignalSpec::new(many_channels, input)
        ),
        SpecError::UnsupportedRates { input, output }
    );
    let (start, end) = (Frame::new(2), Frame::new(1));
    assert_eq!(
        error(ProcessorOptions::new().range(start..end), spec),
        SpecError::InvalidRange { start, end }
    );
}

/// A block that causes an error is not used, so that the caller can replace it.
#[test]
fn invalid_blocks() {
    let spec = SignalSpec::new(ChannelMap::STEREO, rate(48_000));
    let mut processor = ProcessorOptions::new().processor::<f32>(spec).unwrap();
    fn block(samples: &[f32]) -> Planes<'_, f32> {
        Planes::new(samples, ChannelCount::STEREO).unwrap()
    }
    processor.process(block(&[0.1, 0.2])).unwrap();
    assert_eq!(
        processor.process(Planes::mono(&[0.1])).unwrap_err(),
        ProcessError::ChannelCountMismatch {
            expected: ChannelCount::STEREO,
            found: ChannelCount::MONO,
        }
    );
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.1e18, -1.1e18] {
        let samples = [0.0, 0.0, value, 0.0, value, 0.0];
        // The first frame counts, not the first channel.
        assert_eq!(
            processor.process(block(&samples)).unwrap_err(),
            ProcessError::InvalidSample {
                frame: Frame::new(2),
                channel: ChannelIndex::new(1).unwrap(),
            }
        );
    }
    assert_eq!(processor.position(), Frame::new(1));
    assert_eq!(
        processor.process(block(&[0.3, 0.4])).unwrap().samples(),
        [0.3, 0.4]
    );
}

#[test]
fn too_few_frames() {
    let audio = AudioBuf::from_mono(rate(48_000), &[0.0f32; 10]);
    let error = |options: &mut ProcessorOptions| options.convert(&audio).unwrap_err();
    let expected = |expected| {
        ConvertError::Process(ProcessError::TooFewFrames {
            expected: Frame::new(expected),
            found: Frame::new(10),
        })
    };
    assert_eq!(
        error(ProcessorOptions::new().latency(Samples::new(11))),
        expected(11)
    );
    assert_eq!(
        error(ProcessorOptions::new().range(Frame::new(11)..)),
        expected(11)
    );
    assert_eq!(
        error(
            ProcessorOptions::new()
                .latency(Samples::new(3))
                .range(..Frame::new(8))
        ),
        expected(11)
    );
    let mut exact = ProcessorOptions::new();
    exact.latency(Samples::new(3)).range(..Frame::new(7));
    assert_eq!(exact.convert(&audio).unwrap().frames(), Samples::new(7));
}
