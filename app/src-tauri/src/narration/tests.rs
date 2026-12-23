//! Tests of the narration commands: shapes, the page log and the live split, replay
//! recordings with a stand-in microphone (saving, pending narrations, backup copies).

use std::cell::{Cell, RefCell};
use std::fs;
use std::sync::atomic::AtomicUsize;

use ardoise_media::decode_narration;
use ardoise_media::microphone::simulated_narration;
use serde_json::json;

use super::*;
use crate::library::path_text;
use crate::library::tests::{context, library, write_sample};
use crate::live::HubConfig;

fn tone(frames: usize, channels: u16) -> AudioClip {
    AudioClip {
        channels,
        samples: (0..frames * usize::from(channels))
            .map(|i| i16::try_from(i % 30_000).unwrap() + 1)
            .collect(),
    }
}

fn change(at_ms: u64, page: usize) -> PageChange {
    PageChange {
        at: Duration::from_millis(at_ms),
        page,
    }
}

/// `narration_stop(true, …)`.
fn keep() -> StopRequest {
    StopRequest {
        save: true,
        ..StopRequest::default()
    }
}

/// `narration_stop(false, …)`.
fn discard() -> StopRequest {
    StopRequest::default()
}

/// Encodes `narration` and writes it into the note at `path`.
fn save_replay_narration(
    library: &Library,
    path: &Path,
    narration: &Narration,
    expected: Option<&FileStamp>,
) -> CommandResult<FileStamp> {
    save_replay_audio(
        library,
        path,
        &encode_narration(narration).unwrap(),
        expected,
    )
}

/// A microphone that has already received its whole clip.
struct Fake {
    clip: AudioClip,
}

impl Source for Fake {
    fn device_name(&self) -> &str {
        "Fake microphone"
    }

    fn level(&self) -> Level {
        Level::default()
    }

    fn elapsed(&self) -> Duration {
        self.clip.duration()
    }

    fn status(&self) -> CaptureStatus {
        CaptureStatus::Receiving
    }

    fn recorded(&self, from: usize, max: usize) -> Vec<i16> {
        let samples = self.clip.samples.iter().skip(from).take(max);
        samples.copied().collect()
    }

    fn stop(self: Box<Self>) -> Result<AudioClip, MediaError> {
        Ok(self.clip)
    }
}

/// A runtime whose recordings get `clips` in turn (monitors get nothing), its backup copies in
/// `backup`.
fn fake_runtime(clips: Vec<AudioClip>, backup: &Path) -> NarrationRuntime {
    let next = AtomicUsize::new(0);
    NarrationRuntime::new(
        Box::new(move |_, record| {
            let clip = if record {
                let n = next.fetch_add(1, Ordering::Relaxed);
                clips[n % clips.len()].clone()
            } else {
                AudioClip::default()
            };
            Ok(Box::new(Fake { clip }) as Box<dyn Source>)
        }),
        backup.to_path_buf(),
    )
}

/// Starts recording a replay of the note at `path` (speed 2, from instant 250 ms).
fn start_replay(runtime: &NarrationRuntime, library: &Library, path: &Path, hub: &LiveHub) {
    let target = NarrationTarget::Replay {
        path: path_text(path),
        speed: 2.0,
        max_pause_ms: None,
        start_ms: 250.0,
    };
    start_in(
        runtime,
        None,
        target,
        || Ok(library.clone()),
        hub,
        Arc::new(|| None),
    )
    .unwrap();
}

/// A microphone that Windows keeps silent (the privacy setting): its recording is refused.
struct Blocked;

impl Source for Blocked {
    fn device_name(&self) -> &str {
        "Blocked microphone"
    }

    fn level(&self) -> Level {
        Level::default()
    }

    fn elapsed(&self) -> Duration {
        Duration::from_secs(2)
    }

    fn status(&self) -> CaptureStatus {
        CaptureStatus::Silent
    }

    fn recorded(&self, from: usize, max: usize) -> Vec<i16> {
        vec![0; (2 * 48_000usize).saturating_sub(from).min(max)]
    }

    fn stop(self: Box<Self>) -> Result<AudioClip, MediaError> {
        Err(MediaError::MicrophoneSilent)
    }
}

/// Starts recording while writing in the note at `path`.
fn start_writing(runtime: &NarrationRuntime, library: &Library, path: &Path, hub: &LiveHub) {
    let target = NarrationTarget::Writing {
        path: path_text(path),
    };
    start_in(
        runtime,
        None,
        target,
        || Ok(library.clone()),
        hub,
        Arc::new(|| None),
    )
    .unwrap();
}

/// `narration_stop(true, null, null, noteZeroWallMs)`: the editor's stop of a writing recording.
fn keep_on_clock(note_zero_wall_ms: f64) -> StopRequest {
    StopRequest {
        replay_started_at_ms: Some(note_zero_wall_ms),
        ..keep()
    }
}

/// The latest instant at which the first sample of a stand-in recording of 1 s, stopped just
/// now, can be placed on a clock at instant 0 at `clock_ms` (Unix ms): the watcher's first look,
/// when the stand-in had already received its second, came before now, however busy the PC.
fn latest_first_sample(clock_ms: f64) -> i64 {
    (wall_now_ms() - 1_000.0 - clock_ms).ceil() as i64 + 1
}

/// The names in `dir` but those of the labels (`kept`), sorted (none when it does not exist).
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| !name.ends_with(".json"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn shapes_are_those_of_video_ts() {
    let replay: NarrationTarget = serde_json::from_value(json!({
        "kind": "replay", "path": "C:\\N\\a.ardoise", "speed": 2,
        "maxPauseMs": 500, "startMs": -120.5
    }))
    .unwrap();
    assert_eq!(
        replay,
        NarrationTarget::Replay {
            path: "C:\\N\\a.ardoise".into(),
            speed: 2.0,
            max_pause_ms: Some(500.0),
            start_ms: -120.5,
        }
    );
    let untrimmed: NarrationTarget = serde_json::from_value(json!({
        "kind": "replay", "path": "a", "speed": 1, "maxPauseMs": null, "startMs": 0
    }))
    .unwrap();
    assert!(matches!(
        untrimmed,
        NarrationTarget::Replay {
            max_pause_ms: None,
            ..
        }
    ));
    let live: NarrationTarget = serde_json::from_value(json!({ "kind": "live" })).unwrap();
    assert_eq!(live, NarrationTarget::Live);
    let writing: NarrationTarget =
        serde_json::from_value(json!({ "kind": "writing", "path": "a.ardoise" })).unwrap();
    assert_eq!(
        writing,
        NarrationTarget::Writing {
            path: "a.ardoise".into()
        }
    );

    assert_eq!(
        serde_json::to_value(NarrationStatus::idle()).unwrap(),
        json!({ "state": "idle", "capture": null, "level": { "peak": 0.0, "rms": 0.0 },
                "elapsedMs": 0, "device": null, "failure": null, "pending": false, "saving": false })
    );
    let recording = NarrationStatus {
        state: NarrationState::Recording,
        capture: Some(CaptureState::NoData),
        level: LevelState {
            peak: 0.5,
            rms: 0.25,
        },
        elapsed_ms: 1500,
        device: Some("Micro".into()),
        failure: None,
        pending: true,
        saving: true,
        pending_from: Some("Essai".into()),
    };
    let value = serde_json::to_value(recording).unwrap();
    assert_eq!(value["state"], "recording");
    assert_eq!(value["capture"], "noData");
    assert_eq!(value["level"], json!({ "peak": 0.5, "rms": 0.25 }));
    assert_eq!(value["elapsedMs"], 1500);
    assert_eq!(value["pending"], true);
    assert_eq!(value["pendingFrom"], "Essai");
    assert_eq!(
        serde_json::to_value(NarrationState::Monitoring).unwrap(),
        "monitoring"
    );

    let saved = NarrationSaved {
        stamp: None,
        duration_ms: 3000,
        pages: 2,
        staged: None,
        kept: None,
        kept_ms: None,
        left_out_ms: None,
    };
    assert_eq!(
        serde_json::to_value(saved).unwrap(),
        json!({ "stamp": null, "durationMs": 3000, "pages": 2 })
    );
    let staged = NarrationSaved {
        stamp: None,
        duration_ms: 3000,
        pages: 1,
        staged: Some("abc".into()),
        kept: None,
        kept_ms: None,
        left_out_ms: None,
    };
    assert_eq!(
        serde_json::to_value(staged).unwrap()["staged"],
        json!("abc")
    );
    let info = NarrationInfo::of(&NarrationHeader {
        channels: 1,
        base: NarrationBase::Replay,
        options: ReplayOptions {
            speed: 2.0,
            max_pause: Some(Duration::from_millis(500)),
        },
        start_ms: -40,
        duration: Duration::from_millis(1000),
    });
    assert_eq!(
        serde_json::to_value(info).unwrap(),
        json!({ "durationMs": 1000, "base": "replay", "speed": 2.0, "maxPauseMs": 500,
                "startMs": -40 })
    );
    let note = NarrationInfo::of(&NarrationHeader {
        channels: 2,
        base: NarrationBase::Note,
        options: ReplayOptions::default(),
        start_ms: 7,
        duration: Duration::from_millis(100),
    });
    assert_eq!(note.base, BaseName::Note);
    assert_eq!(
        serde_json::to_value(note).unwrap()["maxPauseMs"],
        json!(null)
    );
    let microphone = Microphone {
        id: "wasapi:1".into(),
        name: "Micro".into(),
        is_default: true,
    };
    assert_eq!(
        serde_json::to_value(microphone).unwrap(),
        json!({ "id": "wasapi:1", "name": "Micro", "isDefault": true })
    );
}

#[test]
fn capture_statuses_and_levels_map_to_the_interface() {
    assert_eq!(
        capture_state(&CaptureStatus::Waiting),
        (CaptureState::Waiting, None)
    );
    assert_eq!(
        capture_state(&CaptureStatus::NoData),
        (CaptureState::NoData, None)
    );
    assert_eq!(
        capture_state(&CaptureStatus::Receiving),
        (CaptureState::Receiving, None)
    );
    assert_eq!(
        capture_state(&CaptureStatus::Silent),
        (CaptureState::Silent, None)
    );
    assert_eq!(
        capture_state(&CaptureStatus::Failed("unplugged".into())),
        (CaptureState::Failed, Some("unplugged".into()))
    );
    assert_eq!(
        capture_state(&CaptureStatus::Full),
        (CaptureState::Full, None)
    );
    for (state, text) in [
        (CaptureState::Waiting, "waiting"),
        (CaptureState::NoData, "noData"),
        (CaptureState::Receiving, "receiving"),
        (CaptureState::Silent, "silent"),
        (CaptureState::Failed, "failed"),
        (CaptureState::Full, "full"),
    ] {
        assert_eq!(serde_json::to_value(state).unwrap(), text);
    }
    assert_eq!(
        level_state(Level {
            peak: 1.5,
            rms: f32::NAN
        }),
        LevelState {
            peak: 1.0,
            rms: 0.0
        }
    );
    assert_eq!(
        level_state(Level {
            peak: 0.3,
            rms: 0.1
        }),
        LevelState {
            peak: 0.3,
            rms: 0.1
        }
    );
}

#[test]
fn microphone_errors_get_the_interface_codes() {
    let code = |error, no_device| start_error(error, no_device).code();
    assert_eq!(
        code(MediaError::MicrophoneNotFound("Micro USB".into()), false),
        MICROPHONE_NOT_FOUND
    );
    assert_eq!(code(MediaError::MicrophoneSilent, false), MICROPHONE_SILENT);
    let failed = || MediaError::Microphone {
        step: "opening the microphone",
        message: "this PC has no microphone".into(),
    };
    assert_eq!(code(failed(), false), MICROPHONE_FAILED);
    assert_eq!(code(failed(), true), NO_MICROPHONE);
    // An unknown device is not "no microphone at all".
    assert_eq!(
        code(MediaError::MicrophoneNotFound("x".into()), true),
        MICROPHONE_NOT_FOUND
    );
    assert_eq!(
        narration_error(MediaError::Encoding {
            codec: "Opus",
            message: "x".into()
        })
        .code(),
        MICROPHONE_FAILED
    );
    assert_eq!(
        narration_error(MediaError::MicrophoneSilent).code(),
        MICROPHONE_SILENT
    );
}

#[test]
fn replay_targets_are_checked() {
    assert_eq!(
        target_options(2.0, Some(500.0)).unwrap(),
        ReplayOptions {
            speed: 2.0,
            max_pause: Some(Duration::from_millis(500))
        }
    );
    assert_eq!(
        target_options(0.25, None).unwrap(),
        ReplayOptions {
            speed: 0.25,
            max_pause: None
        }
    );
    for (speed, pause) in [
        (0.2, None),
        (16.5, None),
        (f64::NAN, None),
        (1.0, Some(-1.0)),
        (1.0, Some(f64::INFINITY)),
    ] {
        assert_eq!(
            target_options(speed, pause).unwrap_err().code(),
            INVALID_VIDEO_SETTINGS,
            "{speed} {pause:?}"
        );
    }
    assert_eq!(target_start(-120.4).unwrap(), -120);
    assert!(target_start(f64::NAN).is_err());

    let (dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let path = saved.path.to_string_lossy().into_owned();
    let target = replay_target(library.clone(), &path, 1.0, None, 250.0).unwrap();
    assert_eq!(target.start_ms, 250);
    let missing = dir.path().join("2026-10-24 Absente.ardoise");
    let error =
        replay_target(library.clone(), &missing.to_string_lossy(), 1.0, None, 0.0).unwrap_err();
    assert_eq!(error.code(), "noteNotFound");
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("2026-10-24 X.ardoise");
    fs::write(&outside, "x").unwrap();
    let error = replay_target(library, &outside.to_string_lossy(), 1.0, None, 0.0).unwrap_err();
    assert_eq!(error.code(), "notInLibrary");
}

#[test]
fn the_page_log_keeps_the_changes_and_the_earliest_clock() {
    let mut log = PageLog::new(2);
    // No audio yet: no clock, but a page change counts from the start.
    log.observe(1_000.0, Duration::ZERO, Some(2));
    assert_eq!(log.anchor_ms, None);
    assert_eq!(log.wall_start_ms(990.0), 990.0);
    log.observe(1_010.0, Duration::ZERO, Some(3));
    assert_eq!(log.changes, [change(0, 3)]);
    // Audio arrives late (delivery delay): the smallest difference wins.
    log.observe(1_100.0, Duration::from_millis(60), Some(3));
    log.observe(1_150.0, Duration::from_millis(130), Some(3));
    log.observe(1_200.0, Duration::from_millis(150), None);
    assert_eq!(log.anchor_ms, Some(1_020.0));
    assert_eq!(log.wall_start_ms(0.0), 1_020.0);
    log.observe(1_250.0, Duration::from_millis(200), Some(4));
    log.observe(1_300.0, Duration::from_millis(250), Some(4));
    log.observe(1_310.0, Duration::from_millis(260), Some(5));
    // Changes before new audio: the last one counts, and back to page 4 is no change.
    log.observe(1_320.0, Duration::from_millis(260), Some(6));
    assert_eq!(log.changes, [change(0, 3), change(200, 4), change(260, 6)]);
    log.observe(1_330.0, Duration::from_millis(260), Some(4));
    log.observe(1_400.0, Duration::from_millis(330), Some(3));
    assert_eq!(log.changes, [change(0, 3), change(200, 4), change(330, 3)]);
    assert_eq!(log.anchor_ms, Some(1_020.0));
}

#[test]
fn a_live_recording_is_cut_per_page_in_note_time() {
    // 3 s of mono audio; pages 0, 1, 0 again, then 2 (no stroke) and 3.
    let clip = tone(3 * 48_000, 1);
    let changes = [
        change(0, 0),
        change(1000, 1),
        change(1500, 0),
        change(2000, 2),
        change(2500, 3),
    ];
    let wall_start = 1_792_843_200_000.0;
    let origins = [
        Some(1_792_843_200_400),
        Some(1_792_843_190_000),
        None,
        Some(1_792_843_203_000),
    ];
    let LivePieces { pieces, left_out } =
        split_live_recording(clip.clone(), &changes, wall_start, &origins);
    assert_eq!(left_out, Duration::from_millis(500), "page 2");
    let summary: Vec<(usize, i64, usize)> = pieces
        .iter()
        .map(|(page, n)| (*page, n.start_ms, n.clip.samples.len()))
        .collect();
    assert_eq!(
        summary,
        [
            // Begins 400 ms before the first stroke of page 0.
            (0, -400, 48_000),
            (1, 11_000, 24_000),
            (0, 1_100, 24_000),
            // Page 2 has no stroke: nothing. Page 3's first stroke comes after the end.
            (3, -500, 24_000),
        ]
    );
    for (_, narration) in &pieces {
        assert_eq!(narration.base, NarrationBase::Note);
        assert_eq!(narration.options, ReplayOptions::default());
        assert_eq!(narration.clip.channels, 1);
    }
    // The pieces put back together are the clip, minus what went to page 2.
    let kept: Vec<i16> = pieces
        .iter()
        .flat_map(|(_, n)| n.clip.samples.clone())
        .collect();
    let mut expected = clip.samples[..96_000].to_vec();
    expected.extend_from_slice(&clip.samples[120_000..]);
    assert_eq!(kept, expected);
}

#[test]
fn cuts_fall_on_whole_frames_and_out_of_range_changes_are_ignored() {
    // Stereo: a cut never separates the two channels of a frame.
    let clip = tone(4_800, 2);
    let changes = [change(0, 0), change(33, 1), change(500, 0)];
    let LivePieces { pieces, left_out } =
        split_live_recording(clip.clone(), &changes, 1_000.0, &[Some(1_000), Some(900)]);
    assert_eq!(left_out, Duration::ZERO);
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces[0].1.clip.samples.len(), 2 * 1_584);
    assert_eq!(pieces[1].1.clip.samples.len(), 2 * (4_800 - 1_584));
    assert_eq!(pieces[1].1.start_ms, 133);
    assert_eq!(pieces[0].1.clip.channels, 2);
    // A page the hub does not know, an empty clip.
    let none = split_live_recording(clip, &[change(0, 7)], 0.0, &[Some(0)]);
    assert!(none.pieces.is_empty());
    assert_eq!(none.left_out, Duration::from_millis(100));
    let none = split_live_recording(AudioClip::default(), &[change(0, 0)], 0.0, &[Some(0)]);
    assert!(none.pieces.is_empty());
    assert_eq!(none.left_out, Duration::ZERO);
}

#[test]
fn the_watcher_follows_the_pages_of_its_session() {
    let stop = AtomicBool::new(false);
    let tick = Cell::new(0u64);
    // Ticks of 50 ms of audio; the page changes at ticks 3 and 6, another session at 8.
    let position = || {
        let t = tick.get();
        let (session, page) = match t {
            0..=2 => (7, 0),
            3..=5 => (7, 1),
            6..=7 => (7, 2),
            _ => (8, 0),
        };
        Some(PagePosition {
            session,
            page,
            running: true,
        })
    };
    let audio = || Duration::from_millis(50 * tick.get());
    let seen = RefCell::new(0);
    let wall = || {
        let t = tick.get();
        *seen.borrow_mut() += 1;
        if t == 9 {
            stop.store(true, Ordering::Release);
        }
        tick.set(t + 1);
        5_000.0 + 50.0 * t as f64 + 3.0
    };
    let log = watch_pages(&stop, Duration::ZERO, 7, 0, &audio, &position, &wall);
    assert_eq!(log.changes, [change(0, 0), change(150, 1), change(300, 2)]);
    assert_eq!(log.anchor_ms, Some(5_003.0));
    assert_eq!(*seen.borrow(), 11, "one last look after the stop");
}

#[test]
fn nothing_to_stop_and_nothing_running() {
    let runtime = NarrationRuntime::default();
    let hub = LiveHub::new(HubConfig::default());
    assert_eq!(runtime.status(), NarrationStatus::idle());
    assert!(!runtime.is_recording_live());
    assert_eq!(stop_in(&runtime, &discard(), &hub).unwrap(), None);
    assert_eq!(
        stop_in(&runtime, &keep(), &hub).unwrap_err().code(),
        NO_RECORDING
    );
    assert!(finish_live(&runtime, &hub).is_none());
    // A live recording needs live mode (checked before the microphone is opened).
    let error = start_in(
        &runtime,
        None,
        NarrationTarget::Live,
        || Err(CommandError::new("noLibrary", "unused")),
        &hub,
        Arc::new(|| None),
    )
    .unwrap_err();
    assert_eq!(error.code(), "liveNotRunning");
    // A replay recording needs a library and a valid target.
    let error = start_in(
        &runtime,
        None,
        NarrationTarget::Replay {
            path: "a.ardoise".into(),
            speed: 1.0,
            max_pause_ms: None,
            start_ms: 0.0,
        },
        || Err(CommandError::new("noLibrary", "none")),
        &hub,
        Arc::new(|| None),
    )
    .unwrap_err();
    assert_eq!(error.code(), "noLibrary");
    assert_eq!(runtime.status(), NarrationStatus::idle());
}

#[test]
fn a_stale_stamp_is_a_conflict_and_writes_nothing() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    // The note changes on disk after the editor opened it.
    let mut file = library.read(&saved.path).unwrap().file;
    file.note.title = "Changée ailleurs".into();
    let newer = library.save(&saved.path, &file, &saved.stamp).unwrap();
    let before = fs::read(&saved.path).unwrap();
    let narration = Narration {
        clip: tone(4_800, 1),
        base: NarrationBase::Replay,
        options: ReplayOptions::default(),
        start_ms: 0,
    };
    let error =
        save_replay_narration(&library, &saved.path, &narration, Some(&saved.stamp)).unwrap_err();
    assert_eq!(error.code(), "noteConflict");
    let error = delete_narration_in(&library, &saved.path, &saved.stamp).unwrap_err();
    assert_eq!(error.code(), "noteConflict");
    assert_eq!(fs::read(&saved.path).unwrap(), before);
    assert_eq!(FileStamp::of(&saved.path).unwrap(), newer);

    // Without narration, deleting it changes nothing.
    assert_eq!(
        delete_narration_in(&library, &saved.path, &newer).unwrap(),
        newer
    );
    assert_eq!(read_narration(&library, &saved.path).unwrap(), None);
    // A damaged member is reported as such.
    file.audio = Some(b"OggS but not really".to_vec());
    let damaged = library.save(&saved.path, &file, &newer).unwrap();
    assert_eq!(
        read_narration(&library, &saved.path).unwrap_err().code(),
        "noteDamaged"
    );
    // Deleting it works without decoding it.
    let stamp = delete_narration_in(&library, &saved.path, &damaged).unwrap();
    let after = library.read(&saved.path).unwrap();
    assert_eq!(after.stamp, stamp);
    assert_eq!(after.file.audio, None);
    assert_eq!(after.file.note.title, "Changée ailleurs");
    assert_eq!(after.file.note.strokes, file.note.strokes);
}

#[test]
fn the_microphone_is_remembered_per_machine() {
    let settings = tempfile::tempdir().unwrap();
    let context = context(settings.path());
    let state = set_microphone_in(&context, Some("wasapi:{abc}".into())).unwrap();
    assert_eq!(state.microphone(), Some("wasapi:{abc}"));
    let state = set_microphone_in(&context, Some("  ".into())).unwrap();
    assert_eq!(state.microphone(), None);
    let state = set_microphone_in(&context, None).unwrap();
    assert_eq!(state.microphone(), None);
}

// --- With the media pipeline (narration.rs of ardoise-media: Opus encoding) ---

#[test]
fn a_replay_narration_is_saved_into_its_note_and_read_back() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let before = library.read(&saved.path).unwrap().file;
    let narration = Narration {
        clip: simulated_narration(Duration::from_secs(2), 1),
        base: NarrationBase::Replay,
        options: ReplayOptions {
            speed: 2.0,
            max_pause: Some(Duration::from_millis(500)),
        },
        start_ms: 300,
    };
    let stamp =
        save_replay_narration(&library, &saved.path, &narration, Some(&saved.stamp)).unwrap();
    let after = library.read(&saved.path).unwrap();
    assert_eq!(after.stamp, stamp);
    assert_eq!(after.file.note.strokes, before.note.strokes);
    assert_eq!(after.file.thumbnail, before.thumbnail);
    let info = narration_info_in(&library, &saved.path).unwrap().unwrap();
    assert_eq!(info.base, BaseName::Replay);
    assert_eq!(
        (info.speed, info.max_pause_ms, info.start_ms),
        (2.0, Some(500), 300)
    );
    assert!((1990..=2010).contains(&info.duration_ms), "{info:?}");
    // The interface gets the stream as stored (the WebView plays Ogg Opus), never a WAV file.
    let opus = narration_opus(&library, &saved.path).unwrap();
    assert_eq!(&opus[..4], b"OggS");
    assert_eq!(Some(&opus), after.file.audio.as_ref());
    // The header says what decoding gives.
    let decoded = read_narration(&library, &saved.path).unwrap().unwrap();
    assert_eq!(info.duration_ms, duration_ms(decoded.duration()));

    // Recording again replaces it; deleting it removes it.
    let shorter = Narration {
        clip: simulated_narration(Duration::from_secs(1), 1),
        ..narration
    };
    let stamp = save_replay_narration(&library, &saved.path, &shorter, Some(&stamp)).unwrap();
    let info = narration_info_in(&library, &saved.path).unwrap().unwrap();
    assert!(info.duration_ms < 1100, "{info:?}");
    let stamp = delete_narration_in(&library, &saved.path, &stamp).unwrap();
    assert_eq!(read_narration(&library, &saved.path).unwrap(), None);
    assert_eq!(narration_info_in(&library, &saved.path).unwrap(), None);
    assert_eq!(
        narration_opus(&library, &saved.path).unwrap_err().code(),
        NO_NARRATION
    );

    // A damaged member: the editor's line says so, without decoding anything.
    let mut file = library.read(&saved.path).unwrap().file;
    file.audio = Some(b"OggS but not really".to_vec());
    library.save(&saved.path, &file, &stamp).unwrap();
    assert_eq!(
        narration_info_in(&library, &saved.path).unwrap_err().code(),
        "noteDamaged"
    );
    assert_eq!(
        narration_opus(&library, &saved.path).unwrap_err().code(),
        "noteDamaged"
    );
}

#[test]
fn the_first_sample_is_placed_on_the_replay_by_the_wall_clock() {
    // First sample 5.25 s after the replay was at instant 0.
    assert_eq!(
        replay_start_ms(1_792_843_205_250.0, 1_792_843_200_000.0),
        5_250
    );
    // The recording began before the replay: a negative instant.
    assert_eq!(
        replay_start_ms(1_792_843_199_000.0, 1_792_843_200_000.0),
        -1_000
    );
    // Rounded to the nearest millisecond.
    assert_eq!(
        replay_start_ms(1_792_843_200_012.6, 1_792_843_200_000.0),
        13
    );
    assert_eq!(
        replay_start_ms(1_792_843_200_012.4, 1_792_843_200_000.0),
        12
    );
    assert_eq!(replay_start_ms(1_000.5, 0.0), 1_001);
    // The interface's clock is checked.
    assert_eq!(
        replay_clock(1_792_843_200_000.0).unwrap(),
        1_792_843_200_000.0
    );
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e16] {
        assert_eq!(
            replay_clock(bad).unwrap_err().code(),
            INVALID_VIDEO_SETTINGS,
            "{bad}"
        );
    }
}

#[test]
fn a_replay_recording_is_placed_by_the_replay_clock() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(48_000, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());

    // Without the replay's clock: the target's instant.
    start_replay(&runtime, &library, &saved.path, &hub);
    assert_eq!(runtime.status().state, NarrationState::Recording);
    let request = StopRequest {
        stamp: Some(saved.stamp),
        ..keep()
    };
    let result = stop_in(&runtime, &request, &hub).unwrap().unwrap();
    assert_eq!((result.duration_ms, result.pages), (1000, 1));
    let info = narration_info_in(&library, &saved.path).unwrap().unwrap();
    assert_eq!(
        (info.base, info.speed, info.start_ms, info.duration_ms),
        (BaseName::Replay, 2.0, 250, 1000)
    );

    // With it: the wall clock of the first sample (the stand-in had received its second of
    // sound at the watcher's first look) less the wall clock of the replay's instant 0.
    let replay_started_at = wall_now_ms() - 5_000.0;
    start_replay(&runtime, &library, &saved.path, &hub);
    let request = StopRequest {
        stamp: result.stamp,
        replay_started_at_ms: Some(replay_started_at),
        ..keep()
    };
    stop_in(&runtime, &request, &hub).unwrap().unwrap();
    let latest = latest_first_sample(replay_started_at);
    let info = narration_info_in(&library, &saved.path).unwrap().unwrap();
    assert!(
        (3_990..=latest).contains(&info.start_ms),
        "{info:?}, at most {latest}"
    );
    assert_eq!(info.speed, 2.0);
    assert!(!runtime.has_pending());
    assert!(names(backup.path()).is_empty());

    // A bad clock is refused before anything stops.
    start_replay(&runtime, &library, &saved.path, &hub);
    let request = StopRequest {
        replay_started_at_ms: Some(f64::NAN),
        ..keep()
    };
    assert_eq!(
        stop_in(&runtime, &request, &hub).unwrap_err().code(),
        INVALID_VIDEO_SETTINGS
    );
    assert_eq!(runtime.status().state, NarrationState::Recording);
    // Discarding ignores it.
    let request = StopRequest {
        replay_started_at_ms: Some(f64::NAN),
        ..discard()
    };
    assert_eq!(stop_in(&runtime, &request, &hub).unwrap(), None);
    assert_eq!(runtime.status(), NarrationStatus::idle());
}

#[test]
fn a_replay_recording_goes_to_the_path_given_at_stop() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());

    // The editor renamed the note while recording.
    start_replay(&runtime, &library, &saved.path, &hub);
    let renamed = saved.path.with_file_name("2026-10-24 Renommée.ardoise");
    fs::rename(&saved.path, &renamed).unwrap();
    let request = StopRequest {
        stamp: Some(saved.stamp),
        path: Some(path_text(&renamed)),
        ..keep()
    };
    let result = stop_in(&runtime, &request, &hub).unwrap().unwrap();
    let after = library.read(&renamed).unwrap();
    assert_eq!(result.stamp, Some(after.stamp));
    assert!(after.file.audio.is_some());
    assert!(!saved.path.exists());

    // A path outside the library: refused, and the recording is kept.
    start_replay(&runtime, &library, &renamed, &hub);
    let elsewhere = tempfile::tempdir().unwrap();
    let request = StopRequest {
        path: Some(path_text(&elsewhere.path().join("2026-10-24 X.ardoise"))),
        ..keep()
    };
    assert_eq!(
        stop_in(&runtime, &request, &hub).unwrap_err().code(),
        "notInLibrary"
    );
    assert!(runtime.has_pending());
    // Its copy is named after the note it was recorded for.
    let copies = names(backup.path());
    assert_eq!(copies.len(), 1);
    assert!(copies[0].starts_with("2026-10-24 Renommée 2"), "{copies:?}");
}

#[test]
fn a_replay_narration_that_cannot_be_saved_is_kept() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(24_000, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());

    // The note changes on disk while recording: the editor's stamp is stale.
    start_replay(&runtime, &library, &saved.path, &hub);
    let mut file = library.read(&saved.path).unwrap().file;
    file.note.title = "Changée ailleurs".into();
    let newer = library.save(&saved.path, &file, &saved.stamp).unwrap();
    let before = fs::read(&saved.path).unwrap();
    let request = StopRequest {
        stamp: Some(saved.stamp),
        ..keep()
    };
    assert_eq!(
        stop_in(&runtime, &request, &hub).unwrap_err().code(),
        "noteConflict"
    );
    assert_eq!(fs::read(&saved.path).unwrap(), before);
    let status = runtime.status();
    assert_eq!(status.state, NarrationState::Idle);
    assert!(status.pending);
    assert_eq!(serde_json::to_value(&status).unwrap()["pending"], true);

    // A copy of its audio.opus, named after the note, outside the library.
    let copies = names(backup.path());
    assert_eq!(copies.len(), 1);
    let stem = saved
        .path
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        copies[0].starts_with(&format!("{stem} 2")) && copies[0].ends_with(".opus"),
        "{copies:?}"
    );
    assert_eq!(status.pending_from.as_deref(), Some(stem.as_str()));
    let copy = fs::read(backup.path().join(&copies[0])).unwrap();
    let narration = decode_narration(&copy).unwrap();
    assert_eq!((narration.start_ms, narration.options.speed), (250, 2.0));
    assert_eq!(narration.clip.samples.len(), 24_000);

    // The editor renamed the note since: a retry at the old path fails and keeps it...
    let renamed = saved.path.with_file_name("2026-10-24 Renommée.ardoise");
    fs::rename(&saved.path, &renamed).unwrap();
    let old = path_text(&saved.path);
    assert_eq!(
        retry_in(&runtime, &library, &old, Some(&newer))
            .unwrap_err()
            .code(),
        "noteNotFound"
    );
    assert!(runtime.has_pending());
    // ...one with a stale stamp too...
    let at = path_text(&renamed);
    assert_eq!(
        retry_in(&runtime, &library, &at, Some(&saved.stamp))
            .unwrap_err()
            .code(),
        "noteConflict"
    );
    assert!(runtime.has_pending());
    // ...and one at its new path saves it, then removes the copy.
    let result = retry_in(&runtime, &library, &at, Some(&newer)).unwrap();
    assert_eq!((result.duration_ms, result.pages), (500, 1));
    let after = library.read(&renamed).unwrap();
    assert_eq!(result.stamp, Some(after.stamp));
    assert_eq!(after.file.note.title, "Changée ailleurs");
    assert_eq!(after.file.audio.as_deref(), Some(&copy[..]));
    assert!(!runtime.has_pending());
    assert!(names(backup.path()).is_empty());
    assert_eq!(
        retry_in(&runtime, &library, &at, None).unwrap_err().code(),
        NO_PENDING_NARRATION
    );
}

#[test]
fn a_pending_narration_can_be_discarded_and_a_newer_one_replaces_it() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(4_800, 1), tone(9_600, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());

    // The note goes away while recording, twice: the newer recording is the one kept.
    start_replay(&runtime, &library, &saved.path, &hub);
    let moved = saved.path.with_file_name("moved.bin");
    fs::rename(&saved.path, &moved).unwrap();
    assert_eq!(
        stop_in(&runtime, &keep(), &hub).unwrap_err().code(),
        "noteNotFound"
    );
    fs::rename(&moved, &saved.path).unwrap();
    start_replay(&runtime, &library, &saved.path, &hub);
    // Recording again while one is pending is allowed.
    assert!(runtime.status().pending);
    fs::rename(&saved.path, &moved).unwrap();
    assert_eq!(
        stop_in(&runtime, &keep(), &hub).unwrap_err().code(),
        "noteNotFound"
    );
    assert_eq!(names(backup.path()).len(), 2);
    fs::rename(&moved, &saved.path).unwrap();
    let at = path_text(&saved.path);
    let result = retry_in(&runtime, &library, &at, None).unwrap();
    assert_eq!(result.duration_ms, 200);
    // The older copy stays, as a last resort.
    assert_eq!(names(backup.path()).len(), 1);

    // Discarded: nothing pending any more, its copy stays.
    let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
    start_replay(&runtime, &library, &saved.path, &hub);
    fs::rename(&saved.path, &moved).unwrap();
    assert!(stop_in(&runtime, &keep(), &hub).is_err());
    assert!(runtime.has_pending());
    assert_eq!(names(backup.path()).len(), 2);
    discard_in(&runtime);
    assert!(!runtime.has_pending());
    assert_eq!(names(backup.path()).len(), 2);
    assert_eq!(
        retry_in(&runtime, &library, &at, None).unwrap_err().code(),
        NO_PENDING_NARRATION
    );
    // Discarding nothing is harmless.
    discard_in(&runtime);
}

#[test]
fn stopping_the_monitor_never_stops_a_recording() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());

    // Nothing running: nothing happens.
    monitor_stop_in(&runtime);
    assert_eq!(runtime.status(), NarrationStatus::idle());
    // A monitor stops.
    monitor_in(&runtime, None).unwrap();
    let status = runtime.status();
    assert_eq!(status.state, NarrationState::Monitoring);
    assert_eq!(status.device.as_deref(), Some("Fake microphone"));
    monitor_stop_in(&runtime);
    assert_eq!(runtime.status().state, NarrationState::Idle);
    // A recording goes on, and is saved whole.
    start_replay(&runtime, &library, &saved.path, &hub);
    monitor_stop_in(&runtime);
    assert_eq!(runtime.status().state, NarrationState::Recording);
    assert_eq!(
        monitor_in(&runtime, None).unwrap_err().code(),
        NARRATION_BUSY
    );
    assert_eq!(runtime.status().state, NarrationState::Recording);
    let result = stop_in(&runtime, &keep(), &hub).unwrap().unwrap();
    assert_eq!(result.duration_ms, 100);
}

#[test]
fn a_recording_of_nothing_is_an_empty_recording() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![AudioClip::default()], backup.path());
    let hub = LiveHub::new(HubConfig::default());
    start_replay(&runtime, &library, &saved.path, &hub);
    assert_eq!(
        stop_in(&runtime, &keep(), &hub).unwrap_err().code(),
        EMPTY_RECORDING
    );
    // Nothing to keep, and nothing recording any more.
    assert!(!runtime.has_pending());
    assert!(names(backup.path()).is_empty());
    assert_eq!(
        stop_in(&runtime, &keep(), &hub).unwrap_err().code(),
        NO_RECORDING
    );
    assert_eq!(library.read(&saved.path).unwrap().file.audio, None);
}

#[test]
fn backup_copies_live_outside_the_library() {
    let local = backup_dir_in(Some(OsString::from(r"C:\Users\prof\AppData\Local")));
    assert_eq!(
        local,
        Path::new(r"C:\Users\prof\AppData\Local")
            .join("Ardoise")
            .join("narration-backup")
    );
    let elsewhere = std::env::temp_dir()
        .join("Ardoise")
        .join("narration-backup");
    assert_eq!(backup_dir_in(None), elsewhere);
    assert_eq!(backup_dir_in(Some(OsString::new())), elsewhere);
    assert!(backup_dir().ends_with(Path::new("Ardoise").join("narration-backup")));

    let note = Path::new("Notes").join("2026-10-24 Leçon.ardoise");
    assert_eq!(
        backup_name(&note, "2026-10-24 153012", 1),
        "2026-10-24 Leçon 2026-10-24 153012.opus"
    );
    assert_eq!(
        backup_name(&note, "2026-10-24 153012", 3),
        "2026-10-24 Leçon 2026-10-24 153012-3.opus"
    );
    let long = Path::new(&format!("{}.ardoise", "é".repeat(400))).to_path_buf();
    let name = backup_name(&long, "2026-10-24 153012", 1);
    assert_eq!(name.chars().count(), 150 + " 2026-10-24 153012.opus".len());
    assert_eq!(
        backup_name(Path::new(""), "2026-10-24 153012", 1),
        "narration 2026-10-24 153012.opus"
    );

    // Two copies in the same second get two names.
    let dir = tempfile::tempdir().unwrap();
    let first = write_narration_backup(&dir.path().join("sub"), &note, b"one").unwrap();
    let second = write_narration_backup(&dir.path().join("sub"), &note, b"two").unwrap();
    assert_ne!(first, second);
    assert_eq!(fs::read(&first).unwrap(), b"one");
    assert_eq!(fs::read(&second).unwrap(), b"two");
}

#[test]
fn pieces_of_a_page_too_far_apart_for_one_track_are_not_lost_to_one_another() {
    let far = 5 * 3600 * 1000;
    let piece = |start_ms| Narration {
        clip: tone(4_800, 1),
        base: NarrationBase::Note,
        options: ReplayOptions::default(),
        start_ms,
    };
    let pieces = vec![
        (0, piece(0)),
        (1, piece(100)),
        (0, piece(far)),
        (0, piece(far + 500)),
    ];
    let merged = merge_by_page(pieces);
    let starts: Vec<(usize, i64, usize)> = merged
        .iter()
        .map(|(page, n)| (*page, n.start_ms, n.clip.samples.len()))
        .collect();
    assert_eq!(
        starts,
        [(0, 0, 4_800), (1, 100, 4_800), (0, far, 500 * 48 + 4_800)]
    );
}

#[test]
fn a_recording_on_one_page_keeps_its_buffer() {
    let clip = tone(48_000, 1);
    let buffer = clip.samples.as_ptr();
    let pieces = split_live_recording(clip, &[change(0, 0)], 1_000.0, &[Some(1_000)]).pieces;
    assert_eq!(pieces.len(), 1);
    assert_eq!(pieces[0].1.clip.samples.as_ptr(), buffer);
    assert_eq!(pieces[0].1.clip.samples.len(), 48_000);
    let merged = merge_by_page(pieces);
    assert_eq!(merged[0].1.clip.samples.as_ptr(), buffer);
}

// --- Recording while writing in the editor (M17) ---

#[test]
fn a_writing_recording_is_staged_in_note_time_with_a_backup_copy() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let before = fs::read(&saved.path).unwrap();
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(48_000, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());

    // Note time was 0 five seconds before the start (the editor's clock: `noteZeroWallMs`).
    let note_zero = wall_now_ms() - 5_000.0;
    start_writing(&runtime, &library, &saved.path, &hub);
    let status = runtime.status();
    assert_eq!(status.state, NarrationState::Recording);
    assert_eq!(status.device.as_deref(), Some("Fake microphone"));
    let result = stop_in(&runtime, &keep_on_clock(note_zero), &hub)
        .unwrap()
        .unwrap();
    let latest = latest_first_sample(note_zero);
    assert_eq!(
        (result.stamp, result.duration_ms, result.pages),
        (None, 1000, 1)
    );
    let key = result.staged.clone().unwrap();
    assert_eq!(serde_json::to_value(&result).unwrap()["staged"], json!(key));
    // Nothing is written: the sound waits for the note's save.
    assert_eq!(fs::read(&saved.path).unwrap(), before);
    assert_eq!(runtime.status(), NarrationStatus::idle());
    assert!(!runtime.has_pending());

    // In note time, speed 1, no trimming; its first sample from the watcher's anchor (the
    // stand-in had received its second of sound at the first look) less note time 0's clock.
    let audio = runtime.staged_audio(&key).unwrap();
    let narration = decode_narration(&audio).unwrap();
    assert_eq!(narration.base, NarrationBase::Note);
    assert_eq!(narration.options, ReplayOptions::default());
    assert!(
        (3_990..=latest).contains(&narration.start_ms),
        "{}, at most {latest}",
        narration.start_ms
    );
    assert_eq!(narration.clip.samples.len(), 48_000);

    // Its backup copy, named after the note, outside the library, holds the same.
    let copies = names(backup.path());
    assert_eq!(copies.len(), 1);
    let stem = saved.path.file_stem().unwrap().to_string_lossy();
    assert!(copies[0].starts_with(&format!("{stem} 2")), "{copies:?}");
    assert_eq!(
        fs::read(backup.path().join(&copies[0])).unwrap(),
        &audio[..]
    );
}

#[test]
fn a_writing_recording_needs_a_note_of_the_library() {
    let (dir, library) = library();
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());
    let writing = |path: &Path| NarrationTarget::Writing {
        path: path_text(path),
    };
    let start = |target: NarrationTarget, library: CommandResult<Library>| {
        start_in(
            &runtime,
            None,
            target,
            move || library,
            &hub,
            Arc::new(|| None),
        )
        .unwrap_err()
        .code()
    };
    let missing = dir.path().join("2026-10-24 Absente.ardoise");
    assert_eq!(
        start(writing(&missing), Ok(library.clone())),
        "noteNotFound"
    );
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("2026-10-24 X.ardoise");
    fs::write(&outside, "x").unwrap();
    assert_eq!(
        start(writing(&outside), Ok(library.clone())),
        "notInLibrary"
    );
    assert_eq!(
        start(
            writing(&missing),
            Err(CommandError::new("noLibrary", "none"))
        ),
        "noLibrary"
    );
    // Nothing was opened.
    assert_eq!(runtime.status(), NarrationStatus::idle());

    // One recording at a time.
    let saved = write_sample(&library, "", "Essai");
    start_writing(&runtime, &library, &saved.path, &hub);
    assert_eq!(
        start(writing(&saved.path), Ok(library.clone())),
        NARRATION_BUSY
    );
    assert_eq!(
        start_in(
            &runtime,
            None,
            NarrationTarget::Replay {
                path: path_text(&saved.path),
                speed: 1.0,
                max_pause_ms: None,
                start_ms: 0.0,
            },
            || Ok(library.clone()),
            &hub,
            Arc::new(|| None),
        )
        .unwrap_err()
        .code(),
        NARRATION_BUSY
    );
    assert_eq!(stop_in(&runtime, &discard(), &hub).unwrap(), None);
}

#[test]
fn a_newer_writing_recording_replaces_the_staged_one_and_keeps_its_copy() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(4_800, 1), tone(9_600, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());
    let clock = wall_now_ms();

    start_writing(&runtime, &library, &saved.path, &hub);
    let first = stop_in(&runtime, &keep_on_clock(clock), &hub)
        .unwrap()
        .unwrap()
        .staged
        .unwrap();
    start_writing(&runtime, &library, &saved.path, &hub);
    let second = stop_in(&runtime, &keep_on_clock(clock), &hub)
        .unwrap()
        .unwrap();
    assert_eq!(second.duration_ms, 200);
    let second = second.staged.unwrap();
    assert_ne!(first, second);
    // One narration per note: the older sound is gone from memory; its copy stays, as a last resort
    // (the editor may not have known it).
    assert_eq!(
        runtime.staged_audio(&first).unwrap_err().code(),
        NO_STAGED_NARRATION
    );
    assert_eq!(
        decode_narration(&runtime.staged_audio(&second).unwrap())
            .unwrap()
            .clip
            .samples
            .len(),
        9_600
    );
    assert_eq!(names(backup.path()).len(), 2);

    // Dropping another key changes nothing; dropping its own removes it and its copy.
    runtime.drop_staged(&first);
    runtime.drop_staged("not a key");
    assert!(runtime.has_staged());
    assert_eq!(names(backup.path()).len(), 2);
    runtime.drop_staged(&second);
    assert!(!runtime.has_staged());
    assert_eq!(names(backup.path()).len(), 1);
    assert_eq!(
        runtime.staged_audio(&second).unwrap_err().code(),
        NO_STAGED_NARRATION
    );
    // Dropping it again is harmless.
    runtime.drop_staged(&second);
    assert_eq!(library.read(&saved.path).unwrap().file.audio, None);

    // A sound left unsaved for another note (its editor was closed) gives way too, its copy kept.
    let other = write_sample(&library, "", "Autre");
    start_writing(&runtime, &library, &other.path, &hub);
    let left = stop_in(&runtime, &keep_on_clock(clock), &hub)
        .unwrap()
        .unwrap()
        .staged
        .unwrap();
    start_writing(&runtime, &library, &saved.path, &hub);
    stop_in(&runtime, &keep_on_clock(clock), &hub).unwrap();
    assert_eq!(
        runtime.staged_audio(&left).unwrap_err().code(),
        NO_STAGED_NARRATION
    );
    assert_eq!(names(backup.path()).len(), 3);
}

#[test]
fn a_cancelled_empty_or_silent_writing_recording_stages_nothing() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let before = fs::read(&saved.path).unwrap();
    let backup = tempfile::tempdir().unwrap();
    let hub = LiveHub::new(HubConfig::default());
    let clock = wall_now_ms();

    // Cancelled (« Annuler »): nothing is kept.
    let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
    start_writing(&runtime, &library, &saved.path, &hub);
    assert_eq!(stop_in(&runtime, &discard(), &hub).unwrap(), None);
    assert!(!runtime.has_staged());

    // Nothing captured.
    let runtime = fake_runtime(vec![AudioClip::default()], backup.path());
    start_writing(&runtime, &library, &saved.path, &hub);
    assert_eq!(
        stop_in(&runtime, &keep_on_clock(clock), &hub)
            .unwrap_err()
            .code(),
        EMPTY_RECORDING
    );
    assert!(!runtime.has_staged());

    // The microphone is blocked by Windows.
    let runtime = NarrationRuntime::new(
        Box::new(|_, _| Ok(Box::new(Blocked) as Box<dyn Source>)),
        backup.path().to_path_buf(),
    );
    start_writing(&runtime, &library, &saved.path, &hub);
    assert_eq!(runtime.status().capture, Some(CaptureState::Silent));
    assert_eq!(
        stop_in(&runtime, &keep_on_clock(clock), &hub)
            .unwrap_err()
            .code(),
        MICROPHONE_SILENT
    );
    assert!(!runtime.has_staged());
    assert_eq!(runtime.status(), NarrationStatus::idle());

    assert!(names(backup.path()).is_empty());
    assert_eq!(fs::read(&saved.path).unwrap(), before);
}

#[test]
fn the_writing_origin_comes_after_every_sample_of_the_note() {
    let mut note = crate::library::tests::sample_note("Essai");
    // The sample's last point is at 8 × 29 ms.
    assert_eq!(writing_origin(&note), 232 + 1_000);
    // A stroke on a hidden layer counts, wherever it is in the list.
    let mut hidden = note.strokes[0].clone();
    hidden.layer = 1;
    for (i, point) in hidden.points.iter_mut().enumerate() {
        point.t = 5_000 + i as u32;
    }
    note.strokes.insert(0, hidden);
    assert_eq!(writing_origin(&note), 5_029 + 1_000);
    note.strokes.clear();
    assert_eq!(writing_origin(&note), 0);
}

#[test]
fn without_the_editor_s_clock_the_sound_goes_after_the_ink_on_disk() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
    let hub = LiveHub::new(HubConfig::default());

    // The editor renamed the note while recording: the path at stop names the copy.
    start_writing(&runtime, &library, &saved.path, &hub);
    let renamed = saved.path.with_file_name("2026-10-24 Renommée.ardoise");
    fs::rename(&saved.path, &renamed).unwrap();
    let request = StopRequest {
        path: Some(path_text(&renamed)),
        ..keep()
    };
    let key = stop_in(&runtime, &request, &hub)
        .unwrap()
        .unwrap()
        .staged
        .unwrap();
    let narration = decode_narration(&runtime.staged_audio(&key).unwrap()).unwrap();
    // After the sample's last point (232 ms) and the gap.
    assert_eq!(narration.start_ms, 1_232);
    let copies = names(backup.path());
    assert!(copies[0].starts_with("2026-10-24 Renommée 2"), "{copies:?}");

    // A path outside the library is ignored (the copy keeps the name of the note recorded for),
    // and a note that cannot be read puts the sound at 0.
    start_writing(&runtime, &library, &renamed, &hub);
    fs::remove_file(&renamed).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let request = StopRequest {
        path: Some(path_text(&elsewhere.path().join("2026-10-24 X.ardoise"))),
        ..keep()
    };
    let key = stop_in(&runtime, &request, &hub)
        .unwrap()
        .unwrap()
        .staged
        .unwrap();
    let narration = decode_narration(&runtime.staged_audio(&key).unwrap()).unwrap();
    assert_eq!(narration.start_ms, 0);
    // The first sound's copy stays (the newer sound replaced it in memory only); both are named
    // after the note recorded for.
    let copies = names(backup.path());
    assert_eq!(copies.len(), 2);
    assert!(copies[1].starts_with("2026-10-24 Renommée 2"), "{copies:?}");
    assert!(copies[0].starts_with("2026-10-24 Renommée 2"), "{copies:?}");
}

/// Not a test: puts a long synthetic narration into an existing note, for the manual check of
/// the replay's sound (M10, `docs/design/media.md`). Run it in release, the encoder is slow
/// otherwise:
/// `ARDOISE_LONG_NARRATION_NOTE=<note.ardoise> [ARDOISE_LONG_NARRATION_SECS=3600]
/// cargo test -p ardoise --release --lib -- --ignored writes_a_long_narration`.
#[test]
#[ignore = "manual check helper"]
fn writes_a_long_narration_into_a_note() {
    let Some(path) = std::env::var_os("ARDOISE_LONG_NARRATION_NOTE") else {
        return;
    };
    let path = PathBuf::from(path);
    let secs: u64 = std::env::var("ARDOISE_LONG_NARRATION_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3600);
    let started = std::time::Instant::now();
    let narration = Narration {
        clip: simulated_narration(Duration::from_secs(secs), 1),
        base: NarrationBase::Replay,
        options: ReplayOptions::default(),
        start_ms: 0,
    };
    let bytes = encode_narration(&narration).unwrap();
    let mut file = ardoise_core::format::read_note(&path).unwrap();
    file.audio = Some(bytes);
    ardoise_core::format::write_note(&path, &file).unwrap();
    println!(
        "{secs} s of narration ({} bytes) written into {} in {:?}",
        file.audio.as_ref().map_or(0, Vec::len),
        path.display(),
        started.elapsed()
    );
}

// --- The recording on the disk (`kept`) -----------------------------------------------------------

/// Waits until `there` holds.
fn wait_until(what: &str, there: impl Fn() -> bool) {
    let begun = std::time::Instant::now();
    while !there() {
        assert!(begun.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The recordings announced in `backup`: their note and the extension of their file.
fn announced(backup: &Path) -> Vec<(Option<String>, String)> {
    kept::left_behind(backup)
        .into_iter()
        .map(|left| {
            let extension = Path::new(&left.file).extension().unwrap();
            (left.note, extension.to_string_lossy().into_owned())
        })
        .collect()
}

#[test]
fn a_recording_is_on_the_disk_while_it_runs_and_gone_once_saved_or_cancelled() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let hub = LiveHub::new(HubConfig::default());
    let runtime =
        fake_runtime(vec![tone(4_800, 1)], backup.path()).keeping_every(Duration::from_millis(5));
    let activity = runtime.activity();
    assert!(!activity.busy());

    for save in [true, false] {
        start_replay(&runtime, &library, &saved.path, &hub);
        assert!(activity.busy());
        wait_until("the file", || names(backup.path()).len() == 1);
        let file = names(backup.path()).remove(0);
        assert!(
            file.starts_with("2026-10-24 Essai ") && file.ends_with(".wav"),
            "{file}"
        );
        // Under way: nobody announces it.
        assert_eq!(announced(backup.path()), []);
        let request = if save { keep() } else { discard() };
        stop_in(&runtime, &request, &hub).unwrap();
        assert!(!activity.busy());
        assert_eq!(fs::read_dir(backup.path()).unwrap().count(), 0);
    }

    // Silence, or a microphone that gives nothing: no file stays either.
    let runtime = NarrationRuntime::new(
        Box::new(|_, _| Ok(Box::new(Blocked) as Box<dyn Source>)),
        backup.path().to_path_buf(),
    )
    .keeping_every(Duration::from_millis(5));
    start_writing(&runtime, &library, &saved.path, &hub);
    wait_until("the file", || names(backup.path()).len() == 1);
    stop_in(&runtime, &keep(), &hub).unwrap_err();
    assert_eq!(fs::read_dir(backup.path()).unwrap().count(), 0);
    // A monitor is never written, nor waited for.
    monitor_in(&runtime, None).unwrap();
    assert!(!runtime.activity().busy());
    monitor_stop_in(&runtime);
}

#[test]
fn an_unwritable_backup_folder_never_stops_a_recording() {
    let (dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = dir.path().join("in the way");
    fs::write(&backup, b"a file").unwrap();
    let hub = LiveHub::new(HubConfig::default());
    let runtime =
        fake_runtime(vec![tone(48_000, 1)], &backup).keeping_every(Duration::from_millis(1));
    start_replay(&runtime, &library, &saved.path, &hub);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(runtime.status().state, NarrationState::Recording);
    let stored = stop_in(&runtime, &keep(), &hub).unwrap().unwrap();
    assert_eq!(stored.duration_ms, 1_000);
    assert!(narration_info_in(&library, &saved.path).unwrap().is_some());
}

#[test]
fn a_killed_process_leaves_its_recording_and_the_next_one_announces_it() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let backup = tempfile::tempdir().unwrap();
    let hub = LiveHub::new(HubConfig::default());
    let runtime =
        fake_runtime(vec![tone(4_800, 1)], backup.path()).keeping_every(Duration::from_millis(5));
    start_writing(&runtime, &library, &saved.path, &hub);
    wait_until("the file", || names(backup.path()).len() == 1);
    // As a process that ends: nothing is stopped, the system only closes what was open.
    drop(runtime);
    let next = fake_runtime(vec![tone(4_800, 1)], backup.path());
    let left = kept_recordings_in(&next);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].origin, Origin::Writing);
    assert_eq!(left[0].note.as_deref(), Some("2026-10-24 Essai"));
    assert_eq!(left[0].duration_ms, Some(100));

    // The commands: kept without being announced, then nothing more to say of it.
    let file = left[0].file.clone();
    settle_kept_in(&next, &file, KeptAction::Keep).unwrap();
    assert_eq!(kept_recordings_in(&next), []);
    assert_eq!(names(backup.path()), std::slice::from_ref(&file));
    settle_kept_in(&next, &file, KeptAction::Delete).unwrap();
    assert_eq!(names(backup.path()), [file], "no longer ours to remove");
    let action: KeptAction = serde_json::from_value(json!("delete")).unwrap();
    assert_eq!(action, KeptAction::Delete);
}

#[test]
fn a_recording_of_the_editor_stays_in_its_file_when_windows_ends_the_session() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let before = fs::read(&saved.path).unwrap();
    let hub = LiveHub::new(HubConfig::default());
    for start in [start_replay, start_writing] {
        let backup = tempfile::tempdir().unwrap();
        let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
        start(&runtime, &library, &saved.path, &hub);
        leave_in_file(&runtime);
        assert_eq!(runtime.status().state, NarrationState::Idle);
        assert!(!runtime.activity().busy());
        assert_eq!(
            announced(backup.path()),
            [(Some("2026-10-24 Essai".to_owned()), "wav".to_owned())]
        );
        let left = kept::left_behind(backup.path());
        assert_eq!(left[0].duration_ms, Some(100), "all of it");
        settle_kept_in(&runtime, &left[0].file, KeptAction::Delete).unwrap();
        assert_eq!(fs::read_dir(backup.path()).unwrap().count(), 0);
        // Nothing under way: nothing to do.
        leave_in_file(&runtime);
    }
    assert_eq!(fs::read(&saved.path).unwrap(), before);
}

#[test]
fn only_a_sound_nobody_has_in_hand_is_announced() {
    let (_dir, library) = library();
    let saved = write_sample(&library, "", "Essai");
    let hub = LiveHub::new(HubConfig::default());
    let one = || (Some("2026-10-24 Essai".to_owned()), "opus".to_owned());

    // Staged: in the hands of the editor. A newer one takes its place: announced. Dropped: gone.
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
    let stage = || {
        start_writing(&runtime, &library, &saved.path, &hub);
        let stored = stop_in(&runtime, &keep_on_clock(wall_now_ms()), &hub);
        stored.unwrap().unwrap().staged.unwrap()
    };
    stage();
    assert_eq!(names(backup.path()).len(), 1);
    assert_eq!(announced(backup.path()), []);
    let key = stage();
    assert_eq!(announced(backup.path()), [one()]);
    assert_eq!(kept::left_behind(backup.path())[0].duration_ms, Some(100));
    runtime.drop_staged(&key);
    assert_eq!(names(backup.path()).len(), 1);
    // Ardoise ends before the note is saved.
    stage();
    drop(runtime);
    assert_eq!(announced(backup.path()), [one(), one()]);

    // Pending, then dropped by the user: its copy stays, without a word.
    let backup = tempfile::tempdir().unwrap();
    let runtime = fake_runtime(vec![tone(4_800, 1)], backup.path());
    let stale = StopRequest {
        stamp: Some(FileStamp {
            len: 1,
            ..saved.stamp
        }),
        ..keep()
    };
    start_replay(&runtime, &library, &saved.path, &hub);
    stop_in(&runtime, &stale, &hub).unwrap_err();
    assert!(runtime.has_pending());
    assert_eq!(announced(backup.path()), []);
    discard_in(&runtime);
    assert_eq!(announced(backup.path()), []);
    assert_eq!(names(backup.path()).len(), 1);
    // Pending when Ardoise ends.
    start_replay(&runtime, &library, &saved.path, &hub);
    stop_in(&runtime, &stale, &hub).unwrap_err();
    drop(runtime);
    assert_eq!(announced(backup.path()), [one()]);
}

#[test]
fn a_change_of_activity_is_told_once() {
    let activity = SoundActivity::default();
    let told = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&told);
    activity.watch(Box::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
    }));
    let mut first = activity.begin();
    let second = activity.begin();
    assert_eq!(told.load(Ordering::SeqCst), 1);
    first.settle();
    first.settle();
    assert!(activity.busy() && activity.settling());
    drop(first);
    assert!(activity.busy() && !activity.settling());
    assert_eq!(told.load(Ordering::SeqCst), 1);
    drop(second);
    assert!(!activity.busy());
    assert_eq!(told.load(Ordering::SeqCst), 2);
    assert!(!activity.wait_settled(), "nothing to wait for");
}
