use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

use ardoise_media::microphone::{CaptureStatus, Level};
use ardoise_media::{MediaError, Narration, NarrationBase, encode_narration};

use super::*;

/// Samples that tell their place.
fn ramp(from: usize, len: usize) -> Vec<i16> {
    (from..from + len).map(|n| (n % 30_000) as i16).collect()
}

fn clip(len: usize) -> AudioClip {
    AudioClip {
        channels: 1,
        samples: ramp(0, len),
    }
}

/// The samples a reader finds in the WAV file `path`: those the header counts.
fn wav_samples(path: &Path) -> Vec<i16> {
    let bytes = fs::read(path).unwrap();
    let counted = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
    assert_eq!(bytes[..44], wav_header(1, counted));
    bytes[44..44 + counted as usize]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn live(dir: &Path) -> Recording {
    Recording::new(dir.to_owned(), Label::now(Origin::Live, None))
}

#[test]
fn the_file_can_be_played_at_every_moment_and_ends_whole() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("narration-backup");
    let mut recording = live(&folder);
    // Nothing recorded, nothing on the disk: not even the folder.
    recording.catch_up(|_, _| Vec::new()).unwrap();
    assert!(!folder.exists());

    recording.append(&ramp(0, 1_000)).unwrap();
    let path = recording.growing.as_ref().unwrap().kept.path().to_owned();
    assert_eq!(wav_samples(&path), ramp(0, 1_000));
    recording.append(&ramp(1_000, 500)).unwrap();
    assert_eq!(wav_samples(&path), ramp(0, 1_500));

    // The power goes between the samples and the header: a reader stops at what is counted, and what
    // was written past it is written again.
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(&[7; 300]).unwrap();
    drop(file);
    assert_eq!(wav_samples(&path), ramp(0, 1_500));
    assert_eq!(
        sound_duration(&path),
        Some(Duration::from_nanos(1_500 * 1_000_000_000 / 48_000))
    );
    recording.append(&ramp(1_500, 1_000)).unwrap();
    assert_eq!(wav_samples(&path), ramp(0, 2_500));

    // The end adds what is missing.
    let kept = recording.complete(&clip(4_000)).unwrap();
    assert_eq!(kept.path(), path);
    assert_eq!(wav_samples(&path), ramp(0, 4_000));
    kept.remove();
    assert_eq!(names(&folder), Vec::<String>::new());
}

#[test]
fn a_long_recording_is_written_in_pieces() {
    let dir = tempfile::tempdir().unwrap();
    let whole = clip(2 * CHUNK + 10);
    let kept = live(dir.path()).complete(&whole).unwrap();
    assert!(wav_samples(kept.path()) == whole.samples);
}

#[test]
fn a_folder_that_cannot_be_written_only_waits_for_the_next_time() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("narration-backup");
    fs::write(&folder, b"in the way").unwrap();
    let mut recording = live(&folder);
    let read = |from: usize, max: usize| ramp(from, 2_000usize.saturating_sub(from).min(max));
    assert!(recording.catch_up(read).is_err());
    assert!(recording.catch_up(read).is_err());
    // Room again: all of it from the start.
    fs::remove_file(&folder).unwrap();
    recording.catch_up(read).unwrap();
    let kept = recording.complete(&clip(2_500)).unwrap();
    assert_eq!(wav_samples(kept.path()), ramp(0, 2_500));

    // To the end: no file, and no harm.
    fs::write(dir.path().join("other"), b"in the way").unwrap();
    assert!(
        live(&dir.path().join("other"))
            .complete(&clip(10))
            .is_none()
    );
}

#[test]
fn a_file_removed_by_hand_is_written_again_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut recording = live(dir.path());
    recording.append(&ramp(0, 1_000)).unwrap();
    let path = recording.growing.as_ref().unwrap().kept.path().to_owned();
    fs::remove_file(&path).unwrap();
    let kept = recording.complete(&clip(1_200)).unwrap();
    assert_eq!(wav_samples(kept.path()), ramp(0, 1_200));
}

#[test]
fn a_recording_dropped_by_the_user_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut recording = live(dir.path());
    recording.append(&ramp(0, 1_000)).unwrap();
    assert_eq!(names(dir.path()).len(), 2);
    recording.discard();
    assert_eq!(names(dir.path()), Vec::<String>::new());
    assert!(live(dir.path()).stop().is_none());
}

#[test]
fn files_are_named_after_their_recording_and_never_replace_one_another() {
    let dir = tempfile::tempdir().unwrap();
    let label = Label {
        started_at: 1_700_000_000_000,
        ..Label::now(Origin::Writing, Some(Path::new("5e/Le circuit.ardoise")))
    };
    let time = chrono::DateTime::from_timestamp_millis(label.started_at)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H%M%S");
    let first = Recording::new(dir.path().to_owned(), label.clone());
    let first = first.complete(&clip(10)).unwrap();
    let second = Recording::new(dir.path().to_owned(), label.clone());
    let second = second.complete(&clip(20)).unwrap();
    let live = Label {
        origin: Origin::Live,
        note: None,
        ..label
    };
    let third = Recording::new(dir.path().to_owned(), live);
    let third = third.complete(&clip(30)).unwrap();
    let name = |kept: &KeptSound| kept.path().file_name().unwrap().to_owned();
    assert_eq!(name(&first), *format!("Le circuit {time}.wav"));
    assert_eq!(name(&second), *format!("Le circuit {time}-2.wav"));
    assert_eq!(name(&third), *format!("{time} live.wav"));
    assert_eq!(wav_samples(first.path()).len(), 10);
}

#[test]
fn a_sound_is_left_behind_once_nobody_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut recording = live(dir.path());
    recording.append(&ramp(0, 48_000)).unwrap();
    // Under way: held, by this process or another.
    assert_eq!(left_behind(dir.path()), []);
    let file = names(dir.path()).remove(0);
    assert!(file.ends_with(" live.wav"), "{file}");
    assert!(left_sound(dir.path(), &file).is_none());

    // The process ends without a word: the system lets the label go, the last samples are lost.
    let started_at = recording.label().started_at;
    drop(recording);
    let left = left_behind(dir.path());
    assert_eq!(
        left,
        [KeptRecording {
            path: crate::library::path_text(&dir.path().join(&file)),
            file: file.clone(),
            origin: Origin::Live,
            note: None,
            started_at,
            duration_ms: Some(1_000),
            cut: false,
        }]
    );
    assert_eq!(
        serde_json::to_value(&left).unwrap()[0]["durationMs"],
        serde_json::json!(1_000)
    );

    // Kept without being announced again, or removed.
    let mut other = Recording::new(
        dir.path().to_owned(),
        Label::now(Origin::Replay, Some(Path::new("Le circuit.ardoise"))),
    );
    other.append(&ramp(0, 480)).unwrap();
    drop(other);
    assert_eq!(left_behind(dir.path()).len(), 2);
    left_sound(dir.path(), &file).unwrap().forget();
    let left = left_behind(dir.path());
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].note.as_deref(), Some("Le circuit"));
    assert!(dir.path().join(&file).exists());
    left_sound(dir.path(), &left[0].file).unwrap().remove();
    assert_eq!(names(dir.path()), [file]);
}

#[test]
fn only_plain_names_of_labelled_files_are_answered() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("narration-backup");
    drop(live(dir.path()).complete(&clip(10)).unwrap());
    let outside = names(dir.path()).remove(0);
    fs::create_dir(&folder).unwrap();
    for file in [
        format!("../{outside}"),
        format!("..\\{outside}"),
        dir.path().join(&outside).to_string_lossy().into_owned(),
        String::new(),
        "..".to_owned(),
    ] {
        assert!(left_sound(&folder, &file).is_none(), "{file}");
    }
    assert!(left_sound(dir.path(), &outside).is_some());
    // A copy the user was told of has no label; a file that is no label is not one.
    fs::write(folder.join("Le circuit 2026-01-05 101500.opus"), b"OggS").unwrap();
    fs::write(folder.join("else.wav.json"), b"{}").unwrap();
    fs::write(folder.join("empty.wav.json"), b"").unwrap();
    assert_eq!(left_behind(&folder), []);
    assert_eq!(names(&folder).len(), 3);
    assert_eq!(left_behind(&dir.path().join("missing")), []);
}

#[test]
fn a_label_whose_sound_is_gone_goes_too() {
    let dir = tempfile::tempdir().unwrap();
    drop(live(dir.path()).complete(&clip(10)).unwrap());
    let sound = names(dir.path()).remove(0);
    fs::remove_file(dir.path().join(sound)).unwrap();
    assert_eq!(left_behind(dir.path()), []);
    assert_eq!(names(dir.path()), Vec::<String>::new());
}

#[test]
fn the_length_of_a_copy_in_opus_and_of_a_damaged_file() {
    let dir = tempfile::tempdir().unwrap();
    let opus = dir.path().join("a.opus");
    let narration = Narration {
        clip: clip(48_000),
        base: NarrationBase::Note,
        options: Default::default(),
        start_ms: 0,
    };
    fs::write(&opus, encode_narration(&narration).unwrap()).unwrap();
    assert_eq!(sound_duration(&opus), Some(Duration::from_secs(1)));
    let wav = dir.path().join("a.wav");
    fs::write(&wav, b"RIFF").unwrap();
    assert_eq!(sound_duration(&wav), None);
    // Announced all the same: whatever it holds is the user's.
    drop(KeptSound::new(wav, &Label::now(Origin::Live, None)));
    let left = left_behind(dir.path());
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].duration_ms, None);
    // The header counts more than there is (a disk that lied): what there is.
    let wav = dir.path().join("b.wav");
    let mut bytes = wav_header(1, 96_000).to_vec();
    bytes.extend([0; 9_600]);
    fs::write(&wav, bytes).unwrap();
    assert_eq!(sound_duration(&wav), Some(Duration::from_millis(100)));
}

/// A microphone that has received `received` samples.
struct Growing48k {
    received: Arc<AtomicUsize>,
}

impl Source for Growing48k {
    fn device_name(&self) -> &str {
        "Growing microphone"
    }

    fn level(&self) -> Level {
        Level::default()
    }

    fn elapsed(&self) -> Duration {
        Duration::ZERO
    }

    fn status(&self) -> CaptureStatus {
        CaptureStatus::Receiving
    }

    fn recorded(&self, from: usize, max: usize) -> Vec<i16> {
        let received = self.received.load(Ordering::SeqCst);
        ramp(from, received.saturating_sub(from).min(max))
    }

    fn stop(self: Box<Self>) -> Result<AudioClip, MediaError> {
        Ok(clip(self.received.load(Ordering::SeqCst)))
    }
}

#[test]
fn the_keeper_writes_as_the_sound_comes_and_lets_the_recorder_go() {
    let dir = tempfile::tempdir().unwrap();
    let received = Arc::new(AtomicUsize::new(1_000));
    let source: Box<dyn Source> = Box::new(Growing48k {
        received: Arc::clone(&received),
    });
    let recorder = Arc::new(source);
    let keeper = Keeper::spawn(&recorder, live(dir.path()), Duration::from_millis(5));
    let on_disk = |samples: usize| {
        let begun = std::time::Instant::now();
        loop {
            // The header says how much there is, whenever it is read.
            let written = names(dir.path())
                .into_iter()
                .find(|name| name.ends_with(".wav"))
                .and_then(|name| fs::read(dir.path().join(name)).ok())
                .filter(|bytes| bytes.len() >= 44)
                .map(|bytes| u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize / 2);
            if written == Some(samples) {
                return;
            }
            assert!(begun.elapsed() < Duration::from_secs(20), "{written:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    on_disk(1_000);
    received.store(3_000, Ordering::SeqCst);
    on_disk(3_000);
    let recording = keeper.finish().unwrap();
    received.store(3_400, Ordering::SeqCst);
    let source = Arc::try_unwrap(recorder).ok().expect("nobody else has it");
    let kept = recording.complete(&source.stop().unwrap()).unwrap();
    assert_eq!(wav_samples(kept.path()), ramp(0, 3_400));

    // Long before the first turn, all is left for the end.
    let recorder: Arc<Box<dyn Source>> = Arc::new(Box::new(Growing48k { received }));
    let hour = Duration::from_secs(3_600);
    let keeper = Keeper::spawn(&recorder, live(dir.path()), hour);
    let begun = std::time::Instant::now();
    let recording = keeper.finish().unwrap();
    assert!(begun.elapsed() < Duration::from_secs(20));
    assert!(recording.growing.is_none());
}

#[test]
fn a_label_that_could_not_be_written_is_written_with_the_next_samples() {
    let dir = tempfile::tempdir().unwrap();
    let label = Label::now(Origin::Live, None);
    let mut first = Recording::new(dir.path().to_owned(), label.clone());
    first.append(&ramp(0, 100)).unwrap();
    let path = first.growing.as_ref().unwrap().kept.path().to_owned();
    first.discard();

    // A folder in the way of the label: the sound is written all the same.
    fs::create_dir(label_path(&path)).unwrap();
    let mut recording = Recording::new(dir.path().to_owned(), label);
    recording.append(&ramp(0, 100)).unwrap();
    assert_eq!(wav_samples(&path), ramp(0, 100));
    fs::remove_dir(label_path(&path)).unwrap();
    recording.append(&ramp(100, 100)).unwrap();
    assert_eq!(left_behind(dir.path()), [], "still in hand");
    drop(recording);
    let left = left_behind(dir.path());
    assert_eq!(left.len(), 1);
    assert_eq!(Path::new(&left[0].path), path);
}

/// Opens `path` as a player does: nobody can remove it meanwhile.
#[cfg(windows)]
fn play(path: &Path) -> File {
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_SHARE_READ: u32 = 1;
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .unwrap()
}

#[cfg(windows)]
#[test]
fn a_file_being_played_stays_announced_when_the_user_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let kept = live(dir.path()).complete(&clip(100)).unwrap();
    let path = kept.path().to_owned();
    drop(kept);
    let file = path.file_name().unwrap().to_str().unwrap();
    let player = play(&path);
    left_sound(dir.path(), file).unwrap().delete().unwrap_err();
    assert_eq!(left_behind(dir.path()).len(), 1);
    drop(player);
    left_sound(dir.path(), file).unwrap().delete().unwrap();
    assert_eq!(names(dir.path()), Vec::<String>::new());
}

#[cfg(windows)]
#[test]
fn a_file_being_played_when_its_notes_have_it_goes_later_without_being_announced() {
    let dir = tempfile::tempdir().unwrap();
    let kept = live(dir.path()).complete(&clip(100)).unwrap();
    let path = kept.path().to_owned();
    let player = play(&path);
    kept.remove();
    // It is there, and not taken for a lost sound.
    assert!(path.exists());
    assert_eq!(left_behind(dir.path()), []);
    let file = path.file_name().unwrap().to_str().unwrap();
    assert!(left_sound(dir.path(), file).is_none());
    assert_eq!(names(dir.path()).len(), 2);
    // The next look, once the player is closed.
    drop(player);
    assert_eq!(left_behind(dir.path()), []);
    assert_eq!(names(dir.path()), Vec::<String>::new());
}

#[test]
fn a_disk_almost_full_is_left_to_the_pages_and_the_file_goes_on_once_there_is_room() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("narration-backup");
    let sound = ramp(0, 3_000);
    let read = |until: usize| {
        let sound = &sound[..until];
        move |from: usize, max: usize| {
            sound
                .iter()
                .skip(from)
                .take(max)
                .copied()
                .collect::<Vec<i16>>()
        }
    };
    let mut recording = live(&folder);
    recording.free_space = |_| Some(FREE_SPACE_FLOOR - 1);
    let error = recording.catch_up(read(1_000)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert!(!folder.exists(), "nothing written");

    recording.free_space = |_| Some(FREE_SPACE_FLOOR);
    recording.catch_up(read(1_000)).unwrap();
    let path = recording.growing.as_ref().unwrap().kept.path().to_owned();
    recording.free_space = |_| Some(0);
    recording.catch_up(read(2_000)).unwrap_err();
    assert_eq!(wav_samples(&path), ramp(0, 1_000), "as it was");

    // Room again: nothing is missing.
    recording.free_space = |_| None;
    recording.catch_up(read(3_000)).unwrap();
    assert_eq!(wav_samples(&path), sound);
}

/// A microphone gives more while what it gave is being written: waiting for nothing to be left would
/// never end, and « Arrêter » would wait for it.
#[test]
fn catching_up_ends_while_the_microphone_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut recording = live(dir.path());
    let reads = AtomicUsize::new(0);
    recording
        .catch_up(|from, max| {
            // Ten seconds late at first, then a little more each time.
            let late = [CHUNK + 700, 480, 480, 480][reads.fetch_add(1, Ordering::SeqCst).min(3)];
            assert!(reads.load(Ordering::SeqCst) < 100, "it never ends");
            ramp(from, late.min(max))
        })
        .unwrap();
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    assert_eq!(recording.written, CHUNK + 480);
}

#[test]
fn a_file_that_ran_out_of_room_says_so_until_it_has_everything() {
    let dir = tempfile::tempdir().unwrap();
    let sound = ramp(0, 3_000);
    let read = |up_to: usize| {
        let sound = sound[..up_to].to_vec();
        move |from: usize, max: usize| {
            let end = sound.len().min(from + max);
            sound.get(from..end).unwrap_or_default().to_vec()
        }
    };
    let mut recording = live(dir.path());
    // Its label, locked by this process, can be read by others only once it is let go.
    let label = |recording: &Recording| recording.growing.as_ref().unwrap().kept.what.cut;
    recording.catch_up(read(1_000)).unwrap();
    assert!(!label(&recording));
    recording.free_space = |_| Some(0);
    recording.catch_up(read(2_000)).unwrap_err();
    assert!(label(&recording));
    // Killed now, the file is announced as cut short.
    drop(recording);
    let left = left_behind(dir.path());
    assert!(left[0].cut, "{left:?}");

    let mut recording = live(dir.path());
    recording.catch_up(read(1_000)).unwrap();
    recording.free_space = |_| Some(0);
    recording.catch_up(read(2_000)).unwrap_err();
    recording.free_space = |_| None;
    recording.catch_up(read(3_000)).unwrap();
    assert!(!label(&recording));
}

#[test]
fn the_end_of_a_long_recording_leaves_the_room_its_notes_need() {
    // Two hours at 64 kbit/s: 57.6 MB, twice.
    let two_hours = 2 * 3_600 * NARRATION_SAMPLE_RATE as usize;
    assert_eq!(
        last_free_space_floor(two_hours),
        LAST_FREE_SPACE_FLOOR + 2 * 57_600_000
    );
    assert_eq!(last_free_space_floor(0), LAST_FREE_SPACE_FLOOR);

    // A minute, 480 kB encoded: the disk has room for it, not for the file too.
    let dir = tempfile::tempdir().unwrap();
    let minute = clip(60 * NARRATION_SAMPLE_RATE as usize);
    let recording = live(dir.path()).with_free_space(|_| Some(LAST_FREE_SPACE_FLOOR + 900_000));
    assert!(recording.complete(&minute).is_none());
}

#[test]
fn the_end_of_a_recording_takes_the_room_there_is_and_says_what_it_could_not_keep() {
    let dir = tempfile::tempdir().unwrap();
    let whole = clip(2_000);
    // Nothing written while it ran, and it fits: all of it.
    let recording = live(dir.path()).with_free_space(|_| Some(FREE_SPACE_FLOOR - 1));
    let kept = recording.complete(&whole).unwrap();
    assert_eq!(wav_samples(kept.path()), whole.samples);
    assert_eq!(kept.cut(), None);

    // What was written before the disk filled up.
    let mut recording = live(dir.path());
    recording.append(&ramp(0, 480)).unwrap();
    let recording = recording.with_free_space(|_| Some(LAST_FREE_SPACE_FLOOR - 1));
    let kept = recording.complete(&whole).unwrap();
    assert_eq!(wav_samples(kept.path()), ramp(0, 480));
    assert_eq!(kept.cut(), Some(Duration::from_millis(10)));
    // So does its label, for whoever announces it at the next start.
    drop(kept);
    let left = left_behind(dir.path());
    assert_eq!(left.len(), 1, "the first one is still held: {left:?}");
    assert!(left[0].cut);

    // Nothing at all.
    let recording = live(dir.path()).with_free_space(|_| Some(0));
    assert!(recording.complete(&whole).is_none());
}
