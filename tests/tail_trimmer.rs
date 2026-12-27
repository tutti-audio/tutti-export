//! Tests of the end of the sound after a song.

use tutti_buffers::{ChannelCount, ChannelIndex, ChannelMap, Planes, PlanesBuf, SignalSpec};
use tutti_export::{ExportTail, ProcessError, TailTrimmer};
use tutti_units::{Db, Frame, SampleRate, Samples, Seconds};

const STEREO: SignalSpec = SignalSpec::new(ChannelMap::STEREO, SampleRate::HZ_48000);
const MONO: SignalSpec = SignalSpec::new(ChannelMap::MONO, SampleRate::HZ_48000);

/// The time of `count` frames.
fn time(count: u32) -> Seconds {
    Seconds::new(f64::from(count) / 48_000.0)
}

/// A trimmer that ends when the sound is quieter than `below`, or after `max_frames`.
fn until_quiet(spec: SignalSpec, below: Db, max_silence: u32, max_length: u32) -> TailTrimmer<f32> {
    let tail = ExportTail::UntilQuiet {
        below,
        max_silence: time(max_silence),
        max_length: time(max_length),
    };
    TailTrimmer::new(spec, tail)
}

/// A tail at -60 dB, an amplitude of 0.001, that ends after 100 quiet frames or 1000 in all.
fn short(spec: SignalSpec) -> TailTrimmer<f32> {
    until_quiet(spec, Db::new(-60.0), 100, 1000)
}

/// Passes one channel in blocks, and returns the frames of the file and the number of blocks used.
fn run(mut tail: TailTrimmer<f32>, audio: &[f32], block: usize) -> (Vec<f32>, usize) {
    let mut file = Vec::new();
    let mut blocks = 0;
    for block in audio.chunks(block) {
        if tail.is_finished() {
            break;
        }
        blocks += 1;
        file.extend_from_slice(tail.process(Planes::mono(block)).unwrap().plane(0));
    }
    assert!(tail.is_finished());
    (file, blocks)
}

/// Quiet frames, with a loud one at each of `loud`.
fn frames(len: usize, loud: &[usize]) -> Vec<f32> {
    // The quiet frames differ, so that a missing or repeated one is found.
    let mut audio: Vec<f32> = (0..len).map(|index| index as f32 * 1e-7).collect();
    for &index in loud {
        audio[index] = -0.5;
    }
    audio
}

#[test]
fn ends_after_the_last_loud_frame() {
    let audio = frames(2000, &[0, 50, 149, 248]);
    for block in [1, 7, 99, 100, 101, 512, 2000] {
        let (file, blocks) = run(short(MONO), &audio, block);
        assert_eq!(file, audio[..249], "blocks of {block}");
        assert_eq!(blocks, 349_usize.div_ceil(block), "blocks of {block}");
    }
}

/// 99 quiet frames do not end the tail, and 100 do.
#[test]
fn sound_after_too_much_silence_is_lost() {
    for block in [1, 64, 2000] {
        let returns = frames(2000, &[10, 110]);
        assert_eq!(run(short(MONO), &returns, block).0, returns[..111]);
        let is_late = frames(2000, &[10, 111]);
        assert_eq!(run(short(MONO), &is_late, block).0, is_late[..11]);
    }
}

#[test]
fn a_silent_tail_is_empty() {
    let (file, _) = run(short(MONO), &frames(2000, &[]), 64);
    assert!(file.is_empty());
}

#[test]
fn a_tail_that_stays_loud_ends_at_its_maximum() {
    for block in [1, 64, 1000, 2000] {
        let (file, _) = run(short(MONO), &[0.5; 2000], block);
        assert_eq!(file.len(), 1000);
        // Quiet frames before the maximum are left out too.
        let audio = frames(
            2000,
            &[90, 180, 270, 360, 450, 540, 630, 720, 810, 900, 950, 1000],
        );
        assert_eq!(run(short(MONO), &audio, block).0, audio[..951]);
    }
    assert!(until_quiet(MONO, Db::new(-60.0), 100, 0).is_finished());
}

/// A frame is loud if one channel is, and all channels are returned.
#[test]
fn each_channel_counts() {
    let mut right = vec![0.0; 300];
    right[120] = 0.5;
    let mut left = vec![0.0; 300];
    left[60] = 0.5;
    let audio = PlanesBuf::from_channels(&[left.clone(), right.clone()]).unwrap();
    let mut tail = short(STEREO);
    let file = tail.process(audio.as_planes()).unwrap();
    assert_eq!(file.plane(0), &left[..121]);
    assert_eq!(file.plane(1), &right[..121]);
    assert!(tail.is_finished());
    let after = tail.process(audio.as_planes()).unwrap();
    assert_eq!(after.frames(), Samples::ZERO);
}

#[test]
fn the_threshold_is_quiet() {
    let run_at = |threshold: Db, level: f32| {
        let tail = until_quiet(MONO, threshold, 100, 48_000);
        let mut audio = vec![0.0; 200];
        audio[20] = level;
        run(tail, &audio, 200).0.len()
    };
    assert_eq!(run_at(Db::UNITY, 1.0), 0);
    assert_eq!(run_at(Db::UNITY, 1.001), 21);
    let silence = Db::new(f64::NEG_INFINITY);
    assert_eq!(run_at(silence, f32::MIN_POSITIVE), 21);
    assert_eq!(run_at(silence, 0.0), 0);
}

#[test]
fn defaults_are_2_and_30_seconds() {
    let blocks_until_end = |level: f32| {
        let tail = ExportTail::until_quiet(Db::new(-60.0));
        let mut tail = TailTrimmer::new(MONO, tail);
        let mut blocks = 0;
        while !tail.is_finished() {
            tail.process(Planes::mono(&[level; 480])).unwrap();
            blocks += 1;
        }
        blocks
    };
    assert_eq!(blocks_until_end(0.0), 200);
    assert_eq!(blocks_until_end(0.5), 3000);
}

#[test]
fn an_invalid_block_is_ignored() {
    let mut tail = short(MONO);
    let first = tail.process(Planes::mono(&[0.5; 10])).unwrap();
    assert_eq!(first.frames(), Samples::new(10));
    assert_eq!(
        tail.process(Planes::mono(&[0.5, f32::NAN])).unwrap_err(),
        ProcessError::InvalidSample {
            frame: Frame::new(11),
            channel: ChannelIndex::new(0).unwrap(),
        }
    );
    let stereo = PlanesBuf::zero(ChannelCount::STEREO, Samples::new(4));
    assert!(matches!(
        tail.process(stereo.as_planes()),
        Err(ProcessError::ChannelCountMismatch { .. })
    ));
    let next = tail.process(Planes::mono(&[0.25; 3])).unwrap();
    assert_eq!(next.plane(0), [0.25; 3]);
}

/// Loud audio after the end is not returned, whichever limit ended the tail.
#[test]
fn a_finished_tail_stays_finished() {
    let mut silent = short(MONO);
    silent.process(Planes::mono(&[0.0; 100])).unwrap();
    let mut long = short(MONO);
    long.process(Planes::mono(&[0.5; 1000])).unwrap();
    for mut tail in [silent, long] {
        assert!(tail.is_finished());
        let after = tail.process(Planes::mono(&[0.5; 10])).unwrap();
        assert_eq!(after.frames(), Samples::ZERO);
    }
}

/// Quiet frames that are kept between calls keep their channels.
#[test]
fn kept_frames_have_all_channels() {
    let left = frames(400, &[5, 90]);
    let right: Vec<f32> = left.iter().map(|sample| sample * 0.5).collect();
    let audio = PlanesBuf::from_channels(&[left.clone(), right.clone()]).unwrap();
    let mut tail = short(STEREO);
    let mut file = PlanesBuf::new(ChannelCount::STEREO);
    for start in (0..400).step_by(7) {
        let block = audio.as_planes().slice(start..(start + 7).min(400));
        file.append_planes(tail.process(block).unwrap()).unwrap();
    }
    assert!(tail.is_finished());
    assert_eq!(file.as_planes().plane(0), &left[..91]);
    assert_eq!(file.as_planes().plane(1), &right[..91]);
}

#[test]
fn no_silence_is_the_same_as_one_frame() {
    for max_silence in [0, 1] {
        let tail = until_quiet(MONO, Db::new(-60.0), max_silence, 1000);
        assert!(!tail.is_finished());
        assert_eq!(run(tail, &[0.5, 0.5, 0.0, 0.5], 4).0, [0.5, 0.5]);
    }
}

#[test]
fn a_length_is_taken_as_it_is_also_if_silent() {
    for block in [1, 64, 1000, 2000] {
        let audio = frames(2000, &[10]);
        let tail = TailTrimmer::new(MONO, ExportTail::Length(time(1000)));
        let (file, blocks) = run(tail, &audio, block);
        assert_eq!(file, audio[..1000], "blocks of {block}");
        assert_eq!(blocks, 1000_usize.div_ceil(block), "blocks of {block}");
    }
}

/// The frames are those of the block, not a copy.
#[test]
fn a_length_returns_the_block_without_a_copy() {
    let audio = [0.5; 100];
    let mut trimmer = TailTrimmer::new(MONO, ExportTail::Length(time(1000)));
    let returned = trimmer.process(Planes::mono(&audio)).unwrap();
    assert!(std::ptr::eq(returned.plane(0), &audio));
}

#[test]
fn a_cut_tail_is_over_at_once() {
    let mut trimmer = TailTrimmer::<f32>::new(MONO, ExportTail::Cut);
    assert!(trimmer.is_finished());
    let returned = trimmer.process(Planes::mono(&[0.5; 10])).unwrap();
    assert_eq!(returned.frames(), Samples::ZERO);
    assert_eq!(ExportTail::default(), ExportTail::Cut);
}

/// The exporter refuses samples that are not numbers, so a length does not read them.
#[test]
fn a_length_does_not_read_the_samples() {
    let mut trimmer = TailTrimmer::new(MONO, ExportTail::Length(time(10)));
    let returned = trimmer.process(Planes::mono(&[f32::NAN; 4])).unwrap();
    assert_eq!(returned.frames(), Samples::new(4));
    let stereo = PlanesBuf::<f32>::zero(ChannelCount::STEREO, Samples::new(4));
    assert!(matches!(
        trimmer.process(stereo.as_planes()),
        Err(ProcessError::ChannelCountMismatch { .. })
    ));
}

#[test]
fn an_infinite_time_is_no_limit() {
    let audio = frames(2000, &[0, 1500]);
    let forever = Seconds::new(f64::INFINITY);
    // Longer than the audio in every way.
    let tail = ExportTail::Length(forever);
    let mut trimmer = TailTrimmer::new(MONO, tail);
    let returned = trimmer.process(Planes::mono(&audio)).unwrap();
    assert_eq!(returned.frames(), Samples::new(2000));
    assert!(!trimmer.is_finished());

    let tail = ExportTail::UntilQuiet {
        below: Db::new(-60.0),
        max_silence: forever,
        max_length: forever,
    };
    let mut trimmer = TailTrimmer::new(MONO, tail);
    let returned = trimmer.process(Planes::mono(&audio)).unwrap();
    assert_eq!(returned.frames(), Samples::new(1501));
    assert!(!trimmer.is_finished());
}

#[test]
fn a_time_that_is_negative_or_not_a_number_is_zero() {
    for seconds in [-1.0, f64::NEG_INFINITY, f64::NAN] {
        let time = Seconds::new(seconds);
        let tail = TailTrimmer::<f32>::new(MONO, ExportTail::Length(time));
        assert!(tail.is_finished(), "{seconds}");
        let tail = ExportTail::UntilQuiet {
            below: Db::new(-60.0),
            max_silence: Seconds::new(1.0),
            max_length: time,
        };
        assert!(
            TailTrimmer::<f32>::new(MONO, tail).is_finished(),
            "{seconds}"
        );
        // As a silence it is one frame.
        let tail = ExportTail::UntilQuiet {
            below: Db::new(-60.0),
            max_silence: time,
            max_length: Seconds::new(1.0),
        };
        let trimmer = TailTrimmer::new(MONO, tail);
        assert_eq!(run(trimmer, &[0.5, 0.0, 0.5], 3).0, [0.5], "{seconds}");
    }
}

#[test]
fn a_level_that_is_not_a_number_is_negative_infinity() {
    let trimmer = until_quiet(MONO, Db::new(f64::NAN), 2, 10);
    let audio = [f32::MIN_POSITIVE, 0.0, 0.0, 0.5];
    assert_eq!(run(trimmer, &audio, 4).0, [f32::MIN_POSITIVE]);
}
