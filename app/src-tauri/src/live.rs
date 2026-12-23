//! Live mode and the classroom (SPEC §4.2): the live session (pages that become notes, layers,
//! style, blackboard, laser pointer, view of the projected area) shared by every window, fed by
//! the tablet service and sent to the windows in batches through Tauri channels.
//!
//! Contract: docs/design/tablet-live-classroom.md (work package B), "Live session".
//!
//! - [`model`]: the shapes the interface receives and sends (`app/ui/src/lib/live.ts`);
//! - [`session`]: the session itself, pure (strokes, hover, pages, layers, view);
//! - [`edits`]: touching up a page while the tablet writes (what is checked, undo and redo);
//! - [`pen`]: the computer's pen in the control window (M14: what it sends, its times);
//! - [`layers`]: the layers zone of the live window (M14: what it asks, a move or a merge);
//! - [`paper`]: the paper and the image of the current page (M17: the Page and Fond tabs);
//! - [`hub`]: the session shared between threads, the batches sent to the windows, the pages
//!   written to the library;
//! - [`resume`]: a session that starts from an existing note (the sheet's file, the pen on a
//!   sheet that was not made for it, its time);
//! - [`activity`]: whether live mode runs or the presentation window is open, without a lock
//!   (background work waits meanwhile).

pub mod activity;
pub mod edits;
pub mod hub;
pub mod layers;
pub mod model;
pub mod paper;
pub mod pen;
pub mod resume;
pub mod session;

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod board_tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use ardoise_core::library::Library;
use ardoise_core::note::{Background, BackgroundImage, PageSize};
use ardoise_core::settings::{BoardPosition, LiveButton, Orientation};
use ardoise_device::pages::board_page;
use ardoise_device::service::{TabletService, TabletStatus};
use ardoise_device::transport::TabletKind;
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State, Webview};

use crate::AppContext;
use crate::commands::{CommandError, CommandResult, store};
use crate::diagnostic::report_language;
use crate::library::{library_error, library_of, path_text};
use crate::tablet::TabletRuntime;

pub use activity::Activity;
pub use edits::StrokesEdit;
pub use hub::{
    ButtonSetting, HubConfig, LiveError, LiveHub, LiveOverview, PagePosition, Start, StartOptions,
};
pub use layers::LayerOp;
pub use model::{
    ForkedSheet, LiveBatch, LiveCommand, LiveMark, LiveSnapshot, LiveStyle, LiveViewState,
    SnapshotReply,
};
pub use paper::LivePageImageOp;
pub use pen::ComputerPenInput;

use self::paper::PageImage;
use crate::narration::{self, FinishedLive, NarrationRuntime, NarrationSaved};
use crate::notes::background_png;
use crate::thumbnails::png_data_url;

/// The live session of the running app.
pub struct LiveRuntime {
    /// Shared with the share on the network (`share.rs`), whose viewers subscribe to it.
    hub: Arc<LiveHub>,
}

impl Default for LiveRuntime {
    fn default() -> Self {
        Self {
            hub: Arc::new(LiveHub::new(HubConfig::default())),
        }
    }
}

impl LiveRuntime {
    pub fn hub(&self) -> &LiveHub {
        &self.hub
    }

    /// The hub, for a holder that outlives a command (the share's live feed).
    pub fn shared_hub(&self) -> Arc<LiveHub> {
        self.hub.clone()
    }
}

impl LiveError {
    /// Error for the interface.
    pub(crate) fn command_error(self) -> CommandError {
        match self {
            LiveError::NotRunning | LiveError::Stopped => CommandError::new("liveNotRunning", self),
            LiveError::Library(error) => library_error(error),
            LiveError::Narration(error) => narration::narration_error(error),
            LiveError::NarrationKeptApart { why, kept } => {
                CommandError::new(why.code(), path_text(&kept))
            }
            LiveError::NarrationLost { detail, .. } => {
                CommandError::new(NARRATION_NOT_KEPT, detail)
            }
            LiveError::NarrationSessionGone => {
                CommandError::new(narration::NARRATION_SESSION_GONE, self)
            }
            LiveError::Edit(error) => CommandError::new(error.code(), error),
            LiveError::Paper(error) => CommandError::new(error.code(), error),
        }
    }
}

/// A new sound could not join its page's narration, nor be kept anywhere.
pub const NARRATION_NOT_KEPT: &str = "narrationNotKept";

/// A narration recorded in live mode goes to its pages before they are written for the last
/// time (live mode stops, a new session starts), and so does one stopped a moment ago, still being
/// encoded: only the session it was recorded in can take it. Leaving live mode must not fail
/// because of the microphone: a failure does not stop what follows, and comes back for whoever has
/// someone to tell. Also logged in `backup`, a windowed app having no console.
fn finish_live_narration(
    narration: &NarrationRuntime,
    hub: &LiveHub,
    backup: &Path,
) -> Option<CommandError> {
    let finished = narration::finish_live(narration, hub);
    // What stopped it before tells of its own failure.
    narration.wait_settled();
    let FinishedLive { saved, file } = finished?;
    let error = narration_failure(saved)?;
    log_narration_failure(&error, file.as_deref(), backup);
    Some(error)
}

/// Why the sound did not all join its pages, if it did not: pages without ink are a reason too.
fn narration_failure(finished: CommandResult<NarrationSaved>) -> Option<CommandError> {
    match finished {
        Err(error) => Some(error),
        Ok(NarrationSaved {
            kept: Some(kept),
            kept_ms,
            pages,
            ..
        }) => {
            let code = if kept_ms.is_some() {
                narration::NARRATION_KEPT_IN_PART
            } else if pages == 0 {
                narration::NARRATION_NO_PAGE
            } else {
                narration::NARRATION_PARTLY_KEPT
            };
            Some(CommandError::new(code, kept))
        }
        Ok(
            NarrationSaved { pages: 0, .. }
            | NarrationSaved {
                left_out_ms: Some(_),
                ..
            },
        ) => Some(CommandError::new(NARRATION_NOT_KEPT, "pages without ink")),
        Ok(_) => None,
    }
}

fn log_narration_failure(error: &CommandError, file: Option<&Path>, backup: &Path) {
    let mut line = format!("the narration could not go with its pages: {error:?}");
    if let Some(file) = file {
        line.push_str(&format!("; the recording stays in {}", file.display()));
    }
    eprintln!("live mode: {line}");
    log_backup(backup, &line);
}

/// The drawing area of the tablet of `kind`, from what the service knows (its last connection, then
/// what the library keeps of it, which a Slate just registered is not among yet).
fn tablet_size(status: &TabletStatus, kind: TabletKind) -> Option<PageSize> {
    let last = status.device.iter().filter(|device| device.kind == kind);
    let known = status.known.iter().filter(|tablet| tablet.kind == kind);
    let slate = status
        .registered
        .iter()
        .filter(|_| kind == TabletKind::Slate);
    let (width, height) = last
        .map(|device| (device.width, device.height))
        .chain(known.map(|tablet| (tablet.width, tablet.height)))
        .chain(slate.map(|slate| (slate.width, slate.height)))
        .next()?;
    (width > 0 && height > 0).then_some(PageSize { width, height })
}

/// Reads `[tablet] button` when the button is pressed (it may change during live mode); the
/// default (new page) when the settings cannot be read.
fn button_setting(context: &AppContext) -> ButtonSetting {
    let store = store(context).ok().cloned();
    Arc::new(move || {
        store
            .as_ref()
            .and_then(|store| store.load().ok())
            .map_or(LiveButton::default(), |settings| settings.tablet.button)
    })
}

/// How the tablet is held, from `[tablet] orientation` (landscape when the settings cannot be
/// read).
fn orientation_setting(context: &AppContext) -> Orientation {
    store(context)
        .ok()
        .and_then(|store| store.load().ok())
        .map_or(Orientation::default(), |settings| {
            settings.tablet.orientation
        })
}

/// How long closing the window waits for the sound of a recording: Ardoise is out of sight, and one
/// started again meanwhile gives up after 20 s (`instance.rs`). The interface holds the window while
/// a sound is on its way to its notes; here, only what the user would not wait for is left.
const CLOSE_BUDGET: Duration = Duration::from_secs(10);

/// How long the last write of the pages in the library may take before those it does not have yet are
/// copied to [`backup_dir`] as well: a network or USB drive may stall for minutes, this disk does not.
/// Well under what Windows leaves at the end of its session (`session_end.rs`).
const LIBRARY_PATIENCE: Duration = Duration::from_secs(1);

/// How long closing the window waits for the ink, past [`CLOSE_BUDGET`]: it only takes this PC's own
/// disk ([`LIBRARY_PATIENCE`]), and nothing else has it. Not for ever: Ardoise is out of sight.
const INK_BUDGET: Duration = Duration::from_secs(60);

/// The main window went away (the app ends): live mode stops and every page is written, so that
/// closing the app without "Stop" loses nothing; a page the library cannot take is kept in
/// [`backup_dir`]. As at the end of the Windows session ([`session_ending`]), and for as short a
/// time: a sound that takes longer to encode stays in its file. The ink is waited for.
pub fn main_window_closed(app: &AppHandle) {
    let closing = app.clone();
    if !close_within(CLOSE_BUDGET, INK_BUDGET, move |ink_safe| {
        session_ending(&closing, ink_safe);
    }) {
        eprintln!("live mode: Ardoise closed before all of the session was in its notes");
    }
}

/// Runs `work` on a thread of its own for at most `budget`, and until it calls the function it is
/// given (the ink is on the disk) for at most `ink` more. Whether it ended.
fn close_within(
    budget: Duration,
    ink: Duration,
    work: impl FnOnce(&(dyn Fn() + Sync)) + Send + 'static,
) -> bool {
    let (tell, safe) = std::sync::mpsc::channel();
    let ended = crate::session_end::run_within(budget, move || {
        work(&|| {
            let _ = tell.send(());
        });
    });
    // An error at once when the work is over, or failed: there is nothing more to wait for.
    if !ended && safe.recv_timeout(ink) == Err(RecvTimeoutError::Timeout) {
        eprintln!("live mode: the pages could not be written anywhere in time");
    }
    ended
}

/// Windows may end the session (`session_end.rs`): what is on the page goes to disk now, in case
/// the end comes without more warning. The session goes on: the user may yet refuse.
pub fn session_may_end(app: &AppHandle) {
    if let Some(runtime) = app.try_state::<LiveRuntime>()
        && let Err(error) = runtime.hub.write_now()
    {
        eprintln!("live mode: cannot write the pages before the end of the session: {error}");
    }
}

/// Ardoise ends, with Windows (`WM_ENDSESSION`, `session_end.rs`) or with its main window: live mode
/// stops, in the order that loses least if the process ends halfway. `ink_safe` is called as soon as
/// the ink is on the disk.
pub fn session_ending(app: &AppHandle, ink_safe: &(dyn Fn() + Sync)) {
    let Some(runtime) = app.try_state::<LiveRuntime>() else {
        return;
    };
    let hub = &runtime.hub;
    let remember = || {
        if let Some(context) = app.try_state::<AppContext>() {
            crate::app_bridge::remember_live_session(&context, hub);
        }
    };
    let narration = app.try_state::<NarrationRuntime>();
    let stop_tablet = || {
        if let Some(tablet) = app.try_state::<TabletRuntime>() {
            let _ = tablet.with_service(TabletService::stop_live);
        }
    };
    close_at_session_end(hub, narration.as_deref(), &backup_dir(), ink_safe, || {
        remember();
        stop_tablet();
    });
}

/// The ink first, which takes least and loses most: it ends up on disk within moments, even when the
/// library's drive stalls ([`close_session`]), and `ink_safe` is called. Then the
/// recordings: that of the editor stays in its file ([`narration::leave_in_file`]), that of live
/// mode goes to its pages, which encoding can make far longer than Ardoise has left. Its file
/// (`narration::kept`) goes once the pages holding the sound are written to the library; a page
/// backed up before the sound joined it keeps only its last copy. `after` runs after each step.
pub(crate) fn close_at_session_end(
    hub: &LiveHub,
    narration: Option<&NarrationRuntime>,
    backup: &Path,
    ink_safe: &(dyn Fn() + Sync),
    after: impl Fn(),
) {
    let first = close_session(hub, backup, ink_safe);
    after();
    let Some(narration) = narration else {
        return;
    };
    // One stopped a moment ago may still be on its way.
    let finished = narration::finish_live(narration, hub);
    if finished.is_none() {
        narration::leave_in_file(narration);
    }
    let settled = narration.wait_settled();
    if finished.is_none() && !settled && !narration.waits_for_pages() {
        return;
    }
    if let Some(FinishedLive { saved, file }) = finished
        && let Some(error) = narration_failure(saved)
    {
        log_narration_failure(&error, file.as_deref(), backup);
    }
    let left = close_session(hub, backup, ink_safe);
    after();
    remove_older_copies(&first, &left, backup);
    // The sound's file goes only once every page is in the library: a page left out, even one whose
    // own copy could not be written either, may leave it the only one.
    if left.is_empty() {
        narration.pages_written();
    }
}

/// Where the pages that could not be written to the library go when the app ends:
/// `%LOCALAPPDATA%\Ardoise\live-backup` (local to this PC, outside the library); under the
/// temporary folder when `LOCALAPPDATA` is not set (Linux).
pub fn backup_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Ardoise")
        .join("live-backup")
}

/// The backup copies of pages, or why there is none ([`LiveHub::back_up_unsaved`]).
type Copies = Vec<(usize, std::io::Result<PathBuf>)>;

/// Stops the session, writes its pages, and copies to `backup` those the library does not have.
/// A library that takes more than [`LIBRARY_PATIENCE`] is not waited for: the copies are made
/// meanwhile, and removed if it takes the pages in the end. `ink_safe` is called once every page is in
/// one place or the other, and when nothing more can be done for one that is not. Returns each page
/// left out of the library (0-based) with its copy, or why it has none: empty when every page is in
/// the library.
fn close_session(hub: &LiveHub, backup: &Path, ink_safe: &(dyn Fn() + Sync)) -> Copies {
    let (written, waits) = std::sync::mpsc::channel::<()>();
    let meanwhile = std::thread::scope(|scope| {
        let copies = std::thread::Builder::new()
            .name("live-backup".to_owned())
            .spawn_scoped(scope, move || {
                if waits.recv_timeout(LIBRARY_PATIENCE) != Err(RecvTimeoutError::Timeout) {
                    return Copies::new();
                }
                let copies = back_up(hub, backup);
                // Without its copy, a page has only the library to wait for.
                if copies.iter().all(|(_, copy)| copy.is_ok()) {
                    ink_safe();
                }
                copies
            });
        if let Err(error) = hub.stop() {
            eprintln!("live mode: cannot write the pages to the library when closing: {error}");
        }
        drop(written);
        match copies.map(std::thread::ScopedJoinHandle::join) {
            Ok(copies) => copies.unwrap_or_default(),
            Err(error) => {
                eprintln!("live mode: a library that stalls would hold the last pages: {error}");
                Copies::new()
            }
        }
    });
    let unsaved = back_up(hub, backup);
    ink_safe();
    remove_older_copies(&meanwhile, &unsaved, backup);
    unsaved
}

/// Copies the pages that are not in the library to `backup`, and logs it (standard error, and
/// `live-backup.log` next to the copies, since a windowed app has no console).
fn back_up(hub: &LiveHub, backup: &Path) -> Copies {
    let unsaved = hub.back_up_unsaved(backup);
    for (index, copy) in &unsaved {
        let line = match copy {
            Ok(path) => format!(
                "page {} could not be written to the library; backup copy: {}",
                index + 1,
                path.display()
            ),
            Err(error) => format!(
                "page {} could not be written to the library, nor its backup copy: {error}",
                index + 1
            ),
        };
        eprintln!("live mode: {line}");
        log_backup(backup, &line);
    }
    unsaved
}

/// Removes the copies of `first` whose page was written since: to the library, or to a later copy
/// (`left`), which has its sound too.
fn remove_older_copies(first: &Copies, left: &Copies, backup: &Path) {
    for (index, copy) in first {
        let again = left.iter().find(|(page, _)| page == index);
        if let Ok(path) = copy
            && again.is_none_or(|(_, copy)| copy.is_ok())
            && std::fs::remove_file(path).is_ok()
        {
            log_backup(
                backup,
                &format!(
                    "page {}: backup copy {} removed, the page was written again since",
                    index + 1,
                    path.display()
                ),
            );
        }
    }
}

/// Appends `line` (with the time) to `live-backup.log` in `dir`. Best effort.
fn log_backup(dir: &Path, line: &str) {
    use std::io::Write as _;
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("live-backup.log"))
        })
        .and_then(|mut log| {
            let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            writeln!(log, "{now} {line}")
        });
    if let Err(error) = written {
        eprintln!("live mode: cannot write live-backup.log: {error}");
    }
}

/// Sends the session to this window from now on (one subscription per window: a new one
/// replaces the previous). The first batch starts with the snapshot returned here.
#[tauri::command]
pub async fn live_subscribe(
    webview: Webview,
    runtime: State<'_, LiveRuntime>,
    on_event: Channel<LiveBatch>,
) -> CommandResult<SnapshotReply> {
    Ok(SnapshotReply(
        runtime.hub.subscribe(webview.label(), Arc::new(on_event)),
    ))
}

/// What a new session needs, from what the app knows now.
fn start_options(context: &AppContext, tablet: &TabletRuntime, library: Library) -> StartOptions {
    let slate = orientation_setting(context);
    let (size, orientation) = tablet
        .with_service(|service| first_page(&service.status(), slate))
        .unwrap_or((ardoise_core::note::A4_LANDSCAPE, slate));
    StartOptions {
        library,
        french: report_language(context) == "fr",
        size,
        orientation,
        button: button_setting(context),
    }
}

/// The page a new session starts with (the tablet's drawing area) and how it is held: those of the
/// tablet it waits for, so that what is written on the computer meanwhile is on its page already.
/// That is the tablet connected, else the blackboard when it is the only one known, else the Slate,
/// held as `slate` says: the choice the live window shows (`onBoard` in `LiveView.svelte`). Another
/// tablet may still come first: the page then takes its shape (`LiveSession::started`).
fn first_page(status: &TabletStatus, slate: Orientation) -> (PageSize, Orientation) {
    let knows = |kind| status.known.iter().any(|tablet| tablet.kind == kind);
    let slate_known = status.registered.is_some() || knows(TabletKind::Slate);
    let kind = status
        .active
        .unwrap_or(if knows(TabletKind::Blackboard) && !slate_known {
            TabletKind::Blackboard
        } else {
            TabletKind::Slate
        });
    let orientation = match kind {
        TabletKind::Slate => slate,
        TabletKind::Blackboard => {
            Orientation::from_quarter_turns(status.options.board_position.quarter_turns())
        }
    };
    let size = tablet_size(status, kind).unwrap_or(ardoise_core::note::A4_LANDSCAPE);
    (size, orientation)
}

/// Hands a new session to the tablet service (a session already running just gives its snapshot).
fn start_streaming(
    start: Start,
    tablet: &TabletRuntime,
    hub: &LiveHub,
) -> CommandResult<LiveSnapshot> {
    match start {
        Start::Running(snapshot) => Ok(snapshot),
        Start::New { snapshot, sink } => {
            let id = sink.session();
            // The hub's lock is not held here: the service may call the sink at once.
            match tablet.with_service(move |service| service.start_live(Box::new(sink))) {
                Ok(()) => Ok(snapshot),
                Err(error) => {
                    hub.abort_start(id);
                    Err(error)
                }
            }
        }
    }
}

/// What `live_start` and `live_resume` answer (`LiveStarted` in `live.ts`): the session, and what
/// became of the sound of the one before.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStarted {
    #[serde(flatten)]
    pub snapshot: LiveSnapshot,
    /// The recording of the session before could not join its pages: as [`LiveStopped::narration`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_narration: Option<CommandError>,
}

/// Starts live mode (or returns the session running): a new session waits for the tablet,
/// which streams as soon as it is connected.
#[tauri::command]
pub async fn live_start(app: AppHandle) -> CommandResult<LiveStarted> {
    // The sound of the session before may still have to be encoded, and its pages written: off the
    // async runtime's threads.
    crate::notes::blocking(move || {
        let context = app.state::<AppContext>();
        let tablet = app.state::<TabletRuntime>();
        let runtime = app.state::<LiveRuntime>();
        let narration = app.state::<NarrationRuntime>();
        let library = library_of(&context)?;
        // A narration still recording for a session that stopped by itself (the tablet's service
        // left live mode) belongs to that session's pages, not to the new one.
        let mut previous_narration = None;
        if !runtime.hub.page_position().is_some_and(|p| p.running) {
            previous_narration = finish_live_narration(&narration, &runtime.hub, &backup_dir());
        }
        pages_first_now(&tablet)?;
        let options = start_options(&context, &tablet, library);
        let start = runtime
            .hub
            .start(options)
            .map_err(LiveError::command_error)?;
        started(start, &tablet, &runtime.hub, &narration, previous_narration)
    })
    .await
}

/// The session `start` streams from the tablet; the one before is written, with its sound.
fn started(
    start: Start,
    tablet: &TabletRuntime,
    hub: &LiveHub,
    narration: &NarrationRuntime,
    previous_narration: Option<CommandError>,
) -> CommandResult<LiveStarted> {
    if matches!(start, Start::New { .. }) {
        narration.pages_written();
    }
    Ok(LiveStarted {
        snapshot: start_streaming(start, tablet, hub)?,
        previous_narration,
    })
}

/// The blackboard connected holds stored pages and may not sync them first (the automatic sync
/// or "delete after import" is off): live mode is refused at once (`blackboardPagesFirst`,
/// SPEC §4.2), before any session starts. The interface imports them
/// (`tablet_sync({ confirmBlackboardDelete: true })`), then asks again
/// (docs/design/blackboard.md §9.5). Without a running service, nothing to refuse.
pub(crate) fn pages_first_now(tablet: &TabletRuntime) -> CommandResult<()> {
    match tablet.with_service(TabletService::live_pages_first) {
        Ok(Err(error)) => Err(CommandError::new(
            ardoise_device::service::error_code(&error),
            error,
        )),
        Ok(Ok(())) | Err(_) => Ok(()),
    }
}

/// A tablet connected now (`active`) that cannot write on a sheet of size `sheet`
/// ([`resume::sheet_refusal`]: the other tablet's sheet, `sheetOtherTablet`; a page of the
/// blackboard the other way round than `board_position`, the blackboard's position set now,
/// `sheetBoardPosition`): the resume is refused at once, nothing changed. One that connects later
/// ends the resumed run the same way (the `refused` event), when the position set then is not of
/// the sheet's way round (set so before the resume; once the session holds the sheet, a change to
/// the other way round is refused, `boardPositionFixed`, Q19).
fn refused_now(
    active: Option<TabletKind>,
    board_position: BoardPosition,
    sheet: PageSize,
) -> CommandResult<()> {
    let Some(kind) = active else {
        return Ok(());
    };
    // The page the tablet's points arrive on: the Slate's is not looked at.
    let held = board_page(board_position);
    match resume::sheet_refusal(kind, sheet, held) {
        Some(refusal) => Err(CommandError::new(
            refusal.code(),
            format!(
                "the {} cannot write on this sheet ({} × {})",
                kind.name(),
                sheet.width,
                sheet.height
            ),
        )),
        None => Ok(()),
    }
}

/// Resumes live mode on the note at `path` (SPEC §4.2, `docs/questions.md` Q9): its first page is
/// that note, whose file receives what is written. A session still running goes first, as
/// `live_stop` would end it (its narration, its pages, what the assistant remembers of it); a
/// note that cannot be read leaves it running.
#[tauri::command]
pub async fn live_resume(app: AppHandle, path: String) -> CommandResult<LiveStarted> {
    // Reading the note and writing the old session's pages take disk time: off the async
    // runtime's threads.
    crate::notes::blocking(move || {
        let context = app.state::<AppContext>();
        let tablet = app.state::<TabletRuntime>();
        let runtime = app.state::<LiveRuntime>();
        let narration = app.state::<NarrationRuntime>();
        let library = library_of(&context)?;
        let path = Path::new(&path);
        let sheet = library.read(path).map_err(library_error)?.file.note.page;
        let (active, board_position) = tablet
            .with_service(|service| {
                let status = service.status();
                (status.active, status.options.board_position)
            })
            .unwrap_or_default();
        refused_now(active, board_position, sheet)?;
        pages_first_now(&tablet)?;
        let previous_narration = finish_live_narration(&narration, &runtime.hub, &backup_dir());
        if runtime.hub.page_position().is_some_and(|p| p.running) {
            // Without a running service there is nothing to stop on the tablet's side.
            let _ = tablet.with_service(TabletService::stop_live);
            runtime.hub.stop().map_err(LiveError::command_error)?;
            crate::app_bridge::remember_live_session(&context, &runtime.hub);
        }
        let options = start_options(&context, &tablet, library);
        let start = runtime
            .hub
            .resume(options, path)
            .map_err(LiveError::command_error)?;
        started(start, &tablet, &runtime.hub, &narration, previous_narration)
    })
    .await
}

/// What `live_stop` answers (`LiveStopped` in `live.ts`): the interface closes the view as soon as it
/// has it, so what the last write and the end of the recording did is said here and not only in the
/// events.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStopped {
    /// Paths of the session's notes.
    pub saved: Vec<String>,
    /// The resumed sheets that went on in a new note, in this session (the last write included).
    pub forks: Vec<ForkedSheet>,
    /// The recording still running when live mode stopped could not join its pages: why, in the
    /// usual `{ code, message }`. `narrationTooLong`, `narrationUnreadable` and `narrationNoPage` say
    /// where its sound is kept.
    pub narration: Option<CommandError>,
}

/// Stops the session and says what became of it.
fn stopped(hub: &LiveHub, narration: Option<CommandError>) -> CommandResult<LiveStopped> {
    let saved = hub.stop().map_err(LiveError::command_error)?;
    Ok(LiveStopped {
        saved,
        forks: hub.forked_sheets(),
        narration,
    })
}

/// Leaves live mode and writes every page. A narration recording in live mode is stopped first and
/// goes with its pages.
#[tauri::command]
pub async fn live_stop(app: AppHandle) -> CommandResult<LiveStopped> {
    // Writing the session's pages (and closing the narration) takes disk time: off the async
    // runtime's threads.
    crate::notes::blocking(move || {
        let context = app.state::<AppContext>();
        let tablet = app.state::<TabletRuntime>();
        let runtime = app.state::<LiveRuntime>();
        let narration = app.state::<NarrationRuntime>();
        let recording = finish_live_narration(&narration, &runtime.hub, &backup_dir());
        // Without a running service there is nothing to stop on the tablet's side.
        let _ = tablet.with_service(TabletService::stop_live);
        let answer = stopped(&runtime.hub, recording)?;
        narration.pages_written();
        // Images staged in the Fond tab and never set (an import left, a refused `set`) are let go:
        // the pages hold their own pixels, and the editor is never open with live mode.
        crate::background::staging().clear();
        // The assistant's `last_live_note` finds the session after a restart too.
        crate::app_bridge::remember_live_session(&context, &runtime.hub);
        Ok(answer)
    })
    .await
}

#[tauri::command]
pub async fn live_set_style(
    runtime: State<'_, LiveRuntime>,
    style: LiveStyle,
) -> CommandResult<()> {
    runtime
        .hub
        .set_style(style)
        .map_err(LiveError::command_error)
}

#[tauri::command]
pub async fn live_command(
    runtime: State<'_, LiveRuntime>,
    command: LiveCommand,
) -> CommandResult<()> {
    runtime
        .hub
        .command(command.kind)
        .map_err(LiveError::command_error)
}

/// The paper of page `page_index` of the session as a PNG data URL, like `render_background`, with
/// the page's background image: a resumed sheet's or one the Fond tab set (M17). Its pixels are the
/// page's (`paper::PageImage`), not in the editor's staging area, which the editor empties when it
/// closes. The page's strokes and the tablet's input never wait for it: the hub's lock is held only
/// to find the pixels, and the windows load the picture apart from the strokes (they ask again when
/// the snapshot's `imagePixels.key` changes). Not asked while the blackboard is on, which hides the
/// image (`docs/questions.md` Q29): the windows then draw slate with `render_background`.
#[tauri::command]
pub async fn live_page_background(
    runtime: State<'_, LiveRuntime>,
    page_index: usize,
    page: PageSize,
    background: Background,
    width_px: u32,
) -> CommandResult<String> {
    let source = runtime.hub.page_image(page_index);
    tauri::async_runtime::spawn_blocking(move || {
        page_background_url(source, page, background, width_px)
    })
    .await
    .map_err(|error| CommandError::new("render", error))?
}

/// The paper as a PNG data URL, with the image of `source` ([`LiveHub::page_image`]). Slow: decoding
/// the image, when it is not among the pictures kept decoded.
pub(crate) fn page_background_url(
    source: Option<(BackgroundImage, Arc<PageImage>)>,
    page: PageSize,
    background: Background,
    width_px: u32,
) -> CommandResult<String> {
    let image = source.and_then(|(image, pixels)| Some((image, pixels.picture()?)));
    let image = image
        .as_ref()
        .map(|(image, picture)| (image.clone(), picture.as_ref()));
    background_png(page, background, width_px, image).map(|png| png_data_url(&png))
}

/// « Undo the clearing » after « Clear the page »: true when the ink came back.
#[tauri::command]
pub async fn live_restore_cleared(runtime: State<'_, LiveRuntime>) -> CommandResult<bool> {
    runtime
        .hub
        .restore_cleared()
        .map_err(LiveError::command_error)
}

/// Deletes, recolours, moves or resizes strokes the window chose on page `page_index` at
/// `revision` (the snapshot's and the events'): refused as `liveEditStale` once that page is left,
/// its strokes moved or its ink turned, `liveEditInvalid` when the list, the colour or the move
/// makes no sense.
/// Returns the page's revision after the edit; every window hears of it through a `strokesEdited`
/// event.
#[tauri::command]
pub async fn live_edit_strokes(
    runtime: State<'_, LiveRuntime>,
    page_index: usize,
    revision: u64,
    edit: StrokesEdit,
) -> CommandResult<u64> {
    runtime
        .hub
        .edit_strokes(page_index, revision, edit)
        .map_err(LiveError::command_error)
}

/// Undoes the last edit of page `page_index` (delete, change of colour, move or resize, « Clear the
/// page », a stroke of the computer, a gesture of its eraser as a whole; never what the tablet
/// wrote): true when there was one. Refused as `liveEditStale` when another page is on screen.
#[tauri::command]
pub async fn live_undo_edit(
    runtime: State<'_, LiveRuntime>,
    page_index: usize,
) -> CommandResult<bool> {
    runtime
        .hub
        .undo_edit(page_index)
        .map_err(LiveError::command_error)
}

/// Does again the last edit undone on page `page_index`: true when there was one. Refused as
/// `liveEditStale` when another page is on screen.
#[tauri::command]
pub async fn live_redo_edit(
    runtime: State<'_, LiveRuntime>,
    page_index: usize,
) -> CommandResult<bool> {
    runtime
        .hub
        .redo_edit(page_index)
        .map_err(LiveError::command_error)
}

/// A call of the computer's pen or mouse in the control window (M14; `ComputerPenInput`, always
/// sent one at a time through the window's queue): `begin` answers `true` or is refused
/// (`liveNotRunning`, `liveEditStale` for another page, `liveLayerHidden` when the computer's layer
/// is hidden, `liveEditInvalid` for samples that make no sense); `points` and `end` answer whether
/// the stroke goes on (`false`: the window stops sending for that gesture); `cancel` whether there
/// was a stroke to drop.
#[tauri::command]
pub async fn live_computer_pen(
    runtime: State<'_, LiveRuntime>,
    input: ComputerPenInput,
) -> CommandResult<bool> {
    runtime
        .hub
        .computer_pen(input)
        .map_err(LiveError::command_error)
}

/// A layer operation of the live window on page `page_index` (M14; `LayerOp`): refused as a whole
/// as `liveEditStale` once that page is left, `liveLayerInvalid` when it makes no sense there,
/// `liveNotRunning` once the session is stopped (except choosing where a pen acts). Every window
/// hears of it through a snapshot. Not undone by Ctrl+Z.
#[tauri::command]
pub async fn live_layers(
    runtime: State<'_, LiveRuntime>,
    page_index: usize,
    op: LayerOp,
) -> CommandResult<()> {
    runtime
        .hub
        .layers(page_index, op)
        .map_err(LiveError::command_error)
}

/// Changes the paper (colour, template, texture) of page `page_index` of the session, the one on
/// screen (M17; docs/design/paper-projection-narration.md §1.3): with the blackboard on, the template
/// and the texture at once and the colour when it is turned off. Refused as `liveEditStale` once
/// that page is left, `liveNotRunning` before the first start and once the session is stopped.
/// Every window hears of it through a snapshot (none when nothing changed); a new page takes this
/// paper. Not undone by Ctrl+Z.
#[tauri::command]
pub async fn live_page_paper(
    runtime: State<'_, LiveRuntime>,
    page_index: usize,
    background: Background,
) -> CommandResult<()> {
    runtime
        .hub
        .set_page_paper(page_index, background)
        .map_err(LiveError::command_error)
}

/// Sets, places again or removes the background image of page `page_index`, the one on screen (M17;
/// `LivePageImageOp`): a `set` takes the image staged under its key (`stage_background_image`) out
/// of the staging area, for the page to keep. Refused as `liveEditStale` once that page is left,
/// `liveNotRunning` before the first start and once the session is stopped, `liveEditInvalid` for a
/// description that makes no sense (or a `place` of another image than the page's),
/// `backgroundMissing` for a `set` whose key is not staged; a refused `set` leaves the image staged.
/// Every window hears of it through a snapshot (none when nothing changed). Not undone by Ctrl+Z.
#[tauri::command]
pub async fn live_page_image(
    runtime: State<'_, LiveRuntime>,
    page_index: usize,
    op: LivePageImageOp,
) -> CommandResult<()> {
    runtime
        .hub
        .change_page_image(page_index, op, crate::background::staging())
        .map_err(LiveError::command_error)
}

#[tauri::command]
pub async fn live_set_view(
    runtime: State<'_, LiveRuntime>,
    view: LiveViewState,
) -> CommandResult<()> {
    runtime.hub.set_view(view).map_err(LiveError::command_error)
}

/// The marks written over the presentation on page `page_index`, the whole list: the share's
/// viewers draw them. Temporary, kept in memory only; the list is bounded (`MAX_MARKS`,
/// `MAX_MARKS_POINTS`).
#[tauri::command]
pub async fn live_set_marks(
    runtime: State<'_, LiveRuntime>,
    page_index: usize,
    marks: Vec<LiveMark>,
) -> CommandResult<()> {
    runtime
        .hub
        .set_marks(page_index, marks)
        .map_err(LiveError::command_error)
}
