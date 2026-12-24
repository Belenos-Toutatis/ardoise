//! Narration at the microphone (SPEC §4.5): choosing the microphone, its level, recording
//! during a replay or in live mode, and the narration stored in a note (`audio.opus`).
//! Contract: `docs/design/media.md`, "Interface package: contracts" and the decisions after
//! it (shapes of `app/ui/src/lib/video.ts`).
//!
//! - One capture at a time in the app ([`NarrationRuntime`]): a level-only monitor (settings,
//!   before recording) or a recording. Starting a recording stops a monitor first;
//!   `microphone_monitor_stop` stops only a monitor.
//! - Every recording has a watcher that notes, every 50 ms, the smallest "wall clock − audio
//!   received" ([`PageLog`]): the wall clock of the first sample.
//! - A recording during a replay is in replay time (the replay's speed and trimming): at stop
//!   it replaces the narration of its note (at the path given at stop when the editor renamed
//!   it meanwhile), through the library's checked save with the editor's stamp (a version
//!   changed on disk is a `noteConflict`, nothing is written). Its first sample is placed on
//!   the replay from the wall clock at which the replay was at instant 0 ([`replay_start_ms`]).
//! - A replay recording that cannot be saved is not lost: it stays pending in the runtime for
//!   `narration_retry` (into the note's current path) or `narration_discard`, and a copy of
//!   its `audio.opus` is written to [`backup_dir`] (local to this PC, outside the library),
//!   removed once the narration is saved.
//! - A recording in live mode is in note time: the watcher also notes which page is shown; at
//!   stop the clip is cut per page ([`split_live_recording`]), each piece placed from its
//!   page's first stroke, merged with the page's narration and handed to the live hub, which
//!   writes it with the page (the hub is the only writer of live pages).
//! - A recording while writing in the editor (M17, `docs/design/paper-projection-narration.md`
//!   §3.2–3.3) is in note time: its first sample is placed from the wall clock at which note time
//!   was 0, the editor's clock given at stop ([`replay_start_ms`]). Its sound waits for the note:
//!   at stop it is encoded and **staged** in the runtime under a key (one at a time, a newer one
//!   replacing it), with a backup copy in [`backup_dir`], until `save_note` writes it with the
//!   note in one save (`notes::save_note_in`) or the editor drops it (`narration_drop_staged`).
//!   A crash before the save leaves the backup copy.
//! - Every recording is also written to the backup folder while it runs ([`kept`]): its file goes once
//!   the sound is in its notes, or dropped by the user. Whatever ends Ardoise before that leaves it,
//!   and the library announces it ([`kept::left_behind`]).
//! - From the start of a recording until its sound has reached its notes, [`SoundActivity`] says so:
//!   the end of the Windows session is held back (`session_end.rs`), and a new live session waits for
//!   the sound of the one before.
//! - With `--simulated-microphone` ([`simulated`]) every capture records a synthetic voice: the
//!   PC's own microphones are neither opened nor listed.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use ardoise_core::fsutil;
use ardoise_core::library::{FileStamp, Library, LibraryError};
use ardoise_core::note::Note;
use ardoise_media::microphone::{CaptureStatus, Level, Recorder, list_input_devices};
use ardoise_media::replay::{MAX_SPEED, MIN_SPEED, ReplayOptions};
use ardoise_media::{
    AudioClip, MediaError, NARRATION_SAMPLE_RATE, Narration, NarrationBase, NarrationHeader,
    encode_narration, narration_header,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::AppContext;
use crate::commands::{AppState, CommandError, CommandResult, store, update};
use crate::library::{library_error, library_of, now_ms, path_text};
use crate::live::model::wall_now_ms;
use crate::live::{LiveError, LiveHub, LiveRuntime, NARRATION_NOT_KEPT, PagePosition};
use crate::video::{INVALID_VIDEO_SETTINGS, duration_ms};

pub mod kept;
pub mod simulated;

use self::kept::{KEEP_INTERVAL, Keeper, KeptRecording, KeptSound, Label, Origin, Recording};

/// No microphone matches the one asked for (unplugged).
pub const MICROPHONE_NOT_FOUND: &str = "microphoneNotFound";
/// The microphone delivers only digital silence: Windows blocks desktop apps from using it
/// (Settings > Privacy & security > Microphone), or a hardware mute.
pub const MICROPHONE_SILENT: &str = "microphoneSilent";
/// Opening, reading or encoding the recording failed.
pub const MICROPHONE_FAILED: &str = "microphoneFailed";
/// This PC has no microphone at all.
pub const NO_MICROPHONE: &str = "noMicrophone";
/// A recording already runs.
pub const NARRATION_BUSY: &str = "narrationBusy";
/// Nothing is being recorded.
pub const NO_RECORDING: &str = "noRecording";
/// The recording captured nothing.
pub const EMPTY_RECORDING: &str = "emptyRecording";
/// The note has no narration.
pub const NO_NARRATION: &str = "noNarration";
/// No replay narration waits to be saved again.
pub const NO_PENDING_NARRATION: &str = "noPendingNarration";
/// The sound of a writing recording is no longer kept under that key (dropped, replaced by a
/// newer one, or the app was restarted): its backup copy may remain.
pub const NO_STAGED_NARRATION: &str = "noStagedNarration";
/// No page of the live session has ink: the sound joined no note, and its file (the message) stays.
pub const NARRATION_NO_PAGE: &str = "narrationNoPage";
/// Pages of the live session without ink were shown for long: their sound joined no note, and the
/// file of the recording (the message) stays.
pub const NARRATION_PARTLY_KEPT: &str = "narrationPartlyKept";
/// Some of the sound joined no note, and the disk only took the beginning of the recording: its file
/// (the message) stays.
pub const NARRATION_KEPT_IN_PART: &str = "narrationKeptInPart";
/// The live session of a recording was replaced by another: the sound stays in its file.
pub const NARRATION_SESSION_GONE: &str = "narrationSessionGone";
/// A sound left behind could not be shown or removed.
pub const KEPT_RECORDING_FAILED: &str = "keptRecordingFailed";

/// Note time left between what a note holds and a writing recording (§3.2: `WRITING_GAP_MS` of
/// `lib/editor/writing-clock.ts`), the value of live mode's resume gap.
pub const WRITING_GAP_MS: u32 = crate::live::resume::RESUME_GAP_MS;

/// How often the watcher of a recording looks at the audio received and the page shown.
pub const WATCH_INTERVAL: Duration = Duration::from_millis(50);

/// Longest note file stem kept in the name of a backup copy, in characters.
const BACKUP_STEM_CHARS: usize = 150;

/// `Microphone` in `video.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Microphone {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// `NarrationTarget` in `video.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NarrationTarget {
    /// The note at `path` replayed in the editor with these options, from `start_ms`.
    Replay {
        path: String,
        speed: f64,
        max_pause_ms: Option<f64>,
        start_ms: f64,
    },
    /// The pages of live mode.
    Live,
    /// Narration recorded while writing in the editor, in note time (M17), for the note at `path`
    /// (which must exist): staged at stop, written by the note's next save.
    Writing { path: String },
}

/// `NarrationStatus.state` in `video.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NarrationState {
    Idle,
    Monitoring,
    Recording,
}

/// `CaptureState` in `video.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureState {
    Waiting,
    NoData,
    Receiving,
    Silent,
    Failed,
    /// The recording reached the longest narration a note reads back: it stopped by itself, and
    /// what it recorded is saved by the stop.
    Full,
}

/// Peak and RMS of the last 50 ms, linear 0..=1.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct LevelState {
    pub peak: f32,
    pub rms: f32,
}

/// `NarrationStatus` in `video.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrationStatus {
    pub state: NarrationState,
    pub capture: Option<CaptureState>,
    pub level: LevelState,
    pub elapsed_ms: u64,
    pub device: Option<String>,
    pub failure: Option<String>,
    /// A replay narration that could not be saved waits for `narration_retry`.
    pub pending: bool,
    /// A stopped recording is on its way to its notes (encoding a long one takes a while).
    pub saving: bool,
    /// The name (file stem) of the note that narration was made for; absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_from: Option<String>,
}

impl NarrationStatus {
    /// Nothing is captured.
    pub fn idle() -> Self {
        Self {
            state: NarrationState::Idle,
            capture: None,
            level: LevelState::default(),
            elapsed_ms: 0,
            device: None,
            failure: None,
            pending: false,
            saving: false,
            pending_from: None,
        }
    }
}

/// `NarrationSaved` in `video.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrationSaved {
    /// Replay target: the note's new stamp. Live and writing targets: `None`.
    pub stamp: Option<FileStamp>,
    pub duration_ms: u64,
    /// Notes or pages that got the narration.
    pub pages: usize,
    /// Writing target (M17): the key of the sound kept in memory until the note is saved
    /// (`save_note`'s `narration_key`); absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staged: Option<String>,
    /// Live target: the file the whole recording stays in, when no page took the sound (none has
    /// ink), or not all of it (`left_out_ms`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept: Option<String>,
    /// With `kept`: how much of the recording the file has, from its beginning, when the disk did not
    /// take all of it; absent when it is whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_ms: Option<u64>,
    /// Live target, when pages took some of the sound: how much of it was said while pages without
    /// ink were shown, which no note has; absent when it is too short to matter
    /// ([`LEFT_OUT_MAX`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_out_ms: Option<u64>,
}

/// The sound of pages without ink that may go without a word: a page opened, and nothing more.
pub const LEFT_OUT_MAX: Duration = Duration::from_secs(5);

/// `NarrationInfo.base` in `video.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BaseName {
    Replay,
    Note,
}

/// `NarrationInfo` in `video.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrationInfo {
    pub duration_ms: u64,
    pub base: BaseName,
    pub speed: f64,
    pub max_pause_ms: Option<u64>,
    pub start_ms: i64,
}

impl NarrationInfo {
    pub fn of(header: &NarrationHeader) -> Self {
        Self {
            duration_ms: duration_ms(header.duration),
            base: match header.base {
                NarrationBase::Replay => BaseName::Replay,
                NarrationBase::Note => BaseName::Note,
            },
            speed: header.options.speed,
            max_pause_ms: header.options.max_pause.map(duration_ms),
            start_ms: header.start_ms,
        }
    }
}

// --- Errors -------------------------------------------------------------------------------------

/// Error for the interface from the microphone or the narration's encoding.
pub(crate) fn narration_error(error: MediaError) -> CommandError {
    let code = match &error {
        MediaError::MicrophoneNotFound(_) => MICROPHONE_NOT_FOUND,
        MediaError::MicrophoneSilent => MICROPHONE_SILENT,
        _ => MICROPHONE_FAILED,
    };
    CommandError::new(code, error)
}

/// Error of a capture that could not start; `no_device` says that the PC has no microphone at
/// all (the system's default was asked for and none exists).
pub fn start_error(error: MediaError, no_device: bool) -> CommandError {
    match error {
        MediaError::Microphone { .. } if no_device => CommandError::new(NO_MICROPHONE, error),
        other => narration_error(other),
    }
}

/// Whether the PC has no input device at all (a listing failure says nothing).
fn has_no_microphone() -> bool {
    list_input_devices().is_ok_and(|devices| devices.is_empty())
}

fn busy() -> CommandError {
    CommandError::new(NARRATION_BUSY, "a narration is being recorded")
}

/// A note's narration that cannot be read: the file is damaged.
pub(crate) fn damaged(error: MediaError) -> CommandError {
    CommandError::new(
        "noteDamaged",
        format!("its narration (audio.opus) cannot be read: {error}"),
    )
}

// --- Status -------------------------------------------------------------------------------------

/// The interface's state of a capture, with the detail of a failure.
pub fn capture_state(status: &CaptureStatus) -> (CaptureState, Option<String>) {
    match status {
        CaptureStatus::Waiting => (CaptureState::Waiting, None),
        CaptureStatus::NoData => (CaptureState::NoData, None),
        CaptureStatus::Receiving => (CaptureState::Receiving, None),
        CaptureStatus::Silent => (CaptureState::Silent, None),
        CaptureStatus::Failed(message) => (CaptureState::Failed, Some(message.clone())),
        CaptureStatus::Full => (CaptureState::Full, None),
    }
}

/// A level within 0..=1 (0 for anything else).
pub fn level_state(level: Level) -> LevelState {
    let clean = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    LevelState {
        peak: clean(level.peak),
        rms: clean(level.rms),
    }
}

// --- What the watcher sees: the clock of the first sample, the pages shown ----------------------

/// From audio position `at` on, page `page` (0-based) was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageChange {
    pub at: Duration,
    pub page: usize,
}

/// What the watcher saw during a recording.
#[derive(Debug, Clone, PartialEq)]
pub struct PageLog {
    /// The page shown from the start, then each change; positions strictly increase (live
    /// mode only).
    pub changes: Vec<PageChange>,
    /// Smallest "wall clock − audio received" seen (Unix ms): the wall clock of the first
    /// sample, give or take the delivery delay of the audio (the smallest is the best bound).
    pub anchor_ms: Option<f64>,
}

impl PageLog {
    /// A recording that begins on page `page`.
    pub fn new(page: usize) -> Self {
        Self {
            changes: vec![PageChange {
                at: Duration::ZERO,
                page,
            }],
            anchor_ms: None,
        }
    }

    /// At wall clock `wall_ms` (Unix ms), `audio` had been received and page `page` was shown
    /// (`None`: not known, nothing changes).
    pub fn observe(&mut self, wall_ms: f64, audio: Duration, page: Option<usize>) {
        if !audio.is_zero() && wall_ms.is_finite() {
            let anchor = wall_ms - audio.as_secs_f64() * 1000.0;
            self.anchor_ms = Some(self.anchor_ms.map_or(anchor, |a| a.min(anchor)));
        }
        let Some(page) = page else {
            return;
        };
        match self.changes.last_mut() {
            Some(last) if last.page == page => {}
            // Several changes before any new audio: the last one counts.
            Some(last) if last.at >= audio => {
                last.page = page;
                // Back to the page shown before: no change at all.
                let len = self.changes.len();
                if len >= 2 && self.changes[len - 2].page == page {
                    self.changes.pop();
                }
            }
            _ => self.changes.push(PageChange { at: audio, page }),
        }
    }

    /// Wall clock of the first sample: the anchor, else `fallback_ms` (no audio was seen).
    pub fn wall_start_ms(&self, fallback_ms: f64) -> f64 {
        self.anchor_ms.unwrap_or(fallback_ms)
    }
}

/// Frame of a 48 kHz clip at `at`, at most `frames`.
fn frame_at(at: Duration, frames: usize) -> usize {
    let rate = u128::from(NARRATION_SAMPLE_RATE);
    let frame = (at.as_nanos() * rate + 500_000_000) / 1_000_000_000;
    usize::try_from(frame).unwrap_or(usize::MAX).min(frames)
}

/// A live recording taken apart ([`split_live_recording`]).
pub struct LivePieces {
    /// Each piece with its page, in order.
    pub pieces: Vec<(usize, Narration)>,
    /// The sound in none of them: said while a page without any stroke was shown.
    pub left_out: Duration,
}

/// Cuts a live recording per page: each stretch between two page changes goes to the page
/// shown then, in note time (base `Note`, speed 1, no trimming) with `start_ms` = wall clock of
/// its first sample − the page's time origin (`origins[page]`: its first stroke, Unix ms; on a
/// resumed sheet, the origin that makes the time since the resume follow what the note holds).
/// `wall_start_ms` is the wall clock of the clip's first sample. Pieces of pages without any
/// stroke (`None`, or unknown pages) and empty pieces are left out, and their length told. A page
/// shown several times gets several pieces, in order.
///
/// The clip is taken apart, not copied: the pieces are cut off its end one by one (its buffer
/// shrinking as they go) and the first piece keeps the buffer itself.
pub fn split_live_recording(
    clip: AudioClip,
    changes: &[PageChange],
    wall_start_ms: f64,
    origins: &[Option<i64>],
) -> LivePieces {
    let channels = usize::from(clip.channels.max(1));
    let frames = clip.samples.len() / channels;
    // The pieces kept: page, first and end frames, start in note time.
    let mut cuts = Vec::new();
    for (i, change) in changes.iter().enumerate() {
        let start = frame_at(change.at, frames);
        let end = changes
            .get(i + 1)
            .map_or(frames, |next| frame_at(next.at, frames));
        if end <= start {
            continue;
        }
        let Some(Some(origin)) = origins.get(change.page) else {
            continue;
        };
        let offset_ms = start as f64 * 1000.0 / f64::from(NARRATION_SAMPLE_RATE);
        let wall = (wall_start_ms + offset_ms).round();
        // Unix milliseconds: well within `i64`.
        let start_ms = (wall as i64).saturating_sub(*origin);
        cuts.push((change.page, start, end, start_ms));
    }
    let taken: usize = cuts.iter().map(|(_, start, end, _)| end - start).sum();
    let left_out = (frames - taken) as u64 * 1_000_000_000 / u64::from(NARRATION_SAMPLE_RATE);
    let mut samples = clip.samples;
    let mut pieces = Vec::with_capacity(cuts.len());
    for &(page, start, end, start_ms) in cuts.iter().rev() {
        // The cuts are in order and within the clip: `start < end <= samples.len()`.
        samples.truncate(end * channels);
        let piece = if start == 0 {
            std::mem::take(&mut samples)
        } else {
            let piece = samples.split_off(start * channels);
            // Gives the piece's room back (usually in place, without copying).
            samples.shrink_to_fit();
            piece
        };
        pieces.push((
            page,
            Narration {
                clip: AudioClip {
                    channels: clip.channels,
                    samples: piece,
                },
                base: NarrationBase::Note,
                options: ReplayOptions::default(),
                start_ms,
            },
        ));
    }
    pieces.reverse();
    LivePieces {
        pieces,
        left_out: Duration::from_nanos(left_out),
    }
}

/// The pieces of each page merged into one narration, pages in the order they first appear
/// (the pieces are moved, and a page's later piece is appended to its earlier one in place). A page
/// left for so long that one track cannot hold its pieces at their instants keeps them apart: each
/// goes to the hub in turn, which loses neither ([`LiveHub::attach_narration`]).
pub fn merge_by_page(pieces: Vec<(usize, Narration)>) -> Vec<(usize, Narration)> {
    let mut merged: Vec<(usize, Narration)> = Vec::new();
    for (page, piece) in pieces {
        match merged.iter().rposition(|(p, _)| *p == page) {
            Some(index) if merged[index].1.fits_with(&piece) => {
                let (_, earlier) = merged.remove(index);
                merged.insert(index, (page, earlier.merge(piece)));
            }
            _ => merged.push((page, piece)),
        }
    }
    merged
}

/// The watcher's loop: every `interval` until `stop`, notes the audio received and the page of
/// `session` shown (one last look after `stop`).
pub fn watch_pages(
    stop: &AtomicBool,
    interval: Duration,
    session: u64,
    first_page: usize,
    audio: &dyn Fn() -> Duration,
    position: &dyn Fn() -> Option<PagePosition>,
    wall_ms: &dyn Fn() -> f64,
) -> PageLog {
    let mut log = PageLog::new(first_page);
    loop {
        let stopping = stop.load(Ordering::Acquire);
        let page = position().filter(|p| p.session == session).map(|p| p.page);
        let received = audio();
        log.observe(wall_ms(), received, page);
        if stopping {
            return log;
        }
        std::thread::sleep(interval);
    }
}

/// How the watcher reads the page shown (`None` outside live mode).
type PositionFn = Arc<dyn Fn() -> Option<PagePosition> + Send + Sync>;

/// The watcher of a recording (see [`watch_pages`]).
struct Watch {
    first_page: usize,
    /// Wall clock when the recording started (Unix ms), if no audio is ever seen.
    started_ms: f64,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<PageLog>>,
}

impl Watch {
    /// Starts watching `recorder` and the page of `session` that `position` reads.
    fn spawn(
        recorder: &Arc<Box<dyn Source>>,
        session: u64,
        first_page: usize,
        position: PositionFn,
    ) -> CommandResult<Watch> {
        let stop = Arc::new(AtomicBool::new(false));
        let started_ms = wall_now_ms();
        let thread = {
            let (stop, recorder) = (Arc::clone(&stop), Arc::clone(recorder));
            std::thread::Builder::new()
                .name("narration-watch".into())
                .spawn(move || {
                    watch_pages(
                        &stop,
                        WATCH_INTERVAL,
                        session,
                        first_page,
                        &|| recorder.elapsed(),
                        &*position,
                        &wall_now_ms,
                    )
                })
                .map_err(|error| CommandError::new(MICROPHONE_FAILED, error))?
        };
        Ok(Watch {
            first_page,
            started_ms,
            stop,
            thread: Some(thread),
        })
    }

    /// Stops the watcher and returns what it saw, with the wall clock of the first sample.
    fn finish(&mut self) -> (PageLog, f64) {
        self.stop.store(true, Ordering::Release);
        let log = self
            .thread
            .take()
            .and_then(|thread| thread.join().ok())
            .unwrap_or_else(|| PageLog::new(self.first_page));
        let wall_start_ms = log.wall_start_ms(self.started_ms);
        (log, wall_start_ms)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// --- The capture of the app ---------------------------------------------------------------------

/// A microphone capture as the runtime uses it: a [`Recorder`], or a stand-in in the tests.
pub trait Source: Send + Sync {
    fn device_name(&self) -> &str;
    fn level(&self) -> Level;
    /// Audio received so far.
    fn elapsed(&self) -> Duration;
    fn status(&self) -> CaptureStatus;
    /// What was recorded from sample `from` on (48 kHz, mono), at most `max` samples
    /// ([`Recorder::recorded`]).
    fn recorded(&self, from: usize, max: usize) -> Vec<i16>;
    /// Stops the capture and returns what it recorded.
    fn stop(self: Box<Self>) -> Result<AudioClip, MediaError>;
}

impl Source for Recorder {
    fn device_name(&self) -> &str {
        Recorder::device_name(self)
    }

    fn level(&self) -> Level {
        Recorder::level(self)
    }

    fn elapsed(&self) -> Duration {
        Recorder::elapsed(self)
    }

    fn status(&self) -> CaptureStatus {
        Recorder::status(self)
    }

    fn recorded(&self, from: usize, max: usize) -> Vec<i16> {
        Recorder::recorded(self, from, max)
    }

    fn stop(self: Box<Self>) -> Result<AudioClip, MediaError> {
        Recorder::stop(*self)
    }
}

/// Opens a microphone (`None`: the system's default); `record` keeps the audio, else only the
/// level is measured.
pub type Opener = dyn Fn(Option<&str>, bool) -> CommandResult<Box<dyn Source>> + Send + Sync;

/// Lists the microphones an [`Opener`] can open.
pub type Lister = dyn Fn() -> CommandResult<Vec<Microphone>> + Send + Sync;

/// The microphones of this PC, the system's default marked.
fn system_microphones() -> CommandResult<Vec<Microphone>> {
    let devices = list_input_devices().map_err(narration_error)?;
    Ok(devices
        .into_iter()
        .map(|device| Microphone {
            id: device.id,
            name: device.name,
            is_default: device.is_default,
        })
        .collect())
}

/// Opens a microphone of this PC.
fn open_microphone(device: Option<&str>, record: bool) -> CommandResult<Box<dyn Source>> {
    let opened = if record {
        Recorder::start(device)
    } else {
        Recorder::monitor(device)
    };
    match opened {
        Ok(recorder) => Ok(Box::new(recorder)),
        Err(error) => Err(start_error(error, device.is_none() && has_no_microphone())),
    }
}

/// Where a replay recording goes.
#[derive(Debug, Clone)]
struct ReplayTarget {
    library: Library,
    path: PathBuf,
    options: ReplayOptions,
    start_ms: i64,
}

/// The note a writing recording is made for (its sound is staged at stop, not written).
#[derive(Debug, Clone)]
struct WritingTarget {
    library: Library,
    path: PathBuf,
}

enum Purpose {
    Monitor,
    Replay { target: ReplayTarget, watch: Watch },
    Live { session: u64, watch: Watch },
    Writing { target: WritingTarget, watch: Watch },
}

struct Capture {
    /// Shared with the watcher, which reads the audio position, and the keeper, which reads the
    /// samples.
    recorder: Arc<Box<dyn Source>>,
    purpose: Purpose,
    /// What writes the recording to the disk, and says that it runs; none for a monitor.
    keeping: Option<(Keeper, SoundGuard)>,
}

/// What a stopped capture leaves.
struct StoppedCapture {
    purpose: Stopped,
    clip: Result<AudioClip, MediaError>,
    /// The recording as it is on the disk, without its last seconds; none for a monitor.
    recording: Option<Recording>,
    /// Held until the sound is settled.
    guard: Option<SoundGuard>,
}

/// A stopped capture whose recording is on the disk, as much of it as there is room for.
struct WholeCapture {
    purpose: Stopped,
    clip: Result<AudioClip, MediaError>,
    on_disk: OnDisk,
    guard: Option<SoundGuard>,
}

/// A recording on the disk: what it is, and its file when it has one.
struct OnDisk {
    label: Label,
    file: Option<KeptSound>,
}

impl StoppedCapture {
    /// Writes all of the recording to the disk before anything else is done with it: encoding a long
    /// one takes minutes, during which Ardoise may be closed or killed. An empty or silent recording
    /// has no file, whatever was written goes.
    fn whole(self) -> WholeCapture {
        let Self {
            purpose,
            clip,
            recording,
            guard,
        } = self;
        let label = recording.as_ref().map_or_else(
            || Label::now(Origin::Live, None),
            |recording| recording.label().clone(),
        );
        let file = recording.and_then(|recording| match &clip {
            Ok(clip) if !clip.samples.is_empty() => recording.complete(clip),
            Ok(_) | Err(MediaError::MicrophoneSilent) => {
                recording.discard();
                None
            }
            Err(_) => recording.stop(),
        });
        WholeCapture {
            purpose,
            clip,
            on_disk: OnDisk { label, file },
            guard,
        }
    }

    /// Lets go of the recording: the user does not want it.
    fn discard(self) {
        if let Some(recording) = self.recording {
            recording.discard();
        }
    }
}

/// What a stopped capture was for, with the wall clock (Unix ms) of its first sample.
enum Stopped {
    Monitor,
    Replay {
        target: ReplayTarget,
        wall_start_ms: f64,
    },
    Live {
        session: u64,
        log: PageLog,
        wall_start_ms: f64,
    },
    Writing {
        target: WritingTarget,
        wall_start_ms: f64,
    },
}

impl Capture {
    fn is_recording(&self) -> bool {
        !matches!(self.purpose, Purpose::Monitor)
    }

    fn is_live(&self) -> bool {
        matches!(self.purpose, Purpose::Live { .. })
    }

    /// Stops the watcher and the keeper, then the recorder.
    fn stop(self) -> StoppedCapture {
        let Capture {
            recorder,
            purpose,
            keeping,
        } = self;
        let stopped = match purpose {
            Purpose::Monitor => Stopped::Monitor,
            Purpose::Replay { target, mut watch } => Stopped::Replay {
                target,
                wall_start_ms: watch.finish().1,
            },
            Purpose::Live { session, mut watch } => {
                let (log, wall_start_ms) = watch.finish();
                Stopped::Live {
                    session,
                    log,
                    wall_start_ms,
                }
            }
            Purpose::Writing { target, mut watch } => Stopped::Writing {
                target,
                wall_start_ms: watch.finish().1,
            },
        };
        let (recording, guard) = match keeping {
            Some((keeper, guard)) => (keeper.finish(), Some(guard)),
            None => (None, None),
        };
        // The watcher and the keeper have ended: this is the last reference.
        let clip = match Arc::try_unwrap(recorder) {
            Ok(recorder) => recorder.stop(),
            Err(_) => Err(MediaError::Microphone {
                step: "stopping the recording",
                message: "the recording is still in use".into(),
            }),
        };
        StoppedCapture {
            purpose: stopped,
            clip,
            recording,
            guard,
        }
    }
}

/// How many recordings run, and how many are stopped but not in their notes yet.
#[derive(Default)]
struct SoundCounts {
    running: usize,
    settling: usize,
}

/// Whether a sound exists that is not in its notes yet: shared with `session_end.rs`, which reads it
/// without a lock.
#[derive(Clone, Default)]
pub struct SoundActivity(Arc<SoundActivityInner>);

/// Called when [`SoundActivity::busy`] changes.
pub type SoundWatch = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct SoundActivityInner {
    counts: Mutex<SoundCounts>,
    settled: Condvar,
    busy: AtomicBool,
    watch: OnceLock<SoundWatch>,
}

impl SoundActivity {
    /// A recording runs, or its sound is on its way to its notes.
    pub fn busy(&self) -> bool {
        self.0.busy.load(Ordering::SeqCst)
    }

    /// Calls `watch` when [`Self::busy`] changes (once for the program; it must not wait).
    pub fn watch(&self, watch: SoundWatch) {
        let _ = self.0.watch.set(watch);
    }

    /// Whether a stopped recording is on its way to its notes.
    fn settling(&self) -> bool {
        self.counts().settling > 0
    }

    fn counts(&self) -> MutexGuard<'_, SoundCounts> {
        self.0.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut SoundCounts)) {
        let changed = {
            let mut counts = self.counts();
            change(&mut counts);
            let busy = counts.running + counts.settling > 0;
            self.0.busy.swap(busy, Ordering::SeqCst) != busy
        };
        self.0.settled.notify_all();
        if changed && let Some(watch) = self.0.watch.get() {
            watch();
        }
    }

    /// A recording begins.
    pub(crate) fn begin(&self) -> SoundGuard {
        self.change(|counts| counts.running += 1);
        SoundGuard {
            activity: self.clone(),
            settling: false,
        }
    }

    /// Waits until no stopped recording is on its way to its notes. Whether there was one.
    fn wait_settled(&self) -> bool {
        let mut counts = self.counts();
        let waited = counts.settling > 0;
        while counts.settling > 0 {
            counts = self
                .0
                .settled
                .wait(counts)
                .unwrap_or_else(PoisonError::into_inner);
        }
        waited
    }
}

/// A recording from its start until its sound is settled: in its notes, left in its file, or dropped.
pub(crate) struct SoundGuard {
    activity: SoundActivity,
    settling: bool,
}

impl SoundGuard {
    /// The recording stops.
    fn settle(&mut self) {
        if !self.settling {
            self.settling = true;
            self.activity.change(|counts| {
                counts.running -= 1;
                counts.settling += 1;
            });
        }
    }
}

impl Drop for SoundGuard {
    fn drop(&mut self) {
        let settling = self.settling;
        self.activity.change(|counts| {
            if settling {
                counts.settling -= 1;
            } else {
                counts.running -= 1;
            }
        });
    }
}

/// A replay recording that could not be saved: kept until `narration_retry` saves it,
/// `narration_discard` drops it, or a newer one replaces it.
struct Pending {
    /// The name (file stem) of the note it was made for.
    note: String,
    /// Its `audio.opus` (also what the backup copy holds).
    audio: Vec<u8>,
    duration_ms: u64,
    /// The backup copy, removed once the narration is saved; `None` when it could not be
    /// written.
    backup: Option<KeptSound>,
}

/// The sound of a writing recording, waiting for the save of its note (`save_note`'s
/// `narration_key`): dropped once saved, when the editor drops it, or when a newer one replaces it
/// (its backup copy then stays).
struct Staged {
    key: String,
    /// Its `audio.opus` (also what the backup copy holds).
    audio: Arc<[u8]>,
    /// The backup copy; `None` when it could not be written.
    backup: Option<KeptSound>,
}

/// The microphone capture of the running app (one at a time), the replay narration that waits
/// to be saved again, and the sound of a writing recording that waits for its note's save.
pub struct NarrationRuntime {
    capture: Mutex<Option<Capture>>,
    pending: Mutex<Option<Pending>>,
    staged: Mutex<Option<Staged>>,
    /// The files of live recordings handed to their pages, until these are written.
    handed: Mutex<Vec<KeptSound>>,
    sound: SoundActivity,
    open: Box<Opener>,
    list: Box<Lister>,
    /// Where the recordings under way and the copies of pending and staged narrations go.
    backup_dir: PathBuf,
    /// [`KEEP_INTERVAL`] (shorter in the tests).
    keep_interval: Duration,
    #[cfg(test)]
    free_space: kept::FreeSpace,
}

impl Default for NarrationRuntime {
    fn default() -> Self {
        Self::with_simulated_microphone(false)
    }
}

impl NarrationRuntime {
    /// The runtime of the app: with `simulated` (`--simulated-microphone`, for the journeys) it
    /// opens and lists only the simulated microphone ([`simulated::runtime`]), never the PC's.
    pub fn with_simulated_microphone(simulated: bool) -> Self {
        if simulated {
            simulated::runtime(backup_dir())
        } else {
            Self::new(Box::new(open_microphone), backup_dir())
        }
    }

    /// A runtime opening its microphones with `open` (listing those of this PC) and backing up
    /// pending and staged narrations in `backup_dir`.
    pub fn new(open: Box<Opener>, backup_dir: PathBuf) -> Self {
        Self::with_microphones(open, Box::new(system_microphones), backup_dir)
    }

    /// A runtime opening its microphones with `open` and listing them with `list`.
    pub fn with_microphones(open: Box<Opener>, list: Box<Lister>, backup_dir: PathBuf) -> Self {
        Self {
            capture: Mutex::new(None),
            pending: Mutex::new(None),
            staged: Mutex::new(None),
            handed: Mutex::new(Vec::new()),
            sound: SoundActivity::default(),
            open,
            list,
            backup_dir,
            keep_interval: KEEP_INTERVAL,
            #[cfg(test)]
            free_space: ardoise_core::fsutil::free_space,
        }
    }

    /// The same runtime, writing its recordings to the disk every `interval`.
    #[cfg(test)]
    pub fn keeping_every(mut self, interval: Duration) -> Self {
        self.keep_interval = interval;
        self
    }

    /// The same runtime, on a disk with the room that `free_space` says.
    #[cfg(test)]
    pub fn on_a_disk_with(mut self, free_space: kept::FreeSpace) -> Self {
        self.free_space = free_space;
        self
    }

    /// Whether a sound is not in its notes yet.
    pub fn activity(&self) -> SoundActivity {
        self.sound.clone()
    }

    /// Waits for the recordings stopped and not in their notes yet. Whether there was one.
    pub fn wait_settled(&self) -> bool {
        self.sound.wait_settled()
    }

    /// The microphones this runtime can open.
    pub fn microphones(&self) -> CommandResult<Vec<Microphone>> {
        (self.list)()
    }

    fn lock(&self) -> MutexGuard<'_, Option<Capture>> {
        self.capture.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_pending(&self) -> MutexGuard<'_, Option<Pending>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_staged(&self) -> MutexGuard<'_, Option<Staged>> {
        self.staged.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stages `audio`, the sound of a writing recording made for the note at `note`, after
    /// writing its backup copy (named after the note). A sound staged before goes from memory, its
    /// copy kept as a last resort: the editor may not know it (closed during a recording, then
    /// opened again), and only saving it with its note or the editor's `narration_drop_staged`
    /// removes a copy. Returns its key.
    #[cfg(test)]
    pub(crate) fn stage(&self, note: &Path, audio: Vec<u8>) -> String {
        let label = Label::now(Origin::Writing, Some(note));
        self.stage_recording(note, audio, &label, None)
    }

    /// [`Self::stage`] for the recording `label`, whose file is `recording`.
    fn stage_recording(
        &self,
        note: &Path,
        audio: Vec<u8>,
        label: &Label,
        recording: Option<KeptSound>,
    ) -> String {
        let backup = self.back_up(note, &audio, label, recording);
        match &backup {
            Some(backup) => eprintln!(
                "narration: sound kept until its note is saved, copy in {}",
                backup.path().display()
            ),
            None => eprintln!("narration: sound kept until its note is saved, in memory only"),
        }
        let key = uuid::Uuid::new_v4().to_string();
        let older = self.lock_staged().replace(Staged {
            key: key.clone(),
            audio: Arc::from(audio),
            backup,
        });
        if let Some(backup) = older.and_then(|older| older.backup) {
            eprintln!(
                "narration: an unsaved sound is no longer in memory, copy in {}",
                backup.path().display()
            );
        }
        key
    }

    /// The `audio.opus` staged under `key` (`noStagedNarration` when it is not, or no longer,
    /// there).
    pub fn staged_audio(&self, key: &str) -> CommandResult<Arc<[u8]>> {
        self.lock_staged()
            .as_ref()
            .filter(|staged| staged.key == key)
            .map(|staged| Arc::clone(&staged.audio))
            .ok_or_else(|| {
                CommandError::new(
                    NO_STAGED_NARRATION,
                    "the recorded sound is no longer in memory",
                )
            })
    }

    /// Forgets the sound staged under `key` (saved with its note, or dropped by the editor) and
    /// removes its backup copy; another key leaves the staged sound as it is.
    pub fn drop_staged(&self, key: &str) {
        let staged = {
            let mut slot = self.lock_staged();
            if slot.as_ref().is_some_and(|staged| staged.key == key) {
                slot.take()
            } else {
                None
            }
        };
        if let Some(backup) = staged.and_then(|staged| staged.backup) {
            backup.remove();
        }
    }

    /// Writes the backup copy of `audio`, the `audio.opus` made of the recording `label` for the note
    /// at `note`: it takes the place of the recording's own file (ten times larger, and without its
    /// place in the note), which stays when the copy cannot be written.
    fn back_up(
        &self,
        note: &Path,
        audio: &[u8],
        label: &Label,
        recording: Option<KeptSound>,
    ) -> Option<KeptSound> {
        match write_narration_backup(&self.backup_dir, note, audio) {
            Ok(path) => {
                let copy = KeptSound::new(path, &label.renamed(note));
                if let Some(recording) = recording {
                    recording.remove();
                }
                Some(copy)
            }
            Err(error) => {
                eprintln!("narration: no copy could be written: {error}");
                recording
            }
        }
    }

    fn lock_handed(&self) -> MutexGuard<'_, Vec<KeptSound>> {
        self.handed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pages of live mode are all written: the sounds handed to them need no file any more.
    pub fn pages_written(&self) {
        let written = std::mem::take(&mut *self.lock_handed());
        for sound in written {
            sound.remove();
        }
    }

    /// Whether the file of a live recording waits for its pages to be written.
    pub fn waits_for_pages(&self) -> bool {
        !self.lock_handed().is_empty()
    }

    /// Whether a sound is staged.
    #[cfg(test)]
    pub fn has_staged(&self) -> bool {
        self.lock_staged().is_some()
    }

    /// Takes the capture under way (`only_live`: only a live recording).
    fn take(&self, only_live: bool) -> Option<Capture> {
        let mut slot = self.lock();
        if only_live && !slot.as_ref().is_some_and(Capture::is_live) {
            return None;
        }
        let mut capture = slot.take()?;
        // Under the capture's lock: no moment at which the recording neither runs nor is settling.
        if let Some((_, guard)) = &mut capture.keeping {
            guard.settle();
        }
        Some(capture)
    }

    /// Whether a live recording runs.
    #[cfg(test)]
    pub fn is_recording_live(&self) -> bool {
        self.lock().as_ref().is_some_and(Capture::is_live)
    }

    /// Whether a replay narration waits to be saved again.
    #[cfg(test)]
    pub fn has_pending(&self) -> bool {
        self.lock_pending().is_some()
    }

    /// Keeps a replay narration that could not be saved into the note at `note` (replacing
    /// any older one, whose backup copy stays on disk), after writing its backup copy
    /// ([`Self::back_up`]).
    fn keep_pending(
        &self,
        note: &Path,
        audio: Vec<u8>,
        duration_ms: u64,
        label: &Label,
        recording: Option<KeptSound>,
    ) {
        let backup = self.back_up(note, &audio, label, recording);
        match &backup {
            Some(backup) => eprintln!(
                "narration: kept unsaved, copy in {}",
                backup.path().display()
            ),
            None => eprintln!("narration: kept unsaved, in memory only"),
        }
        *self.lock_pending() = Some(Pending {
            note: note
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
            audio,
            duration_ms,
            backup,
        });
    }

    fn take_pending(&self) -> Option<Pending> {
        self.lock_pending().take()
    }

    /// Puts back a pending narration that could not be saved again, unless a newer one took
    /// its place meanwhile.
    fn restore_pending(&self, pending: Pending) {
        let mut slot = self.lock_pending();
        if slot.is_none() {
            *slot = Some(pending);
        }
    }

    /// What the capture under way is doing.
    pub fn status(&self) -> NarrationStatus {
        let pending_from = self.lock_pending().as_ref().map(|p| p.note.clone());
        let pending = pending_from.is_some();
        let saving = self.sound.settling();
        let slot = self.lock();
        let Some(capture) = slot.as_ref() else {
            return NarrationStatus {
                pending,
                saving,
                pending_from,
                ..NarrationStatus::idle()
            };
        };
        let recorder = &capture.recorder;
        let (state, failure) = capture_state(&recorder.status());
        NarrationStatus {
            state: if capture.is_recording() {
                NarrationState::Recording
            } else {
                NarrationState::Monitoring
            },
            capture: Some(state),
            level: level_state(recorder.level()),
            elapsed_ms: duration_ms(recorder.elapsed()),
            device: Some(recorder.device_name().to_owned()),
            failure,
            pending,
            saving,
            pending_from,
        }
    }
}

/// A device id from the interface: `None` (or empty) for the system's default.
fn device_of(device: Option<&str>) -> Option<&str> {
    device.map(str::trim).filter(|d| !d.is_empty())
}

/// Starts the level meter (replacing a monitor; refused while recording).
pub fn monitor_in(runtime: &NarrationRuntime, device: Option<&str>) -> CommandResult<()> {
    let mut slot = runtime.lock();
    if slot.as_ref().is_some_and(Capture::is_recording) {
        return Err(busy());
    }
    // The previous monitor stops before the device is opened again.
    *slot = None;
    let recorder = (runtime.open)(device_of(device), false)?;
    *slot = Some(Capture {
        recorder: Arc::new(recorder),
        purpose: Purpose::Monitor,
        keeping: None,
    });
    Ok(())
}

/// Stops the level meter; a recording under way goes on untouched.
pub fn monitor_stop_in(runtime: &NarrationRuntime) {
    let monitor = {
        let mut slot = runtime.lock();
        if slot.as_ref().is_some_and(|capture| !capture.is_recording()) {
            slot.take()
        } else {
            None
        }
    };
    // The device closes outside the lock.
    drop(monitor);
}

/// The replay options of a target from the interface (`invalidVideoSettings` when out of
/// range).
pub fn target_options(speed: f64, max_pause_ms: Option<f64>) -> CommandResult<ReplayOptions> {
    if !(MIN_SPEED..=MAX_SPEED).contains(&speed) {
        return Err(CommandError::new(
            INVALID_VIDEO_SETTINGS,
            format!("speed {speed} (from {MIN_SPEED} to {MAX_SPEED})"),
        ));
    }
    let max_pause = match max_pause_ms {
        None => None,
        Some(ms) if ms.is_finite() && ms >= 0.0 => Some(
            Duration::try_from_secs_f64(ms / 1000.0)
                .map_err(|error| CommandError::new(INVALID_VIDEO_SETTINGS, error))?,
        ),
        Some(ms) => {
            return Err(CommandError::new(
                INVALID_VIDEO_SETTINGS,
                format!("longest pause {ms} ms"),
            ));
        }
    };
    Ok(ReplayOptions { speed, max_pause })
}

/// Largest time in milliseconds taken from the interface (an instant or a Unix time).
const MAX_INTERFACE_MS: f64 = 1e15;

/// A replay instant from the interface, in whole milliseconds.
fn target_start(start_ms: f64) -> CommandResult<i64> {
    if start_ms.is_finite() && start_ms.abs() < MAX_INTERFACE_MS {
        Ok(start_ms.round() as i64)
    } else {
        Err(CommandError::new(
            INVALID_VIDEO_SETTINGS,
            format!("replay instant {start_ms} ms"),
        ))
    }
}

/// The wall clock (Unix ms) at which the replay was at instant 0, from the interface.
fn replay_clock(started_at_ms: f64) -> CommandResult<f64> {
    if started_at_ms.is_finite() && started_at_ms.abs() < MAX_INTERFACE_MS {
        Ok(started_at_ms)
    } else {
        Err(CommandError::new(
            INVALID_VIDEO_SETTINGS,
            format!("replay start {started_at_ms} ms"),
        ))
    }
}

/// Replay instant (ms) of the first sample of a replay recording: its wall clock less the wall
/// clock at which the replay was at instant 0 and playing (replay time runs at wall-clock
/// speed, whatever the replay's speed). Both are Unix milliseconds checked by
/// [`replay_clock`]: the difference fits in `i64`. A writing recording is placed in note time
/// the same way, from the wall clock at which note time was 0 (§3.2): note time runs at wall-clock
/// speed while the editor's strokes follow the sound.
pub fn replay_start_ms(first_sample_wall_ms: f64, replay_started_at_ms: f64) -> i64 {
    (first_sample_wall_ms - replay_started_at_ms).round() as i64
}

/// The note file a replay recording goes to: a note of `library` that exists.
fn replay_target(
    library: Library,
    path: &str,
    speed: f64,
    max_pause_ms: Option<f64>,
    start_ms: f64,
) -> CommandResult<ReplayTarget> {
    let options = target_options(speed, max_pause_ms)?;
    let start_ms = target_start(start_ms)?;
    let path = existing_note(&library, path)?;
    Ok(ReplayTarget {
        library,
        path,
        options,
        start_ms,
    })
}

/// The file of the note at `path`, a note of `library` that exists.
fn existing_note(library: &Library, path: &str) -> CommandResult<PathBuf> {
    let path = library.note_path(Path::new(path)).map_err(library_error)?;
    if !path.is_file() {
        return Err(library_error(LibraryError::NotFound { path }));
    }
    Ok(path)
}

/// The note a writing recording is made for: a note of `library` that exists.
fn writing_target(library: Library, path: &str) -> CommandResult<WritingTarget> {
    let path = existing_note(&library, path)?;
    Ok(WritingTarget { library, path })
}

/// Note time at which a writing recording on `note` begins (§3.2, `writingOrigin` of the
/// editor): its last sample or page object (a text frame; a bookmark is not part of the writing),
/// hidden layers included, plus [`WRITING_GAP_MS`]; 0 without either.
fn writing_origin(note: &Note) -> i64 {
    note.strokes
        .iter()
        .flat_map(|stroke| stroke.points.iter())
        .map(|point| point.t)
        .chain(
            note.objects
                .iter()
                .filter(|object| !object.is_bookmark())
                .map(|object| object.t),
        )
        .max()
        .map_or(0, |last| i64::from(last) + i64::from(WRITING_GAP_MS))
}

/// Where the sound of a writing recording stopped without the editor's clock goes: after the
/// ink of its note as on disk ([`writing_origin`]; 0 when it cannot be read), as a commentary.
/// The editor always gives its clock; this only keeps such a sound from covering the old ink.
fn unclocked_writing_start(library: &Library, note: &Path) -> i64 {
    library
        .read(note)
        .map_or(0, |loaded| writing_origin(&loaded.file.note))
}

/// Starts recording for `target` (a monitor under way stops first; refused while recording).
/// `library` is asked for only by a replay or writing target; `hub` and `position` (how the
/// watcher reads the page shown) only by a live one.
pub fn start_in(
    runtime: &NarrationRuntime,
    device: Option<&str>,
    target: NarrationTarget,
    library: impl FnOnce() -> CommandResult<Library>,
    hub: &LiveHub,
    position: PositionFn,
) -> CommandResult<()> {
    let mut slot = runtime.lock();
    if slot.as_ref().is_some_and(Capture::is_recording) {
        return Err(busy());
    }
    enum Planned {
        Replay(ReplayTarget),
        Live(PagePosition),
        Writing(WritingTarget),
    }
    let planned = match target {
        NarrationTarget::Replay {
            path,
            speed,
            max_pause_ms,
            start_ms,
        } => Planned::Replay(replay_target(
            library()?,
            &path,
            speed,
            max_pause_ms,
            start_ms,
        )?),
        NarrationTarget::Live => match hub.page_position() {
            Some(position) if position.running => Planned::Live(position),
            _ => {
                return Err(CommandError::new(
                    "liveNotRunning",
                    "live mode is not running",
                ));
            }
        },
        NarrationTarget::Writing { path } => Planned::Writing(writing_target(library()?, &path)?),
    };
    *slot = None;
    let recorder = Arc::new((runtime.open)(device_of(device), true)?);
    // Outside live mode, the watcher only notes the clock of the first sample.
    let no_page = || -> PositionFn { Arc::new(|| None) };
    let purpose = match planned {
        Planned::Replay(target) => Purpose::Replay {
            target,
            watch: Watch::spawn(&recorder, 0, 0, no_page())?,
        },
        Planned::Live(start) => Purpose::Live {
            session: start.session,
            watch: Watch::spawn(&recorder, start.session, start.page, position)?,
        },
        Planned::Writing(target) => Purpose::Writing {
            target,
            watch: Watch::spawn(&recorder, 0, 0, no_page())?,
        },
    };
    let label = match &purpose {
        Purpose::Replay { target, .. } => Label::now(Origin::Replay, Some(&target.path)),
        Purpose::Writing { target, .. } => Label::now(Origin::Writing, Some(&target.path)),
        Purpose::Live { .. } | Purpose::Monitor => Label::now(Origin::Live, None),
    };
    let recording = Recording::new(runtime.backup_dir.clone(), label);
    #[cfg(test)]
    let recording = recording.with_free_space(runtime.free_space);
    let keeper = Keeper::spawn(&recorder, recording, runtime.keep_interval);
    *slot = Some(Capture {
        recorder,
        purpose,
        keeping: Some((keeper, runtime.sound.begin())),
    });
    Ok(())
}

/// Writes `audio` (an `audio.opus` member) into the note at `path` (replacing any narration),
/// unless the file is no longer the version of `expected` (`noteConflict`, nothing written; no
/// `expected`: checked against the version just read). Everything else in the file is kept.
/// Returns the new stamp.
pub fn save_replay_audio(
    library: &Library,
    path: &Path,
    audio: &[u8],
    expected: Option<&FileStamp>,
) -> CommandResult<FileStamp> {
    let loaded = library.read(path).map_err(library_error)?;
    if expected.is_some_and(|expected| *expected != loaded.stamp) {
        return Err(library_error(LibraryError::Conflict { path: loaded.path }));
    }
    let mut file = loaded.file;
    file.audio = Some(audio.to_vec());
    file.note.modified = now_ms().max(file.note.modified);
    library
        .save(&loaded.path, &file, &loaded.stamp)
        .map_err(library_error)
}

/// Removes the narration of the note at `path` (same checks as [`save_replay_audio`]).
/// A note without narration is left as it is.
pub fn delete_narration_in(
    library: &Library,
    path: &Path,
    expected: &FileStamp,
) -> CommandResult<FileStamp> {
    let loaded = library.read(path).map_err(library_error)?;
    if *expected != loaded.stamp {
        return Err(library_error(LibraryError::Conflict { path: loaded.path }));
    }
    if loaded.file.audio.is_none() {
        return Ok(loaded.stamp);
    }
    let mut file = loaded.file;
    file.audio = None;
    file.note.modified = now_ms().max(file.note.modified);
    library
        .save(&loaded.path, &file, &loaded.stamp)
        .map_err(library_error)
}

/// The narration stored in the note at `path`, if any, decoded (the tests compare it with what
/// the interface gets).
#[cfg(test)]
pub fn read_narration(library: &Library, path: &Path) -> CommandResult<Option<Narration>> {
    let loaded = library.read(path).map_err(library_error)?;
    loaded
        .file
        .audio
        .map(|bytes| ardoise_media::decode_narration(&bytes).map_err(damaged))
        .transpose()
}

/// What the narration of the note at `path` is, if it has one, read without decoding its
/// sound.
pub fn narration_info_in(library: &Library, path: &Path) -> CommandResult<Option<NarrationInfo>> {
    let loaded = library.read(path).map_err(library_error)?;
    loaded
        .file
        .audio
        .map(|bytes| {
            narration_header(&bytes)
                .map(|header| NarrationInfo::of(&header))
                .map_err(damaged)
        })
        .transpose()
}

/// The narration of the note at `path` as stored (`noNarration` when it has none): its Ogg Opus
/// stream, which the WebView plays itself (M10: no longer decoded to a WAV file, which took
/// 345 MB of memory per hour of sound). Its headers are checked (`noteDamaged`), its sound is
/// not decoded.
pub fn narration_opus(library: &Library, path: &Path) -> CommandResult<Vec<u8>> {
    let loaded = library.read(path).map_err(library_error)?;
    let bytes = loaded
        .file
        .audio
        .ok_or_else(|| CommandError::new(NO_NARRATION, "this note has no narration"))?;
    narration_header(&bytes).map_err(damaged)?;
    Ok(bytes)
}

/// What the pages of a live session made of a recording ([`give_to_hub`]).
pub struct Given {
    /// The pages that took their part.
    pub pages: usize,
    /// The sound of the pages without ink, which no note has.
    pub left_out: Duration,
    /// What kept a part from its page, the worst of it when there is more than one.
    pub problem: Option<LiveError>,
}

impl Given {
    /// Whether the notes have the recording: its file is not needed once they are written. A sound
    /// kept in a note of its own counts.
    fn is_whole(&self) -> bool {
        self.left_out <= LEFT_OUT_MAX
            && match self.problem {
                None => self.pages > 0,
                Some(LiveError::NarrationKeptApart { .. }) => true,
                Some(_) => false,
            }
    }
}

/// Hands the pieces of a live recording to the hub, and says what became of it. A page that cannot
/// take its piece does not stop the others (a piece that could not join its page is kept apart: the
/// error says where).
pub fn give_to_hub(
    hub: &LiveHub,
    session: u64,
    log: &PageLog,
    wall_start_ms: f64,
    clip: AudioClip,
) -> Given {
    let mut given = Given {
        pages: 0,
        left_out: Duration::ZERO,
        problem: None,
    };
    let Some(origins) = hub.page_origins(session) else {
        given.left_out = clip.duration();
        given.problem = Some(LiveError::NarrationSessionGone);
        return given;
    };
    let LivePieces { pieces, left_out } =
        split_live_recording(clip, &log.changes, wall_start_ms, &origins);
    given.left_out = left_out;
    for (page, narration) in merge_by_page(pieces) {
        let duration = narration.clip.duration();
        match hub.attach_narration(session, page, narration) {
            Ok(true) => given.pages += 1,
            Ok(false) => given.left_out += duration,
            // A sound kept in a note of its own is told only when none is worse off.
            Err(error) => match &given.problem {
                Some(known) if !matches!(known, LiveError::NarrationKeptApart { .. }) => {}
                Some(_) if matches!(error, LiveError::NarrationKeptApart { .. }) => {}
                _ => given.problem = Some(error),
            },
        }
    }
    given
}

/// Where the copies of the replay narrations that could not be saved go:
/// `%LOCALAPPDATA%\Ardoise\narration-backup` (local to this PC, never in the library); under
/// the temporary folder when `LOCALAPPDATA` is not set (Linux).
pub fn backup_dir() -> PathBuf {
    backup_dir_in(std::env::var_os("LOCALAPPDATA"))
}

fn backup_dir_in(local_app_data: Option<OsString>) -> PathBuf {
    local_app_data
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Ardoise")
        .join("narration-backup")
}

/// Name of the backup copy of a narration for the note at `note` made at `time`
/// (`yyyy-mm-dd hhmmss`): `<note file stem> <time>.opus`, `<…>-<n>.opus` for the `n`-th one
/// (`n` > 1). A very long stem is shortened.
pub fn backup_name(note: &Path, time: &str, n: u32) -> String {
    let stem = note_stem(note);
    if n <= 1 {
        format!("{stem} {time}.opus")
    } else {
        format!("{stem} {time}-{n}.opus")
    }
}

/// The name of the note at `note` in that of a backup file: shortened when it is very long.
fn note_stem(note: &Path) -> String {
    let stem: String = note
        .file_stem()
        .map(|stem| {
            stem.to_string_lossy()
                .chars()
                .take(BACKUP_STEM_CHARS)
                .collect()
        })
        .unwrap_or_default();
    match stem.trim() {
        "" => "narration".to_owned(),
        stem => stem.to_owned(),
    }
}

/// Writes `audio` atomically into a free [`backup_name`] in `dir` (created if needed).
pub(crate) fn write_narration_backup(
    dir: &Path,
    note: &Path,
    audio: &[u8],
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let time = chrono::Local::now().format("%Y-%m-%d %H%M%S").to_string();
    let mut n = 1;
    loop {
        let path = dir.join(backup_name(note, &time, n));
        match fsutil::write_atomic_new(&path, audio) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(error) => return Err(error),
        }
    }
}

/// What `narration_stop` asks for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StopRequest {
    /// Keep what was recorded (else it is discarded).
    pub save: bool,
    /// Replay target: the editor's stamp of the note (`None`: checked against the version
    /// read).
    pub stamp: Option<FileStamp>,
    /// Replay target: the note's path now, instead of the one given at the start (the editor
    /// may have renamed the note meanwhile). Writing target: names the backup copy only.
    pub path: Option<String>,
    /// Replay target: Unix time (ms) at which the replay was at instant 0 and playing; without
    /// it, the narration starts at the target's `startMs`. Writing target: Unix time (ms) at
    /// which note time was 0 (the editor's `noteZeroWallMs`); without it, the sound goes after
    /// the note's ink on disk.
    pub replay_started_at_ms: Option<f64>,
}

/// Saves what a stopped replay recording captured into its note. A narration that cannot be
/// saved stays pending in `runtime` (with its backup copy) and the error is returned as is.
fn save_replay(
    runtime: &NarrationRuntime,
    target: ReplayTarget,
    clip: AudioClip,
    start_ms: i64,
    request: &StopRequest,
    on_disk: OnDisk,
) -> CommandResult<NarrationSaved> {
    let duration = duration_ms(clip.duration());
    let narration = Narration {
        clip,
        base: NarrationBase::Replay,
        options: target.options,
        start_ms,
    };
    // Encoded once: what is saved, kept pending and backed up. A clip the encoder refuses
    // (never expected from the recorder) could not be saved by a retry either.
    let audio = encode_narration(&narration).map_err(narration_error)?;
    drop(narration);
    let (note, saved) = match request.path.as_deref() {
        Some(path) => match target.library.note_path(Path::new(path)) {
            Ok(note) => {
                let saved =
                    save_replay_audio(&target.library, &note, &audio, request.stamp.as_ref());
                (note, saved)
            }
            Err(error) => (target.path.clone(), Err(library_error(error))),
        },
        None => {
            let saved = save_replay_audio(
                &target.library,
                &target.path,
                &audio,
                request.stamp.as_ref(),
            );
            (target.path.clone(), saved)
        }
    };
    match saved {
        Ok(stamp) => {
            if let Some(file) = on_disk.file {
                file.remove();
            }
            Ok(NarrationSaved {
                stamp: Some(stamp),
                duration_ms: duration,
                pages: 1,
                staged: None,
                kept: None,
                kept_ms: None,
                left_out_ms: None,
            })
        }
        Err(error) => {
            runtime.keep_pending(&note, audio, duration, &on_disk.label, on_disk.file);
            Err(error)
        }
    }
}

/// Keeps what a stopped writing recording captured until its note is saved: in note time from
/// `start_ms` (speed 1, no trimming, as live mode), encoded once, staged in `runtime` with its
/// backup copy named after the note at `note`.
fn stage_writing(
    runtime: &NarrationRuntime,
    note: &Path,
    clip: AudioClip,
    start_ms: i64,
    on_disk: OnDisk,
) -> CommandResult<NarrationSaved> {
    let duration = duration_ms(clip.duration());
    let narration = Narration {
        clip,
        base: NarrationBase::Note,
        options: ReplayOptions::default(),
        start_ms,
    };
    let audio = encode_narration(&narration).map_err(narration_error)?;
    drop(narration);
    let key = runtime.stage_recording(note, audio, &on_disk.label, on_disk.file);
    Ok(NarrationSaved {
        stamp: None,
        duration_ms: duration,
        pages: 1,
        staged: Some(key),
        kept: None,
        kept_ms: None,
        left_out_ms: None,
    })
}

/// Saves what a stopped capture recorded; `replay_started_at` is the checked
/// `request.replay_started_at_ms`. An error leaves the recording's file, to be announced.
fn save_stopped(
    runtime: &NarrationRuntime,
    stopped: WholeCapture,
    request: &StopRequest,
    replay_started_at: Option<f64>,
    hub: &LiveHub,
) -> CommandResult<Option<NarrationSaved>> {
    let WholeCapture {
        purpose,
        clip,
        on_disk,
        guard: _settling,
    } = stopped;
    if matches!(purpose, Stopped::Monitor) {
        return Ok(None);
    }
    let clip = clip.map_err(narration_error)?;
    if clip.samples.is_empty() {
        return Err(CommandError::new(EMPTY_RECORDING, "nothing was recorded"));
    }
    match purpose {
        Stopped::Monitor => Ok(None),
        Stopped::Replay {
            target,
            wall_start_ms,
        } => {
            let start_ms =
                replay_started_at.map_or(target.start_ms, |at| replay_start_ms(wall_start_ms, at));
            save_replay(runtime, target, clip, start_ms, request, on_disk).map(Some)
        }
        Stopped::Live {
            session,
            log,
            wall_start_ms,
        } => {
            let duration = duration_ms(clip.duration());
            let given = give_to_hub(hub, session, &log, wall_start_ms, clip);
            // The pages hold the sound in memory (a note of its own has what could not join one):
            // its file goes when they are written. Not all of it: it stays.
            let mut kept = None;
            let mut kept_ms = None;
            if let Some(file) = on_disk.file {
                if given.is_whole() {
                    runtime.lock_handed().push(file);
                    settle_handed(runtime, hub);
                } else {
                    kept = Some(path_text(file.path()));
                    kept_ms = file.cut().map(duration_ms);
                }
            }
            let Given {
                pages,
                left_out,
                problem,
            } = given;
            if let Some(problem) = problem {
                let apart = matches!(problem, LiveError::NarrationKeptApart { .. });
                return Err(match kept {
                    // The notes have all of it, one of them being a note of its own.
                    _ if apart && left_out <= LEFT_OUT_MAX => problem.command_error(),
                    // Sound that no note has, and no file has whole, is told before anything else.
                    None if apart => CommandError::new(NARRATION_NOT_KEPT, "pages without ink"),
                    None if !matches!(problem, LiveError::NarrationLost { .. }) => {
                        CommandError::new(NARRATION_NOT_KEPT, problem)
                    }
                    Some(file) if kept_ms.is_some() => {
                        CommandError::new(NARRATION_KEPT_IN_PART, file)
                    }
                    _ => problem.command_error(),
                });
            }
            Ok(Some(NarrationSaved {
                stamp: None,
                duration_ms: duration,
                pages,
                staged: None,
                kept,
                kept_ms,
                left_out_ms: (pages > 0 && left_out > LEFT_OUT_MAX).then(|| duration_ms(left_out)),
            }))
        }
        Stopped::Writing {
            target,
            wall_start_ms,
        } => {
            // The note's path now (renamed meanwhile) only names the backup copy.
            let note = request
                .path
                .as_deref()
                .and_then(|path| target.library.note_path(Path::new(path)).ok())
                .unwrap_or_else(|| target.path.clone());
            let start_ms = match replay_started_at {
                Some(note_zero) => replay_start_ms(wall_start_ms, note_zero),
                None => unclocked_writing_start(&target.library, &note),
            };
            stage_writing(runtime, &note, clip, start_ms, on_disk).map(Some)
        }
    }
}

/// Stops the capture under way and, with `request.save`, keeps what it recorded (see the
/// module documentation). Nothing under way: `noRecording` with `save`, else nothing. A bad
/// `replay_started_at_ms` is refused before anything stops.
pub fn stop_in(
    runtime: &NarrationRuntime,
    request: &StopRequest,
    hub: &LiveHub,
) -> CommandResult<Option<NarrationSaved>> {
    let replay_started_at = match request.replay_started_at_ms {
        Some(at) if request.save => Some(replay_clock(at)?),
        _ => None,
    };
    // The capture leaves the runtime first: stopping it (joining threads) holds no lock.
    let Some(capture) = runtime.take(false) else {
        return if request.save {
            Err(CommandError::new(
                NO_RECORDING,
                "no narration is being recorded",
            ))
        } else {
            Ok(None)
        };
    };
    let stopped = capture.stop();
    if !request.save {
        stopped.discard();
        return Ok(None);
    }
    save_stopped(runtime, stopped.whole(), request, replay_started_at, hub)
}

/// Writes the pages of live mode that hold a sound in memory, if there are any, and lets go of its
/// file. A page that cannot be written keeps every file: which one it needs is not known.
pub fn settle_handed(runtime: &NarrationRuntime, hub: &LiveHub) {
    if runtime.waits_for_pages() && hub.write_now().is_ok() {
        runtime.pages_written();
    }
}

/// What became of a live recording ([`finish_live`]).
pub struct FinishedLive {
    pub saved: CommandResult<NarrationSaved>,
    /// Where all of it stays on the disk, when its notes did not take it.
    pub file: Option<PathBuf>,
}

/// Stops a live recording under way and gives it to its pages (before live mode stops, or when
/// the app closes); `None` when no live recording runs.
pub fn finish_live(runtime: &NarrationRuntime, hub: &LiveHub) -> Option<FinishedLive> {
    let capture = runtime.take(true)?;
    let request = StopRequest {
        save: true,
        ..StopRequest::default()
    };
    let stopped = capture.stop().whole();
    let file = stopped.on_disk.file.as_ref().map(KeptSound::path);
    let file = file.map(Path::to_owned);
    let saved = save_stopped(runtime, stopped, &request, None, hub).transpose()?;
    // Gone, or waiting for the pages that have the sound to be written: not left there.
    let waits = |file: &PathBuf| runtime.lock_handed().iter().any(|kept| kept.path() == file);
    let file = file.filter(|file| file.exists() && !waits(file));
    Some(FinishedLive { saved, file })
}

/// Stops a recording made in the editor, over the replay or while writing, when nobody is left to
/// say where it goes: Windows ends the session. Its sound stays in its file, to be announced at the
/// next start: encoding it may take longer than Windows waits.
pub fn leave_in_file(runtime: &NarrationRuntime) {
    let Some(capture) = runtime.take(false) else {
        return;
    };
    let stopped = capture.stop().whole();
    match &stopped.on_disk.file {
        Some(file) => eprintln!(
            "narration: {} of the recording under way stays in {}",
            if file.cut().is_none() {
                "all"
            } else {
                "the beginning"
            },
            file.path().display()
        ),
        None => eprintln!("narration: the recording under way leaves no file"),
    }
}

/// Saves the pending replay narration into the note at `path` (checked like
/// [`save_replay_audio`]), then forgets it and removes its backup copy. On failure it stays
/// pending. `noPendingNarration` when there is none.
pub fn retry_in(
    runtime: &NarrationRuntime,
    library: &Library,
    path: &str,
    stamp: Option<&FileStamp>,
) -> CommandResult<NarrationSaved> {
    let Some(pending) = runtime.take_pending() else {
        return Err(CommandError::new(
            NO_PENDING_NARRATION,
            "no narration waits to be saved",
        ));
    };
    let saved = library
        .note_path(Path::new(path))
        .map_err(library_error)
        .and_then(|note| save_replay_audio(library, &note, &pending.audio, stamp));
    match saved {
        Ok(stamp) => {
            if let Some(backup) = pending.backup {
                backup.remove();
            }
            Ok(NarrationSaved {
                stamp: Some(stamp),
                duration_ms: pending.duration_ms,
                pages: 1,
                staged: None,
                kept: None,
                kept_ms: None,
                left_out_ms: None,
            })
        }
        Err(error) => {
            runtime.restore_pending(pending);
            Err(error)
        }
    }
}

/// Drops the pending replay narration (its backup copy stays on disk, as a last resort, without
/// being announced: the user dropped it).
pub fn discard_in(runtime: &NarrationRuntime) {
    if let Some(backup) = runtime.take_pending().and_then(|pending| pending.backup) {
        backup.forget();
    }
}

/// The sounds left behind ([`kept::left_behind`]) in the backup folder of `runtime`.
pub fn kept_recordings_in(runtime: &NarrationRuntime) -> Vec<KeptRecording> {
    kept::left_behind(&runtime.backup_dir)
}

/// What the user does with a sound left behind (`KeptRecordingAction` in `video.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeptAction {
    /// Its file goes.
    Delete,
    /// Its file stays, and is not announced any more.
    Keep,
}

/// Does `action` with the sound `file` left behind; nothing when it is not there any more.
pub fn settle_kept_in(
    runtime: &NarrationRuntime,
    file: &str,
    action: KeptAction,
) -> CommandResult<()> {
    let Some(sound) = kept::left_sound(&runtime.backup_dir, file) else {
        return Ok(());
    };
    match action {
        KeptAction::Delete => sound
            .delete()
            .map_err(|error| CommandError::new(KEPT_RECORDING_FAILED, error)),
        KeptAction::Keep => {
            sound.forget();
            Ok(())
        }
    }
}

// --- Commands -----------------------------------------------------------------------------------

/// The microphones the runtime can open (with `--simulated-microphone`, only the simulated one).
#[tauri::command]
pub async fn list_microphones(app: AppHandle) -> CommandResult<Vec<Microphone>> {
    // Listing asks the audio system: off the async runtime's threads, as every command here that
    // opens a device, waits for the capture or reads a note.
    crate::notes::blocking(move || app.state::<NarrationRuntime>().microphones()).await
}

/// Remembers the microphone on this PC (`None`: the system's default).
pub fn set_microphone_in(context: &AppContext, device: Option<String>) -> CommandResult<AppState> {
    let machine = store(context)?.machine().to_owned();
    let device = device_of(device.as_deref()).map(str::to_owned);
    update(context, |settings| {
        settings.set_microphone(&machine, device)
    })
}

#[tauri::command]
pub fn set_microphone(
    context: State<'_, AppContext>,
    device: Option<String>,
) -> CommandResult<AppState> {
    set_microphone_in(&context, device)
}

/// Opening the device waits for it, with the capture's lock held: off the async runtime's threads.
#[tauri::command]
pub async fn microphone_monitor(app: AppHandle, device: Option<String>) -> CommandResult<()> {
    crate::notes::blocking(move || monitor_in(&app.state::<NarrationRuntime>(), device.as_deref()))
        .await
}

/// Stops the level meter, never a recording (waiting for its capture thread to end).
#[tauri::command]
pub async fn microphone_monitor_stop(app: AppHandle) -> CommandResult<()> {
    crate::notes::blocking(move || {
        monitor_stop_in(&app.state::<NarrationRuntime>());
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn narration_start(
    app: AppHandle,
    device: Option<String>,
    target: NarrationTarget,
) -> CommandResult<()> {
    crate::notes::blocking(move || {
        let watched = app.clone();
        let position = Arc::new(move || {
            watched
                .try_state::<LiveRuntime>()
                .and_then(|live| live.hub().page_position())
        });
        let context = app.state::<AppContext>();
        let live = app.state::<LiveRuntime>();
        start_in(
            &app.state::<NarrationRuntime>(),
            device.as_deref(),
            target,
            || library_of(&context),
            live.hub(),
            position,
        )
    })
    .await
}

/// Waits for the capture's lock, which a start holds while the device opens.
#[tauri::command]
pub async fn narration_status(app: AppHandle) -> CommandResult<NarrationStatus> {
    crate::notes::blocking(move || Ok(app.state::<NarrationRuntime>().status())).await
}

#[tauri::command]
pub async fn narration_stop(
    app: AppHandle,
    save: bool,
    stamp: Option<FileStamp>,
    path: Option<String>,
    replay_started_at_ms: Option<f64>,
) -> CommandResult<Option<NarrationSaved>> {
    let request = StopRequest {
        save,
        stamp,
        path,
        replay_started_at_ms,
    };
    // Encoding a long recording takes a while: off the async runtime's threads.
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<NarrationRuntime>();
        let live = app.state::<LiveRuntime>();
        stop_in(&runtime, &request, live.hub())
    })
    .await
    .map_err(|error| CommandError::new(MICROPHONE_FAILED, error))?
}

/// Saves the replay narration that could not be saved at stop into the note at `path`.
#[tauri::command]
pub async fn narration_retry(
    app: AppHandle,
    context: State<'_, AppContext>,
    path: String,
    stamp: Option<FileStamp>,
) -> CommandResult<NarrationSaved> {
    let library = library_of(&context)?;
    crate::notes::blocking(move || {
        retry_in(
            &app.state::<NarrationRuntime>(),
            &library,
            &path,
            stamp.as_ref(),
        )
    })
    .await
}

/// Forgets the replay narration that could not be saved (its backup copy stays).
#[tauri::command]
pub async fn narration_discard(runtime: State<'_, NarrationRuntime>) -> CommandResult<()> {
    discard_in(&runtime);
    Ok(())
}

#[tauri::command]
pub async fn narration_info(
    context: State<'_, AppContext>,
    path: String,
) -> CommandResult<Option<NarrationInfo>> {
    let library = library_of(&context)?;
    crate::notes::blocking(move || narration_info_in(&library, Path::new(&path))).await
}

/// The recordings whose sound did not reach its notes, left on this PC by an Ardoise that no longer
/// runs, or by this one ([`kept`]).
#[tauri::command]
pub async fn kept_recordings(app: AppHandle) -> CommandResult<Vec<KeptRecording>> {
    crate::notes::blocking(move || Ok(kept_recordings_in(&app.state::<NarrationRuntime>()))).await
}

/// Removes the file of a recording left behind, or leaves it without announcing it any more.
#[tauri::command]
pub async fn kept_recording_settle(
    app: AppHandle,
    file: String,
    action: KeptAction,
) -> CommandResult<()> {
    crate::notes::blocking(move || settle_kept_in(&app.state::<NarrationRuntime>(), &file, action))
        .await
}

/// Shows the file of a recording left behind in the Explorer.
#[tauri::command]
pub async fn kept_recording_show(app: AppHandle, file: String) -> CommandResult<()> {
    crate::notes::blocking(move || {
        let runtime = app.state::<NarrationRuntime>();
        let missing = || CommandError::new(KEPT_RECORDING_FAILED, &file);
        let sound = kept::left_sound(&runtime.backup_dir, &file).ok_or_else(missing)?;
        crate::guide::show_in_folder(sound.path())
            .map_err(|error| CommandError::new(KEPT_RECORDING_FAILED, error))
    })
    .await
}

/// The narration of a note as stored, an Ogg Opus stream (raw bytes: an `ArrayBuffer` in the
/// interface), read on a blocking thread.
#[tauri::command]
pub async fn narration_audio(
    context: State<'_, AppContext>,
    path: String,
) -> CommandResult<tauri::ipc::Response> {
    let library = library_of(&context)?;
    let opus = crate::notes::blocking(move || narration_opus(&library, Path::new(&path))).await?;
    Ok(tauri::ipc::Response::new(opus))
}

/// Drops the writing narration kept in memory under `key` (the user chose « Ne pas enregistrer » or
/// reloaded the note), with its backup copy (M17); another key, or none staged, changes nothing.
#[tauri::command]
pub async fn narration_drop_staged(app: AppHandle, key: String) -> CommandResult<()> {
    // Removing the backup copy may wait for the disk: off the async runtime's threads.
    crate::notes::blocking(move || {
        app.state::<NarrationRuntime>().drop_staged(&key);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn delete_narration(
    context: State<'_, AppContext>,
    path: String,
    stamp: FileStamp,
) -> CommandResult<FileStamp> {
    let library = library_of(&context)?;
    crate::notes::blocking(move || delete_narration_in(&library, Path::new(&path), &stamp)).await
}

#[cfg(test)]
mod tests;
