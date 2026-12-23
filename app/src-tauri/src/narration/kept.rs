//! The sound of a recording on the disk, from its first seconds until it is safe in its notes.
//!
//! A lesson lasts an hour and is told once. While any recording runs, its samples are appended to a
//! WAV file of the backup folder ([`super::backup_dir`]: local to this PC, never the library), every
//! [`KEEP_INTERVAL`] ([`Keeper`]). The samples reach the disk before the header counts them, so the
//! file can be played after a power cut: it lacks a few seconds at most. A folder that cannot be
//! written, or a disk almost full ([`FREE_SPACE_FLOOR`]), never stops the recording, which goes on in
//! memory: each turn tries again, from where the file stopped, and the end takes the room there is.
//!
//! The file goes once its sound is written in its notes, or when the user drops the recording. Any
//! other end leaves it: the program killed, the battery flat, the window closed or the Windows
//! session ended before the sound was encoded, a live session gone.
//!
//! A file that another program holds then (a player) is marked as done with, and goes later.
//!
//! Next to each file, `<file>.json` says what it is ([`Label`]). The process that has to do with the
//! sound keeps this label open and locked; the system lets the lock go with the process, however it
//! ends. So a label nobody holds is that of a sound left behind ([`left_behind`]), which the library
//! announces, whichever Ardoise finds it: the one that made it may have been moved or replaced since.
//! A file without a label is one the user was told of already.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use ardoise_core::fsutil;
use ardoise_media::{
    AudioClip, NARRATION_SAMPLE_RATE, WAV_HEADER_LEN, default_opus_bitrate, narration_header,
    wav_header,
};
use serde::{Deserialize, Serialize};

use super::{Source, note_stem};
use crate::library::now_ms;
use crate::video::duration_ms;

/// How often the samples received go to the disk: what a power cut takes away at most.
pub const KEEP_INTERVAL: Duration = Duration::from_secs(3);

/// The room left to others on the disk: the library is often on it, and a page that cannot be saved
/// for want of room is worse than a recording in memory only. Below it nothing more is written while
/// the recording runs.
pub const FREE_SPACE_FLOOR: u64 = 500_000_000;

/// The same once it is over, less what its encoded sound needs ([`last_free_space_floor`]): the file
/// may soon be the only place with the sound, so it takes the room there is.
pub const LAST_FREE_SPACE_FLOOR: u64 = 50_000_000;

/// The room the end of a recording of `samples` leaves on the disk. Its notes come next, ink and
/// encoded sound in one file: without the room for them, neither would be saved. Twice the sound: a
/// note may have one already, and its former file goes only once the new one is written.
fn last_free_space_floor(samples: usize) -> u64 {
    let bytes_per_second = u64::from(default_opus_bitrate(1)) / 8;
    LAST_FREE_SPACE_FLOOR
        + 2 * (samples as u64 * bytes_per_second / u64::from(NARRATION_SAMPLE_RATE))
}

/// Reads the bytes free on the disk of a folder, when they are known.
pub type FreeSpace = fn(&Path) -> Option<u64>;

/// The samples read and written at once (10 s): the recorder's lock is held only to copy them.
const CHUNK: usize = 10 * NARRATION_SAMPLE_RATE as usize;

/// Version of [`Label`]: another one is not read.
const LABEL_VERSION: u32 = 1;

/// Longest label read (a note's name has at most 255 characters).
const MAX_LABEL: u64 = 16 * 1024;

/// What a sound was recorded for (`KeptRecording.origin` in `video.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    Live,
    Writing,
    Replay,
}

/// What a sound file is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    version: u32,
    pub origin: Origin,
    /// The name of the note it was recorded for; none in live mode.
    pub note: Option<String>,
    /// When the recording began (Unix ms).
    pub started_at: i64,
    /// The sound is safe in its notes, or not wanted, but the file could not be removed.
    #[serde(default)]
    done: bool,
    /// The disk did not take all of the recording: the file has only its beginning.
    #[serde(default)]
    cut: bool,
}

impl Label {
    /// The label of a recording that begins now, for `note`.
    pub fn now(origin: Origin, note: Option<&Path>) -> Self {
        Self {
            version: LABEL_VERSION,
            origin,
            note: note.map(note_stem),
            started_at: now_ms(),
            done: false,
            cut: false,
        }
    }

    /// The same recording, for the note at `note` (renamed since it began).
    pub fn renamed(&self, note: &Path) -> Self {
        Self {
            note: Some(note_stem(note)),
            ..self.clone()
        }
    }
}

/// `<sound file>.json`.
fn label_path(sound: &Path) -> PathBuf {
    let mut name = OsString::from(sound);
    name.push(".json");
    PathBuf::from(name)
}

/// A sound file this process has to do with. Dropped, it stays on the disk and is announced as left
/// behind.
#[derive(Debug)]
pub struct KeptSound {
    sound: PathBuf,
    what: Label,
    /// The label, open and locked; none when it could not be written: the file is then there without
    /// being announced.
    label: Option<File>,
    /// How much of the recording it has, when the disk did not take all of it.
    cut: Option<Duration>,
}

impl KeptSound {
    /// Puts `label` next to the file `sound`, which this process just created.
    pub fn new(sound: PathBuf, label: &Label) -> Self {
        let locked = write_label(&label_path(&sound), label);
        if let Err(error) = &locked {
            eprintln!("narration: {} cannot be labelled: {error}", sound.display());
        }
        Self {
            sound,
            what: label.clone(),
            label: locked.ok(),
            cut: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.sound
    }

    /// How much of the recording the file has, from its beginning, when it is not all of it.
    pub fn cut(&self) -> Option<Duration> {
        self.cut
    }

    /// Says in the label, for whoever finds the file, whether it lacks a part of the recording.
    fn say_cut(&mut self, cut: bool) {
        if self.what.cut == cut {
            return;
        }
        self.what.cut = cut;
        if let Some(file) = &mut self.label
            && let Err(error) = fill(file, &self.what)
        {
            eprintln!(
                "narration: the label of {} cannot be changed: {error}",
                self.sound.display()
            );
        }
    }

    /// Writes the label if it could not be before (the disk was full).
    fn label_again(&mut self) {
        if self.label.is_none() {
            self.label = write_label(&label_path(&self.sound), &self.what).ok();
        }
    }

    /// Removes the file: its sound is safe elsewhere, or not wanted. One that another program holds
    /// is marked: [`left_behind`] removes it another time, and does not announce it.
    pub fn remove(mut self) {
        // Under the label's lock, for nobody to announce it meanwhile.
        let Err(error) = remove_sound(&self.sound) else {
            self.forget();
            return;
        };
        self.what.done = true;
        let marked = match &mut self.label {
            Some(file) => fill(file, &self.what),
            None => write_label(&label_path(&self.sound), &self.what).map(drop),
        };
        let later = match marked {
            Ok(()) => "it will be another time".to_owned(),
            Err(error) => format!("nor marked: {error}"),
        };
        eprintln!(
            "narration: {} cannot be removed ({error}), {later}",
            self.sound.display()
        );
    }

    /// Removes a file left behind, as the user asks. While it cannot be, it is still announced.
    pub fn delete(self) -> io::Result<()> {
        remove_sound(&self.sound)?;
        self.forget();
        Ok(())
    }

    /// Leaves the file, without announcing it: the user knows of it.
    pub fn forget(self) {
        let Self { sound, label, .. } = self;
        if label.is_some() {
            // A file open in this process could not be removed for good.
            drop(label);
            let _ = fsutil::remove_file_with_retry(&label_path(&sound));
        }
    }
}

/// Removes the sound file `path`; one that is not there any more is no failure.
fn remove_sound(path: &Path) -> io::Result<()> {
    match fsutil::remove_file_with_retry(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Makes `label` all that `file` says.
fn fill(file: &mut File, label: &Label) -> io::Result<()> {
    let text = serde_json::to_vec(label).map_err(io::Error::other)?;
    // Never empty in between: on a full disk, the label there was must stay.
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&text)?;
    file.set_len(text.len() as u64)?;
    file.sync_all()
}

/// Writes `label` in a file open and locked from the first moment it says something.
fn write_label(path: &Path, label: &Label) -> io::Result<File> {
    // The sound's name was free: a label under this name is one its sound left behind.
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    // At worst, waits for a listing to let go of a label it finds empty.
    file.lock()?;
    fill(&mut file, label)?;
    Ok(file)
}

/// Creates a file of `dir` (made if needed) under the first free of the names `name` gives, from 1
/// on.
fn create_free(dir: &Path, name: impl Fn(u32) -> String) -> io::Result<(PathBuf, File)> {
    std::fs::create_dir_all(dir)?;
    let mut n = 1;
    loop {
        let path = dir.join(name(n));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(error) => return Err(error),
        }
    }
}

/// The name of the WAV file of a recording that began at `time` (`yyyy-mm-dd hhmmss`): `<time>
/// live.wav`, or `<note file stem> <time>.wav`; `-<n>` for the `n`-th one (`n` > 1).
fn recording_name(label: &Label, time: &str, n: u32) -> String {
    let name = match &label.note {
        Some(note) => format!("{note} {time}"),
        None => format!("{time} live"),
    };
    if n <= 1 {
        format!("{name}.wav")
    } else {
        format!("{name}-{n}.wav")
    }
}

/// The WAV file of a recording under way.
struct Growing {
    kept: KeptSound,
    file: File,
}

/// A recording as it goes to the disk. Dropped, what was written stays and is announced.
pub struct Recording {
    dir: PathBuf,
    label: Label,
    /// None before the first samples, and while the file cannot be created.
    growing: Option<Growing>,
    /// Samples in the file, counted by its header.
    written: usize,
    /// The last attempt failed (said once in the log).
    failing: bool,
    free_space: FreeSpace,
}

impl Recording {
    /// Nothing is created before the first samples.
    pub fn new(dir: PathBuf, label: Label) -> Self {
        Self {
            dir,
            label,
            growing: None,
            written: 0,
            failing: false,
            free_space: fsutil::free_space,
        }
    }

    /// The same, with another way to know the room on the disk.
    pub fn with_free_space(self, free_space: FreeSpace) -> Self {
        Self { free_space, ..self }
    }

    pub fn label(&self) -> &Label {
        &self.label
    }

    fn create(&self) -> io::Result<Growing> {
        let time = chrono::DateTime::from_timestamp_millis(self.label.started_at)
            .unwrap_or_default()
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H%M%S")
            .to_string();
        let (path, file) = create_free(&self.dir, |n| recording_name(&self.label, &time, n))?;
        Ok(Growing {
            kept: KeptSound::new(path, &self.label),
            file,
        })
    }

    /// Adds `samples` after those written: on the disk first, then counted by the header. After a
    /// failure the file still ends where it did, and the same samples can be given again.
    fn append(&mut self, samples: &[i16]) -> io::Result<()> {
        if self.growing.is_none() {
            self.growing = Some(self.create()?);
            self.written = 0;
        }
        let Some(growing) = &mut self.growing else {
            return Ok(());
        };
        growing.kept.label_again();
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let start = WAV_HEADER_LEN + self.written * 2;
        let end = self.written + samples.len();
        let data_len = u32::try_from(end * 2).map_err(io::Error::other)?;
        if self.written == 0 {
            // A header from the start: the file is a sound even before the next line.
            growing.file.seek(SeekFrom::Start(0))?;
            growing.file.write_all(&wav_header(1, 0))?;
        }
        growing.file.seek(SeekFrom::Start(start as u64))?;
        growing.file.write_all(&bytes)?;
        growing.file.sync_data()?;
        growing.file.seek(SeekFrom::Start(0))?;
        growing.file.write_all(&wav_header(1, data_len))?;
        growing.file.sync_data()?;
        self.written = end;
        Ok(())
    }

    /// Writes what `read` gives from a sample on (at most so many), as long as the recording runs: up
    /// to what was there when it was last read, for more comes meanwhile. A failure is left for the
    /// next time.
    fn catch_up(&mut self, read: impl Fn(usize, usize) -> Vec<i16>) -> io::Result<()> {
        self.advance(read, FREE_SPACE_FLOOR)
    }

    /// The same, leaving `floor` bytes free on the disk.
    fn advance(&mut self, read: impl Fn(usize, usize) -> Vec<i16>, floor: u64) -> io::Result<()> {
        loop {
            let samples = read(self.written, CHUNK);
            if samples.is_empty() {
                self.say_cut(false);
                return Ok(());
            }
            let appended = self.room_left(floor).and_then(|()| self.append(&samples));
            match &appended {
                Ok(()) => self.failing = false,
                Err(error) if !self.failing => {
                    self.failing = true;
                    eprintln!(
                        "narration: the recording goes on in memory only, it cannot be written in {}: {error}",
                        self.dir.display()
                    );
                }
                Err(_) => {}
            }
            if appended.is_err() {
                self.say_cut(true);
            }
            appended?;
            if samples.len() < CHUNK {
                self.say_cut(false);
                return Ok(());
            }
        }
    }

    fn say_cut(&mut self, cut: bool) {
        if let Some(growing) = &mut self.growing {
            growing.kept.say_cut(cut);
        }
    }

    fn room_left(&self, floor: u64) -> io::Result<()> {
        if (self.free_space)(&self.dir).is_some_and(|free| free < floor) {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "too little room is left on the disk",
            ));
        }
        Ok(())
    }

    /// The recording is over and `clip` is all of it: the file gets what it lacks, all of it when
    /// nothing could be written until now. Returns the file, unless there is none; it says when the
    /// disk did not take all of the recording ([`KeptSound::cut`]).
    pub fn complete(mut self, clip: &AudioClip) -> Option<KeptSound> {
        let gone = |growing: &Growing| !growing.kept.path().exists();
        if self.written > clip.samples.len() || self.growing.as_ref().is_some_and(gone) {
            self.abandon();
        }
        let rest = |from: usize, max: usize| {
            let end = from.saturating_add(max).min(clip.samples.len());
            clip.samples.get(from..end).unwrap_or_default().to_vec()
        };
        let floor = last_free_space_floor(clip.samples.len());
        let whole = self.advance(rest, floor).is_ok();
        let written = samples_duration(self.written as u64);
        let mut kept = self.stop()?;
        kept.cut = (!whole).then_some(written);
        Some(kept)
    }

    /// The recording is over, `complete` cannot be given all of it: what was written.
    pub fn stop(mut self) -> Option<KeptSound> {
        let growing = self.growing.take()?;
        if self.written == 0 {
            growing.remove();
            return None;
        }
        Some(growing.kept)
    }

    /// Removes the file, if there is one: the recording is empty, or not wanted.
    pub fn discard(mut self) {
        self.abandon();
    }

    fn abandon(&mut self) {
        self.written = 0;
        if let Some(growing) = self.growing.take() {
            growing.remove();
        }
    }
}

impl Growing {
    fn remove(self) {
        drop(self.file);
        self.kept.remove();
    }
}

/// The thread that writes a recording as it comes.
pub struct Keeper {
    stop: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<Recording>>,
    /// Takes the place of the recording when its thread could not start, or failed.
    spare: Option<Recording>,
}

impl Keeper {
    /// Writes what `recorder` records in `recording`, every `interval`. A thread that cannot start
    /// leaves all the writing for the end.
    pub fn spawn(
        recorder: &Arc<Box<dyn Source>>,
        mut recording: Recording,
        interval: Duration,
    ) -> Self {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let spare = Recording::new(recording.dir.clone(), recording.label.clone())
            .with_free_space(recording.free_space);
        let thread = {
            let (stop, recorder) = (Arc::clone(&stop), Arc::clone(recorder));
            std::thread::Builder::new()
                .name("narration-keep".into())
                .spawn(move || {
                    let (stopping, wake) = &*stop;
                    loop {
                        let stopping = stopping.lock().unwrap_or_else(PoisonError::into_inner);
                        let (stopping, _) = wake
                            .wait_timeout_while(stopping, interval, |stopping| !*stopping)
                            .unwrap_or_else(PoisonError::into_inner);
                        if *stopping {
                            return recording;
                        }
                        drop(stopping);
                        let _ = recording.catch_up(|from, max| recorder.recorded(from, max));
                    }
                })
        };
        if let Err(error) = &thread {
            eprintln!("narration: the recording is written only at its end: {error}");
        }
        Self {
            stop,
            thread: thread.ok(),
            spare: Some(spare),
        }
    }

    fn join(&mut self) -> Option<Recording> {
        let (stopping, wake) = &*self.stop;
        *stopping.lock().unwrap_or_else(PoisonError::into_inner) = true;
        wake.notify_all();
        self.thread.take()?.join().ok()
    }

    /// Stops the writing; what the file lacks is written by [`Recording::complete`].
    pub fn finish(mut self) -> Option<Recording> {
        self.join().or_else(|| self.spare.take())
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        drop(self.join());
    }
}

// --- What was left behind -----------------------------------------------------------------------

/// `KeptRecording` in `video.ts`: a sound that did not reach its notes.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptRecording {
    /// Its file name, which names it for the other commands.
    pub file: String,
    pub path: String,
    pub origin: Origin,
    pub note: Option<String>,
    /// When the recording began (Unix ms).
    pub started_at: i64,
    /// None when the file does not say it.
    pub duration_ms: Option<u64>,
    /// The disk had no room for the rest of the recording.
    pub cut: bool,
}

/// The label at `path` when no process holds it, locked for as long as the file is.
fn unheld_label(path: &Path) -> Option<(File, Label)> {
    let file = File::open(path).ok()?;
    file.try_lock().ok()?;
    let mut text = Vec::new();
    (&file).take(MAX_LABEL).read_to_end(&mut text).ok()?;
    let label: Label = serde_json::from_slice(&text).ok()?;
    (label.version == LABEL_VERSION).then_some((file, label))
}

/// The length of the sound file `path`: what its header counts, less what is missing; none when it
/// is not a sound of ours.
fn sound_duration(path: &Path) -> Option<Duration> {
    if path
        .extension()
        .is_some_and(|extension| extension == "opus")
    {
        return Some(narration_header(&std::fs::read(path).ok()?).ok()?.duration);
    }
    let mut file = File::open(path).ok()?;
    let there = file.metadata().ok()?.len();
    let mut header = [0; WAV_HEADER_LEN];
    file.read_exact(&mut header).ok()?;
    let counted = u32::from_le_bytes([header[40], header[41], header[42], header[43]]);
    if header != wav_header(1, counted) {
        return None;
    }
    let bytes = u64::from(counted).min(there - WAV_HEADER_LEN as u64);
    Some(samples_duration(bytes / 2))
}

/// How long `samples` last.
fn samples_duration(samples: u64) -> Duration {
    Duration::from_nanos(samples * 1_000_000_000 / u64::from(NARRATION_SAMPLE_RATE))
}

/// The sounds of `dir` left behind by processes that no longer have to do with them, the latest
/// first. A label whose sound is gone (removed by hand) goes too, and so does a file done with, once
/// nothing holds it any more.
pub fn left_behind(dir: &Path) -> Vec<KeptRecording> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut left: Vec<KeptRecording> = entries
        .flatten()
        .filter_map(|entry| {
            let label_path = entry.path();
            if label_path.extension()? != "json" {
                return None;
            }
            let sound = label_path.with_extension("");
            let file = sound.file_name()?.to_str()?.to_owned();
            let (held, label) = unheld_label(&label_path)?;
            if !sound.exists() || (label.done && std::fs::remove_file(&sound).is_ok()) {
                drop(held);
                let _ = std::fs::remove_file(&label_path);
                return None;
            }
            if label.done {
                return None;
            }
            Some(KeptRecording {
                duration_ms: sound_duration(&sound).map(duration_ms),
                path: crate::library::path_text(&sound),
                file,
                origin: label.origin,
                note: label.note,
                started_at: label.started_at,
                cut: label.cut,
            })
        })
        .collect();
    left.sort_by(|a, b| (b.started_at, &b.file).cmp(&(a.started_at, &a.file)));
    left
}

/// The sound `file` of `dir`, when it was left behind.
pub fn left_sound(dir: &Path, file: &str) -> Option<KeptSound> {
    let sound = dir.join(file);
    // A plain name: nothing outside the folder.
    if sound.file_name()?.to_str()? != file || sound.parent()? != dir || !sound.is_file() {
        return None;
    }
    let (label, what) = unheld_label(&label_path(&sound))?;
    (!what.done).then_some(KeptSound {
        sound,
        what,
        label: Some(label),
        cut: None,
    })
}

#[cfg(test)]
mod tests;
