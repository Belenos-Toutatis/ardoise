//! Tests of the narration shared by a split: the packets cut to the sample, the sound in step with
//! the strokes in both time bases, the edges, damaged bytes.

use std::time::Instant;

use ardoise_core::note::{A4_LANDSCAPE, Background, Layer, Origin, Paper, Template, Timing};
use ardoise_core::ops::{NewNote, split_at_time};
use ardoise_ink::{Point, Rgba, Stroke, Tool};

use super::*;
use crate::microphone::simulated_narration;
use crate::replay::ReplayOptions;
use crate::{AudioClip, Narration, decode_narration, encode_narration};

/// Samples per channel in a millisecond.
const PER_MS: u64 = NARRATION_SAMPLE_RATE as u64 / 1000;

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// Deterministic pseudo-random numbers.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) % n
    }
}

/// A stroke on `layer` with a sample at each of `times`.
fn stroke(layer: u32, times: impl IntoIterator<Item = u32>) -> Stroke {
    Stroke {
        tool: Tool::Ballpoint,
        color: Rgba::BLACK,
        width: 60.0,
        layer,
        points: times
            .into_iter()
            .map(|t| Point {
                x: 1000.0,
                y: 1000.0,
                pressure: 0.5,
                t,
            })
            .collect(),
    }
}

/// A note of two layers, the second one hidden.
fn note(strokes: Vec<Stroke>) -> Note {
    Note {
        id: "00000000-0000-4000-8000-000000000000".into(),
        title: "Leçon".into(),
        created: 1_700_000_000_000,
        modified: 1_700_000_000_000,
        page: A4_LANDSCAPE,
        background: Background {
            paper: Paper::White,
            template: Template::Blank,
            texture: false,
        },
        background_image: None,
        tags: vec![],
        favorite: false,
        layers: [true, false]
            .into_iter()
            .map(|visible| Layer {
                name: "Calque".into(),
                visible,
            })
            .collect(),
        strokes,
        objects: Vec::new(),
        timing: Timing::Recorded,
        origin: Origin::Ardoise,
    }
}

fn split_of(note: &Note, at_ms: u32) -> Split {
    let new = NewNote {
        id: "new".into(),
        title: "Suite".into(),
        now: 1_700_000_100_000,
    };
    split_at_time(note, at_ms, new).unwrap()
}

fn sound(length: Duration, base: NarrationBase, options: ReplayOptions, start_ms: i64) -> Vec<u8> {
    encode_narration(&Narration {
        clip: simulated_narration(length, 1),
        base,
        options,
        start_ms,
    })
    .unwrap()
}

/// The packets of one second of sound, for streams of any length without encoding them.
struct Second(Vec<u8>);

impl Second {
    fn new() -> Self {
        Self(sound(
            ms(1_000),
            NarrationBase::Note,
            ReplayOptions::default(),
            0,
        ))
    }

    /// A stream of `length` in `base` time from `start_ms`, the second repeated.
    fn repeated(
        &self,
        length: Duration,
        base: NarrationBase,
        options: ReplayOptions,
        start_ms: i64,
    ) -> Vec<u8> {
        let parsed = parse(&self.0).unwrap();
        let packets = &parsed.stream.packets;
        let regular: Vec<&[u8]> = (2..52).filter_map(|i| packets.packet(i)).collect();
        assert!(regular.iter().all(|p| packet_frames(p) == Some(960)));
        let end = length.as_millis() as u64 * PER_MS + u64::from(parsed.head.pre_skip);
        let stream: Vec<StreamPacket<'_>> = (0..end.div_ceil(960))
            .map(|i| StreamPacket {
                data: regular[i as usize % regular.len()],
                end: (i + 1) * 960,
            })
            .collect();
        write_stream(
            packets.packet(0).unwrap(),
            &tags_packet(base, options, start_ms),
            &stream,
            end,
        )
        .unwrap()
    }
}

fn header(audio: &[u8]) -> NarrationHeader {
    narration_header(audio).unwrap()
}

fn millis(duration: Duration) -> f64 {
    duration.as_nanos() as f64 / 1e6
}

/// Signal-to-noise ratio of `piece` against the same samples of the whole sound, in dB.
fn snr(whole: &[i16], piece: &[i16]) -> f64 {
    assert_eq!(whole.len(), piece.len());
    let (signal, noise) = whole
        .iter()
        .zip(piece)
        .fold((0f64, 0f64), |(s, n), (&a, &b)| {
            let (a, b) = (f64::from(a), f64::from(b));
            (s + a * a, n + (a - b) * (a - b))
        });
    10.0 * (signal.max(1.0) / noise.max(1e-3)).log10()
}

#[test]
fn a_piece_is_the_same_sound_to_the_sample() {
    for channels in [1u16, 2] {
        let clip = simulated_narration(ms(6_017), channels);
        let audio = encode_narration(&Narration {
            clip,
            base: NarrationBase::Note,
            options: ReplayOptions::default(),
            start_ms: 0,
        })
        .unwrap();
        let whole = decode_narration(&audio).unwrap().clip.samples;
        let sound = Sound::new(parse(&audio).unwrap()).unwrap();
        assert_eq!(sound.length, 6_017 * PER_MS);
        let per_channel = usize::from(channels);
        let mut worst = f64::INFINITY;
        for (from, to) in [
            (0, 1),
            (0, 960),
            (0, 48_000),
            (1, 48_001),
            (959, 2_000),
            (3_528, 3_529),
            (3_529, 100_000),
            (48_000, 96_000),
            (50_123, 50_124),
            (100_001, 200_002),
            (200_002, sound.length),
            (244_800, 254_400),
            (sound.length - 1, sound.length),
            (0, sound.length),
        ] {
            let piece = sound.piece(from..to, -250).unwrap().unwrap();
            let decoded = decode_narration(&piece).unwrap();
            assert_eq!(decoded.start_ms, -250);
            assert_eq!(decoded.clip.channels, channels);
            let expected = &whole[from as usize * per_channel..to as usize * per_channel];
            assert_eq!(
                decoded.clip.samples.len(),
                expected.len(),
                "{channels} ch, {from}..{to}"
            );
            // Quiet passages apart, the decoder has settled when the piece begins.
            if to - from > 100 {
                let snr = snr(expected, &decoded.clip.samples);
                println!("{channels} ch, {from}..{to}: SNR {snr:.1} dB");
                worst = worst.min(snr);
            }
            // The first 20 ms too, where a decoder that had not settled would be off.
            if to - from > 960 {
                let first = 960 * per_channel;
                let snr = snr(&expected[..first], &decoded.clip.samples[..first]);
                println!("{channels} ch, {from}..{to}, first 20 ms: SNR {snr:.1} dB");
                worst = worst.min(snr);
            }
        }
        assert!(worst > 40.0, "{channels} ch: SNR {worst:.1} dB");
        assert!(sound.piece(5..5, 0).unwrap().is_none());
    }
}

#[test]
fn a_piece_cut_again_and_again_stays_exact() {
    let audio = sound(ms(4_000), NarrationBase::Note, ReplayOptions::default(), 0);
    let whole = decode_narration(&audio).unwrap().clip.samples;
    let (mut piece, mut from) = (audio, 0u64);
    for step in [1_000, 7, 30_000, 959, 961, 50_000] {
        let sound = Sound::new(parse(&piece).unwrap()).unwrap();
        piece = sound.piece(step..sound.length, 0).unwrap().unwrap();
        from += step;
        let decoded = decode_narration(&piece).unwrap().clip.samples;
        let snr = snr(&whole[from as usize..], &decoded);
        assert!(snr > 40.0, "from {from}: SNR {snr:.1} dB");
        // The pre-roll does not pile up: at most itself and a packet, whatever came before.
        let parsed = parse(&piece).unwrap();
        assert!(u64::from(parsed.head.pre_skip) < PRE_ROLL + 960);
    }
}

#[test]
fn in_note_time_the_sound_stays_in_step_with_the_strokes() {
    // The sound is note time 1000 to 21 000; the strokes before and after a cut at 9000.
    let source = note(vec![
        stroke(0, [0, 500]),
        stroke(0, [2_000, 3_000, 8_000]),
        stroke(0, [9_400, 9_900]),
        stroke(0, [15_000, 16_000]),
    ]);
    let audio = sound(
        ms(20_000),
        NarrationBase::Note,
        ReplayOptions::default(),
        1_000,
    );
    let split = split_of(&source, 9_000);
    assert_eq!(split.origin_ms, 9_400);
    for overlap in [0u64, 500, 2_000, 10_000] {
        let halves = split_narration(&audio, &source, 9_000, &split, ms(overlap)).unwrap();
        let kept = header(halves.kept.as_deref().unwrap());
        let moved = header(halves.extracted.as_deref().unwrap());

        // The first note: its strokes and its sound where they were, the sound ending later.
        assert_eq!(kept.base, NarrationBase::Note);
        assert_eq!(kept.start_ms, 1_000);
        assert_eq!(kept.duration, ms(8_000 + overlap));
        // The new note: from the cut less the overlap, never before the sound.
        let from = (9_000 - overlap as i64).max(1_000);
        assert_eq!(moved.base, NarrationBase::Note);
        assert_eq!(moved.start_ms, from - 9_400);
        assert_eq!(moved.duration, ms((21_000 - from) as u64));
        // Together the whole sound, twice what is around the cut.
        assert_eq!(
            kept.duration + moved.duration,
            ms(20_000 + (9_000 - from) as u64 + overlap)
        );

        // What was N ms into the sound is N ms into it still, less what went.
        for (old, new) in source.strokes[2..].iter().zip(&split.extracted.strokes) {
            for (before, after) in old.points.iter().zip(&new.points) {
                let into = i64::from(before.t) - 1_000;
                let into_piece = i64::from(after.t) - moved.start_ms;
                assert_eq!(into_piece, into - (from - 1_000), "overlap {overlap}");
            }
        }
    }
}

#[test]
fn the_sound_heard_at_a_stroke_is_the_same_after_the_split() {
    // The same check on the sound itself, not on the numbers.
    let source = note(vec![stroke(0, [1_300, 1_400]), stroke(0, [3_250, 3_300])]);
    let audio = sound(
        ms(5_000),
        NarrationBase::Note,
        ReplayOptions::default(),
        -200,
    );
    let split = split_of(&source, 2_000);
    let halves = split_narration(&audio, &source, 2_000, &split, ms(500)).unwrap();
    let whole = decode_narration(&audio).unwrap();
    // 40 ms of the sound from the instant `t` of the note it is in.
    let heard = |narration: &Narration, t: i64| -> Vec<i16> {
        let from = ((t - narration.start_ms) as u64 * PER_MS) as usize;
        narration.clip.samples[from..from + 40 * PER_MS as usize].to_vec()
    };
    let kept = decode_narration(halves.kept.as_deref().unwrap()).unwrap();
    assert!(snr(&heard(&whole, 1_300), &heard(&kept, 1_300)) > 40.0);
    let moved = decode_narration(halves.extracted.as_deref().unwrap()).unwrap();
    let at = i64::from(split.extracted.strokes[0].points[0].t);
    assert_eq!(at, 0);
    assert!(snr(&heard(&whole, 3_250), &heard(&moved, at)) > 40.0);
    // The two pieces overlap by what was asked, and hold the same sound there.
    let shared = heard(&kept, 1_600);
    assert!(snr(&shared, &heard(&moved, 1_600 - 3_250)) > 40.0);
}

/// Checks a split of `audio`, in replay time, against the timelines of the three notes: every
/// sample drawn is as far into its sound as it was, less what was cut away.
fn check_in_replay_time(source: &Note, audio: &[u8], at_ms: u32, overlap: Duration) {
    let split = split_of(source, at_ms);
    let whole = header(audio);
    let halves = split_narration(audio, source, at_ms, &split, overlap).unwrap();
    let before = Timeline::new(source, &whole.options).unwrap();
    let cut = millis(before.to_replay(f64::from(at_ms)));
    let context = format!("cut at {at_ms} ms (replay {cut:.3}), overlap {overlap:?}, {whole:?}");
    let into = |t: u32| millis(before.to_replay(f64::from(t))) - whole.start_ms as f64;

    let kept_length = halves.kept.as_deref().map_or(0.0, |kept| {
        let kept = header(kept);
        assert_eq!((kept.base, kept.options), (whole.base, whole.options));
        assert_eq!(kept.start_ms, whole.start_ms, "{context}");
        let after = Timeline::new(&split.kept, &kept.options).unwrap();
        for stroke in split.kept.strokes.iter().filter(|s| s.layer == 0) {
            for p in &stroke.points {
                let now = millis(after.to_replay(f64::from(p.t))) - kept.start_ms as f64;
                assert!(
                    (now - into(p.t)).abs() < 1e-3,
                    "{now} at {}: {context}",
                    p.t
                );
            }
        }
        millis(kept.duration)
    });
    let moved_length = halves.extracted.as_deref().map_or(0.0, |moved| {
        let moved = header(moved);
        assert_eq!((moved.base, moved.options), (whole.base, whole.options));
        let gone = millis(whole.duration) - millis(moved.duration);
        let after = Timeline::new(&split.extracted, &moved.options).unwrap();
        for stroke in split.extracted.strokes.iter().filter(|s| s.layer == 0) {
            for p in &stroke.points {
                let now = millis(after.to_replay(f64::from(p.t))) - moved.start_ms as f64;
                let then = into(p.t + split.origin_ms) - gone;
                // A sample (0.02 ms); half a millisecond when the whole sound moved, for its start
                // is told in milliseconds.
                let slack = if gone > 0.0 { 0.025 } else { 0.501 };
                assert!(
                    (now - then).abs() < slack,
                    "{now} for {then} at {}: {context}",
                    p.t
                );
            }
        }
        millis(moved.duration)
    });

    // Each side of the cut has the overlap (at most a millisecond more), within the sound.
    let (start, length) = (whole.start_ms as f64, millis(whole.duration));
    let kept_wanted = (cut + millis(overlap) - start).clamp(0.0, length);
    let moved_wanted = length - (cut - millis(overlap) - start).clamp(0.0, length);
    assert!(
        kept_length >= kept_wanted - 1e-3 && kept_length <= kept_wanted + 0.03,
        "{kept_length} for {kept_wanted}: {context}"
    );
    assert!(
        moved_length >= moved_wanted - 0.02 && moved_length <= moved_wanted + 1.03,
        "{moved_length} for {moved_wanted}: {context}"
    );
    // Nothing is lost.
    assert!(kept_length + moved_length >= length - 1e-6, "{context}");
}

#[test]
fn in_replay_time_the_cut_goes_through_the_speed_and_the_cut_pauses() {
    // Strokes at 1–2 s, 10–12 s, 30–31 s and 40–41 s, replayed twice as fast, the pauses cut to
    // half a second: replay instants 0.25, 1, 2.25 and 3 s.
    let source = note(
        [
            (1_000, 2_000),
            (10_000, 12_000),
            (30_000, 31_000),
            (40_000, 41_000),
        ]
        .into_iter()
        .map(|(from, to)| stroke(0, (from..=to).step_by(10)))
        .collect(),
    );
    let options = ReplayOptions {
        speed: 2.0,
        max_pause: Some(ms(500)),
    };
    let audio = sound(ms(6_000), NarrationBase::Replay, options, 0);
    // In the pause before the third stroke: the cut is where the pause was cut, replay 2.25 s.
    let split = split_of(&source, 20_000);
    let halves = split_narration(&audio, &source, 20_000, &split, ms(500)).unwrap();
    let kept = header(halves.kept.as_deref().unwrap());
    let moved = header(halves.extracted.as_deref().unwrap());
    assert_eq!((kept.start_ms, kept.duration), (0, ms(2_750)));
    // The new note's first stroke is at replay 0; the sound begins 0.5 s before it.
    assert_eq!((moved.start_ms, moved.duration), (-500, ms(6_000 - 1_750)));
    assert_eq!(moved.options, options);

    for at in [1_500, 2_100, 2_600, 9_000, 11_111, 20_000, 30_001, 40_500] {
        for overlap in [0, 500, 1_700, 10_000] {
            check_in_replay_time(&source, &audio, at, ms(overlap));
        }
    }
}

#[test]
fn random_notes_and_replays_stay_in_step() {
    let mut rng = Lcg(20_261_223);
    let second = Second::new();
    for round in 0..200 {
        let mut strokes = Vec::new();
        let mut t = rng.below(4_000) as u32;
        for _ in 0..3 + rng.below(12) {
            // One stroke in four is on the hidden layer: the replay does not show it.
            let layer = u32::from(rng.below(4) == 0);
            let samples = 1 + rng.below(80);
            let from = t;
            strokes.push(stroke(
                layer,
                (0..samples).map(|_| {
                    t += 1 + rng.below(20) as u32;
                    t
                }),
            ));
            // Often a pause, sometimes the next stroke begins during this one.
            t = match rng.below(4) {
                0 => from + (t - from) / 2,
                1 => t + rng.below(300) as u32,
                _ => t + rng.below(9_000) as u32,
            };
        }
        let source = note(strokes);
        let (first, last) = ardoise_core::ops::time_range(&source).unwrap();
        let options = ReplayOptions {
            speed: [0.25, 0.7, 1.0, 1.5, 3.0, 16.0][rng.below(6) as usize],
            max_pause: [None, Some(ms(500)), Some(ms(1_250))][rng.below(3) as usize],
        };
        let replay = Timeline::new(&source, &options).unwrap().duration();
        let start = rng.below(4_000) as i64 - 2_000;
        let length = ms(200 + rng.below(millis(replay).min(20_000.0) as u64 + 3_000));
        let audio = second.repeated(length, NarrationBase::Replay, options, start);
        for _ in 0..12 {
            let at = first + 1 + rng.below(u64::from(last - first)) as u32;
            let overlap = ms(rng.below(21) * 500);
            println!("round {round}: cut at {at}");
            check_in_replay_time(&source, &audio, at, overlap);
        }
    }
}

#[test]
fn a_cut_outside_the_sound_leaves_one_note_without_any() {
    let source = note(vec![stroke(0, [0, 1_000]), stroke(0, [90_000, 91_000])]);
    let whole = |start: i64| {
        sound(
            ms(3_000),
            NarrationBase::Note,
            ReplayOptions::default(),
            start,
        )
    };
    let split = split_of(&source, 50_000);

    // The sound ends at 13 s, long before the cut: all of it stays, byte for byte.
    let audio = whole(10_000);
    let halves = split_narration(&audio, &source, 50_000, &split, ms(2_000)).unwrap();
    assert!(matches!(&halves.kept, Some(Cow::Borrowed(kept)) if *kept == &audio[..]));
    assert_eq!(halves.extracted, None);

    // It begins at 60 s, long after: all of it goes, where the strokes are.
    let audio = whole(60_000);
    let halves = split_narration(&audio, &source, 50_000, &split, ms(2_000)).unwrap();
    assert_eq!(halves.kept, None);
    let moved = header(halves.extracted.as_deref().unwrap());
    assert_eq!((moved.start_ms, moved.duration), (-30_000, ms(3_000)));

    // Within the overlap of an end: the few words asked for, and the whole sound.
    let audio = whole(48_000);
    let halves = split_narration(&audio, &source, 50_000, &split, ms(2_000)).unwrap();
    assert!(matches!(halves.kept, Some(Cow::Borrowed(_))));
    let moved = header(halves.extracted.as_deref().unwrap());
    assert_eq!((moved.start_ms, moved.duration), (-42_000, ms(3_000)));
    let audio = whole(46_500);
    let halves = split_narration(&audio, &source, 50_000, &split, ms(2_000)).unwrap();
    assert!(matches!(halves.kept, Some(Cow::Borrowed(_))));
    let moved = header(halves.extracted.as_deref().unwrap());
    assert_eq!((moved.start_ms, moved.duration), (-42_000, ms(1_500)));
    // Exactly at an end, without any overlap: no empty sound.
    for (start, stays) in [(47_000, true), (50_000, false)] {
        let audio = whole(start);
        let halves = split_narration(&audio, &source, 50_000, &split, Duration::ZERO).unwrap();
        assert_eq!(halves.kept.is_some(), stays, "from {start}");
        assert_eq!(halves.extracted.is_some(), !stays, "from {start}");
    }

    // An empty narration has nothing to share: it stays.
    let empty = encode_narration(&Narration {
        clip: AudioClip {
            channels: 1,
            samples: vec![],
        },
        base: NarrationBase::Note,
        options: ReplayOptions::default(),
        start_ms: 50_000,
    })
    .unwrap();
    let halves = split_narration(&empty, &source, 50_000, &split, ms(2_000)).unwrap();
    assert!(matches!(halves.kept, Some(Cow::Borrowed(_))));
    assert_eq!(halves.extracted, None);
}

#[test]
fn a_narration_over_hidden_ink_only_is_cut_at_the_end_of_the_replay() {
    // Everything after the cut is on the hidden layer: the replay ends at 2 s and the talk goes on.
    let source = note(vec![stroke(0, [0, 2_000]), stroke(1, [5_000, 6_000])]);
    let audio = sound(
        ms(10_000),
        NarrationBase::Replay,
        ReplayOptions::default(),
        0,
    );
    let split = split_of(&source, 4_000);
    let halves = split_narration(&audio, &source, 4_000, &split, ms(1_000)).unwrap();
    assert_eq!(header(halves.kept.as_deref().unwrap()).duration, ms(3_000));
    let moved = header(halves.extracted.as_deref().unwrap());
    assert_eq!((moved.start_ms, moved.duration), (-1_000, ms(9_000)));
}

#[test]
fn hours_of_sound_are_cut_in_a_moment() {
    // 3 h 50 min.
    let audio = Second::new().repeated(
        ms(13_800_000),
        NarrationBase::Note,
        ReplayOptions::default(),
        0,
    );
    let source = note(vec![
        stroke(0, [0, 1_000]),
        stroke(0, [7_200_000, 7_300_000]),
    ]);
    let split = split_of(&source, 7_000_000);
    let started = Instant::now();
    let halves = split_narration(&audio, &source, 7_000_000, &split, ms(2_000)).unwrap();
    // Half a second in a debug build; decoding these hours of sound would take minutes.
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(30), "cut in {elapsed:?}");
    assert_eq!(
        header(halves.kept.as_deref().unwrap()).duration,
        ms(7_002_000)
    );
    let moved = header(halves.extracted.as_deref().unwrap());
    assert_eq!(moved.start_ms, 6_998_000 - 7_200_000);
}

#[test]
fn damaged_sound_is_refused_and_never_panics() {
    let source = note(vec![stroke(0, [0, 200]), stroke(0, [500, 600])]);
    let split = split_of(&source, 400);
    let audio = sound(ms(800), NarrationBase::Replay, ReplayOptions::default(), 0);
    let cut = |bytes: &[u8]| split_narration(bytes, &source, 400, &split, ms(100)).map(|_| ());
    cut(&audio).unwrap();
    for bytes in [&b""[..], b"RIFF", &audio[..audio.len() - 1]] {
        assert!(matches!(cut(bytes), Err(MediaError::InvalidFile(_))));
    }
    // Any byte changed, the page checksums made right again: an error or two sounds, no panic.
    let mut rng = Lcg(7);
    for _ in 0..2_000 {
        let mut bytes = audio.clone();
        for _ in 0..1 + rng.below(3) {
            let at = rng.below(bytes.len() as u64) as usize;
            bytes[at] ^= 1 << rng.below(8);
        }
        if crate::ogg::tests::fix_all_crcs(&mut bytes) {
            let _ = cut(&bytes);
        }
    }
    // A start at the ends of what the file can say.
    for start in [i64::MIN, i64::MAX] {
        for base in [NarrationBase::Note, NarrationBase::Replay] {
            cut(&sound(ms(100), base, ReplayOptions::default(), start)).unwrap();
        }
    }
}
