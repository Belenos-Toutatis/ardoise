//! The Xiaomi blackboard (milestone M18, docs/design/blackboard.md) against its simulated
//! tablet: adding it without registration, its sync (a page deleted only once its note is
//! written and read back, imports on request only when deletion is off), live mode (the
//! strokes written, the laser pointer, the "page stored" event, a lost link recovered), and the
//! two tablets known at once.
//!
//! Virtual time everywhere. `cargo test -p ardoise-sim --test blackboard -- --nocapture`
//! prints what each test saw.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[macro_use]
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use ardoise_core::library::Library;
use ardoise_core::note::Timing;
use ardoise_core::settings::{BoardPosition, Orientation};
use ardoise_device::blackboard::{BoardSync, PageKeeper, PageStep, Rescued};
use ardoise_device::identity::{self, DEVICE_FORMAT, DeviceRecord, HostId};
use ardoise_device::log::DiagnosticLog;
use ardoise_device::manager::Manager;
use ardoise_device::pages::{
    BLACKBOARD_PAGE, LibrarySink, board_page, board_position_of, orient_board, page_note_id,
};
use ardoise_device::rescue::{RescueKind, RescueStore};
use ardoise_device::service::{
    Connection, LastSync, LiveInput, LiveSink, LiveState, PageContext, PageStore, ServiceConfig,
    ServiceHooks, TabletOptions, TabletService, TabletStatus,
};
use ardoise_device::session::{DeviceError, DownloadedPage};
use ardoise_device::transport::TabletKind;
use ardoise_proto::live::LiveRecord;
use ardoise_proto::stroke::Point;
use ardoise_sim::{
    BoardStoredPage, PenScript, SimBoard, SimBoardConfig, SimConfig, SimDevice, SimFactory,
    SimTablet, reference_board_pages,
};

const WAIT: Duration = Duration::from_secs(30);
const ID: [u8; 6] = [0x89, 0xea, 0x78, 0x88, 0xff, 0xcb];
const NOW_MS: i64 = 1_792_843_200_000;

fn new_library() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    ardoise_core::library::init(dir.path()).unwrap();
    dir
}

/// A blackboard holding the three reference pages.
fn board_with_pages(clock: Option<Arc<ardoise_sim::VirtualClock>>) -> SimBoard {
    let config = SimBoardConfig::blackboard();
    let board = match clock {
        Some(clock) => SimBoard::with_clock(config, clock),
        None => SimBoard::new(config),
    };
    for page in reference_board_pages() {
        board.draw_page(&page);
    }
    board
}

/// The blackboard was added from this library before.
fn added_beforehand(board: &SimBoard, root: &Path) {
    let record = identity::BlackboardRecord {
        format: identity::BLACKBOARD_FORMAT,
        address: board.config().address,
        name: "Mijia LCD blackboard".into(),
        protocol: identity::BLACKBOARD_PROTOCOL.into(),
        model: "jiqid.sxb.v1".into(),
        added: "2026-11-12T20:00:00+01:00".into(),
        extra: Default::default(),
    };
    identity::save_blackboard(root, &record).unwrap();
}

/// The app's page store without the app (`LibrarySink`: written, then read back), the n-th page
/// (1-based) refused when `refuse` says so; every page offered is recorded with whether the
/// blackboard still held it at that moment.
fn library_store(
    board: SimBoard,
    refuse: Option<u16>,
    offered: Arc<Mutex<Vec<(u32, bool)>>>,
) -> PageStore {
    let count = AtomicU16::new(0);
    Box::new(
        move |root: &Path, page: DownloadedPage, context: &PageContext| {
            let n = count.fetch_add(1, Ordering::SeqCst) + 1;
            let time = u32::try_from(page.timestamp.unwrap_or(0)).unwrap_or(0);
            let still_there = board.stored_pages().iter().any(|p| p.time == time);
            offered.lock().unwrap().push((time, still_there));
            if refuse == Some(n) {
                return Err("the disk is full".into());
            }
            let library = Library::open(root).map_err(|e| e.to_string())?;
            let mut sink = LibrarySink::new(&library, "", context.size, "Calque 1", || NOW_MS)
                .with_orientation(context.orientation)
                .with_board_position(context.board_position);
            sink.store_page(page)
        },
    )
}

/// Writes `script` on the blackboard each time its live mode starts.
struct Writer {
    board: SimBoard,
    script: PenScript,
}

impl ServiceHooks for Writer {
    fn blackboard_live_started(&self) {
        self.board.draw_live(self.script.clone());
    }
}

struct Running {
    service: Arc<TabletService>,
    statuses: Receiver<TabletStatus>,
    seen: Vec<TabletStatus>,
}

impl Running {
    fn start(
        devices: Vec<SimDevice>,
        root: &Path,
        options: TabletOptions,
        hooks: Arc<dyn ServiceHooks>,
        store: PageStore,
    ) -> Running {
        Self::start_with(devices, root, options, hooks, store, None)
    }

    /// [`Running::start`] with the simulated tablets in real time (connectors that follow the
    /// computer's clock), no page store.
    fn start_in_real_time(
        devices: Vec<SimDevice>,
        root: &Path,
        options: TabletOptions,
        hooks: Arc<dyn ServiceHooks>,
    ) -> Running {
        Self::build(
            SimFactory::of(devices, true),
            root,
            options,
            hooks,
            Box::new(|_, _, _| Err("no page in this test".into())),
            None,
        )
    }

    /// [`Running::start`] with a fallback folder for the rescue copies.
    fn start_with(
        devices: Vec<SimDevice>,
        root: &Path,
        options: TabletOptions,
        hooks: Arc<dyn ServiceHooks>,
        store: PageStore,
        rescue_fallback: Option<PathBuf>,
    ) -> Running {
        Self::build(
            SimFactory::of(devices, false),
            root,
            options,
            hooks,
            store,
            rescue_fallback,
        )
    }

    fn build(
        factory: SimFactory,
        root: &Path,
        options: TabletOptions,
        hooks: Arc<dyn ServiceHooks>,
        store: PageStore,
        rescue_fallback: Option<PathBuf>,
    ) -> Running {
        let (sender, statuses) = mpsc::channel();
        let sender = Mutex::new(sender);
        let config = ServiceConfig {
            library: Some(root.to_owned()),
            identity_root: Some(root.to_owned()),
            options,
            simulated: true,
            rescue_fallback,
        };
        let service = TabletService::start(
            config,
            Box::new(factory),
            hooks,
            Box::new(move |status| {
                let _ = sender.lock().unwrap().send(status.clone());
            }),
            store,
        );
        Running {
            service: Arc::new(service),
            statuses,
            seen: Vec::new(),
        }
    }

    fn wait(&mut self, what: impl Fn(&TabletStatus) -> bool) -> TabletStatus {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.statuses.recv_timeout(left) {
                Ok(status) => {
                    self.seen.push(status.clone());
                    if what(&status) {
                        return status;
                    }
                }
                Err(_) => panic!(
                    "status not reached; last: {:#?}",
                    self.seen.last().or(Some(&self.service.status()))
                ),
            }
        }
    }
}

struct ChannelSink(Sender<LiveInput>);

impl LiveSink for ChannelSink {
    fn input(&mut self, input: LiveInput) {
        let _ = self.0.send(input);
    }
}

fn notes(root: &Path) -> Vec<PathBuf> {
    let listing = Library::open(root).unwrap().list();
    assert!(listing.problems.is_empty(), "{:?}", listing.problems);
    listing.notes.into_iter().map(|n| n.path).collect()
}

fn options(auto_sync: bool, delete_after_import: bool) -> TabletOptions {
    TabletOptions {
        auto_sync,
        delete_after_import,
        ..TabletOptions::default()
    }
}

#[test]
fn adding_the_blackboard_then_its_pages_become_dated_notes() {
    let _report = common::report("blackboard: add it, then the automatic sync");
    let library = new_library();
    let board = board_with_pages(None);
    let times: Vec<u32> = board.stored_pages().iter().map(|p| p.time).collect();
    let offered = Arc::new(Mutex::new(Vec::new()));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        library_store(board.clone(), None, offered.clone()),
    );
    run.wait(|s| s.connection == Connection::NotRegistered);
    // Nothing known: the blackboard is not connected to by itself.
    assert_eq!(board.stats().connections, 0);
    assert_eq!(
        run.service.add_blackboard("00:00:5E:00:53:B1"),
        Err(DeviceError::TabletNotFound(
            "00:00:5E:00:53:B1 was not heard by the search".into()
        ))
    );

    run.service.find_blackboards();
    let found = run.wait(|s| s.board_search.as_ref().is_some_and(|b| !b.found.is_empty()));
    assert_eq!(found.connection, Connection::Adding);
    let heard = &found.board_search.as_ref().unwrap().found[0];
    assert_eq!(heard.address, "00:00:5E:00:53:B1");
    assert_eq!(heard.name.as_deref(), Some("xiaomi.dev.ble"));
    run.service.add_blackboard("00:00:5e:00:53:b1").unwrap();
    let status = run.wait(|s| s.last_sync.is_some());
    say!("after the sync: {:?}", status.last_sync);

    // Saved next to device.json, which stays absent (an older Ardoise sees no tablet).
    let saved = identity::load_blackboard(library.path()).unwrap().unwrap();
    assert_eq!(saved.address, "00:00:5E:00:53:B1");
    assert_eq!(saved.protocol, "xiaomi-blackboard");
    assert!(identity::load(library.path()).unwrap().is_none());
    assert_eq!(status.known.len(), 1);
    assert_eq!(status.known[0].kind, TabletKind::Blackboard);
    assert_eq!(status.registered, None);

    // Connected, information read, three pages imported and deleted, each after its note.
    assert!(
        run.seen.iter().any(
            |s| s.connection == Connection::Syncing && s.active == Some(TabletKind::Blackboard)
        )
    );
    let device = status.device.clone().unwrap();
    assert_eq!(device.kind, TabletKind::Blackboard);
    assert_eq!(device.battery_percent, 90);
    assert_eq!((device.width, device.height), (20_500, 27_200));
    assert_eq!(device.stored_pages, 0);
    assert!(device.memory.is_some());
    let last = status.last_sync.unwrap();
    assert_eq!((last.saved.len(), last.deleted), (3, 3));
    assert_eq!(last.error, None);
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(
        *offered.lock().unwrap(),
        times.iter().map(|t| (*t, true)).collect::<Vec<_>>()
    );

    // The notes: dated by the page's time, portrait, synthesised times.
    let opened = Library::open(library.path()).unwrap();
    let mut created: Vec<i64> = notes(library.path())
        .iter()
        .map(|path| {
            let note = opened.read(path).unwrap().file.note;
            assert_eq!(note.page, BLACKBOARD_PAGE);
            assert_eq!(note.timing, Timing::Synthesized);
            assert!(!note.strokes.is_empty());
            note.created
        })
        .collect();
    created.sort_unstable();
    assert_eq!(
        created,
        times
            .iter()
            .map(|t| i64::from(*t) * 1000)
            .collect::<Vec<_>>()
    );
    // The tablet's clock was set at the connection; nothing else was ever written to it.
    let stats = board.stats();
    say!("blackboard: {stats:?}");
    assert_eq!(stats.unknown_requests, 0);
    assert_eq!((stats.downloads, stats.deletes), (3, 3));
    run.service.shutdown();
}

#[test]
fn a_page_is_deleted_only_after_its_note_is_written_and_checked() {
    let _report = common::report("blackboard: a page that cannot be saved stays on the tablet");
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    let offered = Arc::new(Mutex::new(Vec::new()));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        library_store(board.clone(), Some(2), offered.clone()),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.unwrap();
    say!("{last:?}");
    assert_eq!((last.saved.len(), last.deleted), (1, 1));
    assert_eq!(last.error.as_ref().unwrap().code, "libraryAccess");
    // The second page was offered while still on the tablet, refused, and kept there.
    assert_eq!(board.stored_page_count(), 2);
    assert!(offered.lock().unwrap().iter().all(|(_, there)| *there));
    assert_eq!(notes(library.path()).len(), 1);

    // On request, the rest comes, without the first one twice.
    run.service.sync_now(false).unwrap();
    let status = run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.error.is_none()));
    assert_eq!(status.last_sync.unwrap().deleted, 2);
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(notes(library.path()).len(), 3);
    run.service.shutdown();
}

#[test]
fn without_deletion_the_pages_come_on_a_confirmed_request_only_and_still_leave_the_tablet() {
    let _report = common::report("blackboard: delete after import off");
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    let offered = Arc::new(Mutex::new(Vec::new()));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        options(true, false),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        library_store(board.clone(), None, offered.clone()),
    );
    let connected = run.wait(|s| s.connection == Connection::Connected);
    assert_eq!(connected.device.unwrap().stored_pages, 3);
    // No automatic sync.
    assert!(run.seen.iter().all(|s| s.connection != Connection::Syncing));
    assert_eq!(board.stats().downloads, 0);
    // Without confirming the deletion: refused, nothing done.
    assert_eq!(
        run.service.sync_now(false),
        Err(DeviceError::BlackboardConfirmDelete)
    );
    assert_eq!(board.stats().downloads, 0);
    run.service.sync_now(true).unwrap();
    let status = run.wait(|s| s.last_sync.is_some());
    assert_eq!(status.last_sync.unwrap().deleted, 3);
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(notes(library.path()).len(), 3);
    run.service.shutdown();
}

/// A short handwriting: hovering, two strokes, the pen leaving between them.
fn handwriting() -> PenScript {
    let line = |y: u16, pressure: u16, n: u16| -> Vec<Point> {
        (0..n)
            .map(|i| Point {
                x: 3000 + i * 40,
                y,
                pressure,
            })
            .collect()
    };
    let mut first = line(5000, 0, 6);
    first.extend(line(5000, 800, 30));
    let mut second = line(9000, 0, 3);
    second.extend(line(9000, 1500, 25));
    PenScript::new()
        .near(first)
        .away(Duration::from_millis(300))
        .near(second)
        .away(Duration::from_millis(200))
}

/// Reads live inputs until `what` accepts one; returns the records before it.
fn records_until(
    inputs: &Receiver<LiveInput>,
    what: impl Fn(&LiveInput) -> bool,
) -> (LiveInput, Vec<LiveRecord>) {
    let mut records = Vec::new();
    loop {
        let input = inputs.recv_timeout(WAIT).expect("live input in time");
        if what(&input) {
            return (input, records);
        }
        if let LiveInput::Records { records: r, .. } = &input {
            records.extend(r.iter().copied());
        }
    }
}

fn touching(records: &[LiveRecord]) -> Vec<(u16, u16, u16)> {
    records
        .iter()
        .filter_map(|r| match r {
            LiveRecord::Pen(p) if p.pressure > 0 => Some((p.x, p.y, p.pressure)),
            _ => None,
        })
        .collect()
}

#[test]
fn live_mode_gives_the_strokes_written_and_goes_on_when_a_page_is_stored() {
    let _report = common::report("blackboard: live mode");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let script = handwriting();
    let expected: Vec<(u16, u16, u16)> = script
        .points()
        .filter(|p| p.pressure > 0)
        .map(|p| (p.x, p.y, p.pressure))
        .collect();
    let offered = Arc::new(Mutex::new(Vec::new()));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions {
            // The Slate's: not used by the blackboard (its own position is upright).
            orientation: Orientation::PortraitLeft,
            ..TabletOptions::default()
        },
        Arc::new(Writer {
            board: board.clone(),
            script,
        }),
        library_store(board.clone(), None, offered),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    assert_eq!(
        started,
        LiveInput::Started {
            width: 20_500,
            height: 27_200,
            orientation: Orientation::Landscape,
            kind: TabletKind::Blackboard,
        }
    );
    run.wait(|s| s.connection == Connection::Live && s.active == Some(TabletKind::Blackboard));
    // Everything the hand wrote, in order: touching records exactly, hovering ones for the
    // pointer, the pen leaving twice.
    let mut received = Vec::new();
    while touching(&received).len() < expected.len() {
        let input = inputs.recv_timeout(WAIT).expect("records in time");
        if let LiveInput::Records { records, .. } = input {
            received.extend(records);
        }
    }
    assert_eq!(touching(&received), expected);
    assert!(
        received
            .iter()
            .any(|r| matches!(r, LiveRecord::Pen(p) if p.pressure == 0))
    );
    say!("{} records received live", received.len());

    // The store button during live mode: the page is stored, live mode goes on.
    board.press_store();
    board.draw_live(handwriting());
    let mut more = Vec::new();
    while touching(&more).len() < expected.len() {
        match inputs.recv_timeout(WAIT).expect("records in time") {
            LiveInput::Records { records, .. } => more.extend(records),
            LiveInput::State(state) => panic!("live mode interrupted: {state:?}"),
            _ => {}
        }
    }
    assert_eq!(touching(&more), expected);
    assert_eq!(board.stats().page_stored_events, 1);
    run.service.stop_live();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    // Afterwards the stored page is counted and imported (deletion on): a safe duplicate of the
    // live note.
    let status = run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.saved.len() == 1));
    assert_eq!(status.device.unwrap().stored_pages, 0);
    assert_eq!(board.stored_page_count(), 0);
    run.service.shutdown();
}

#[test]
fn a_link_lost_during_live_mode_is_recovered() {
    let _report = common::report("blackboard: link lost during live mode");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(Writer {
            board: board.clone(),
            script: handwriting(),
        }),
        Box::new(|_, _, _| Err("no page in this test".into())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    let (_, before) = records_until(&inputs, |i| matches!(i, LiveInput::Records { .. }));
    assert!(before.is_empty());
    board.disconnect_after(Duration::from_millis(100));
    let (_, _) = records_until(&inputs, |i| *i == LiveInput::State(LiveState::Reconnecting));
    let (_, _) = records_until(&inputs, |i| *i == LiveInput::State(LiveState::Live));
    // Records flow again on the new link.
    let (_, _) = records_until(&inputs, |i| matches!(i, LiveInput::Records { .. }));
    let stats = board.stats();
    say!("blackboard: {stats:?}");
    assert_eq!(stats.links_lost, 1);
    assert_eq!(stats.connections, 2);
    run.wait(|s| s.connection == Connection::Live);
    run.service.stop_live();
    run.service.shutdown();
}

#[test]
fn both_tablets_known_the_one_switched_on_connects_and_the_slate_goes_first() {
    let _report = common::report("two tablets: whichever is on");
    let library = new_library();
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = SimBoard::with_clock(SimBoardConfig::blackboard(), tablet.clock());
    // Both known from this library.
    tablet.set_registered_id(Some(ID));
    let config = tablet.config();
    identity::save(
        library.path(),
        &DeviceRecord {
            format: DEVICE_FORMAT,
            uuid: HostId(ID),
            address: config.address.clone(),
            name: config.name.clone(),
            protocol: "slate".into(),
            width: config.width,
            height: config.height,
            registered: "2026-10-24T14:00:00+02:00".into(),
            extra: Default::default(),
        },
    )
    .unwrap();
    added_beforehand(&board, library.path());
    tablet.power_off();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        Box::new(|_, _, _| Err("no page in this test".into())),
    );
    let status = run.wait(|s| s.connection == Connection::Connected);
    assert_eq!(status.active, Some(TabletKind::Blackboard));
    assert_eq!(
        status.known.iter().map(|k| k.kind).collect::<Vec<_>>(),
        [TabletKind::Slate, TabletKind::Blackboard]
    );
    // Renaming is the Slate's.
    assert_eq!(
        run.service.rename("Classe"),
        Err(DeviceError::NotSupported(
            "the blackboard has no name to change"
        ))
    );
    assert_eq!(run.service.set_time(), Ok(0));
    // The Slate is switched on (its button pressed): it gets the link at the next look.
    tablet.power_on();
    tablet.clock().advance(Duration::from_secs(11));
    let status =
        run.wait(|s| s.connection == Connection::Connected && s.active == Some(TabletKind::Slate));
    assert_eq!(status.device.unwrap().kind, TabletKind::Slate);
    assert!(!board.is_connected());
    // Forgetting the blackboard keeps the Slate connected and known.
    run.service.forget_blackboard().unwrap();
    let status = run.wait(|s| s.known.len() == 1);
    assert_eq!(status.known[0].kind, TabletKind::Slate);
    assert_eq!(status.active, Some(TabletKind::Slate));
    assert!(identity::load_blackboard(library.path()).unwrap().is_none());
    assert!(identity::load(library.path()).unwrap().is_some());
    run.service.shutdown();
}

#[test]
fn a_search_that_hears_nothing_ends_with_a_translated_error() {
    let _report = common::report("blackboard: nothing nearby");
    let library = new_library();
    let board = SimBoard::blackboard();
    board.power_off();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board)),
        Box::new(|_, _, _| Err("no page in this test".into())),
    );
    run.wait(|s| s.connection == Connection::NotRegistered);
    run.service.find_blackboards();
    run.wait(|s| s.connection == Connection::Adding);
    let status = run.wait(|s| s.connection == Connection::NotRegistered);
    assert_eq!(status.error.unwrap().code, "blackboardNotFound");
    assert_eq!(status.board_search, None);
    // A search can be cancelled too.
    run.service.find_blackboards();
    run.wait(|s| s.connection == Connection::Adding);
    run.service.cancel();
    let status = run.wait(|s| s.connection == Connection::NotRegistered);
    assert_eq!(status.board_search, None);
    run.service.shutdown();
}

// --- the service's sync of the blackboard, fault by fault (the app's own per-page step) -------

/// The service, for actions a test runs on the worker's thread (in a page store, a fault).
#[derive(Clone, Default)]
struct Later(Arc<OnceLock<Weak<TabletService>>>);

impl Later {
    fn set(&self, run: &Running) {
        let _ = self.0.set(Arc::downgrade(&run.service));
    }

    fn service(&self) -> Arc<TabletService> {
        self.0
            .get()
            .and_then(Weak::upgrade)
            .expect("the service runs")
    }
}

/// The page store of the app without the app ([`LibrarySink`]), running `before` first with
/// the 1-based number of the page offered.
fn store_with(before: impl Fn(u16) -> Result<(), String> + Send + 'static) -> PageStore {
    let count = AtomicU16::new(0);
    Box::new(
        move |root: &Path, page: DownloadedPage, context: &PageContext| {
            let n = count.fetch_add(1, Ordering::SeqCst) + 1;
            before(n)?;
            let library = Library::open(root).map_err(|e| e.to_string())?;
            let mut sink = LibrarySink::new(&library, "", context.size, "Calque 1", || NOW_MS)
                .with_orientation(context.orientation)
                .with_board_position(context.board_position);
            sink.store_page(page)
        },
    )
}

/// The bytes kept with each note of the library (`original.bin`), sorted.
fn kept_bytes(root: &Path) -> Vec<Vec<u8>> {
    let library = Library::open(root).unwrap();
    let mut kept: Vec<Vec<u8>> = notes(root)
        .iter()
        .map(|path| {
            library
                .read(path)
                .unwrap()
                .file
                .original
                .expect("the page's bytes are kept")
        })
        .collect();
    kept.sort();
    kept
}

fn sorted(pages: &[BoardStoredPage]) -> Vec<Vec<u8>> {
    let mut bytes: Vec<Vec<u8>> = pages.iter().map(|page| page.bytes.clone()).collect();
    bytes.sort();
    bytes
}

/// Another sync ended than `before` (the `last_sync` of an earlier status).
fn synced_after(status: &TabletStatus, before: &Option<LastSync>) -> bool {
    status.last_sync.is_some() && status.last_sync != *before
}

fn last_at(status: &TabletStatus) -> Option<LastSync> {
    status.last_sync.clone()
}

#[test]
fn a_stalled_transfer_is_retried_on_a_fresh_link_and_a_second_stall_keeps_the_page() {
    let _report = common::report("blackboard: a stalled transfer, once then twice");
    let library = new_library();
    let board = board_with_pages(None);
    let pages = board.stored_pages();
    added_beforehand(&board, library.path());
    // The first download stops after 100 bytes: tried again on a fresh link.
    board.stall_next_download(100);
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    say!("stalled once: {last:?}, {:?}", board.stats());
    assert_eq!((last.saved.len(), last.deleted, last.error), (3, 3, None));
    assert_eq!(
        board.stats().connections,
        2,
        "the retry ran on a fresh link"
    );
    assert!(
        kept_bytes(library.path()) == sorted(&pages),
        "every page as stored"
    );

    // Twice: a typed error, the page stays, nothing wrong kept.
    board.stall_next_download(70);
    board.stall_next_download(140);
    let before = last_at(&status);
    board.draw_page(&reference_board_pages()[0]);
    let status = run.wait(|s| synced_after(s, &before));
    let last = status.last_sync.clone().unwrap();
    say!("stalled twice: {last:?}");
    assert_eq!(last.error.as_ref().unwrap().code, "transferIncomplete");
    assert_eq!((last.saved.len(), last.deleted), (0, 0));
    assert_eq!(board.stored_page_count(), 1);
    assert_eq!(notes(library.path()).len(), 3);
    // The stream was dirty: the blackboard stays connected; the link is opened again only when
    // the stream is next needed (docs/design/blackboard.md §9.4), here the next sync.
    std::thread::sleep(Duration::from_millis(300));
    let status = run.service.status();
    assert_eq!(status.connection, Connection::Connected);
    assert_eq!(status.active, Some(TabletKind::Blackboard));
    assert_eq!(board.stats().connections, 3);
    let before = last_at(&status);
    run.service.sync_now(false).unwrap();
    let status = run.wait(|s| synced_after(s, &before));
    assert_eq!(status.last_sync.unwrap().error, None);
    assert_eq!(board.stats().connections, 4, "a fresh link first");
    assert_eq!(notes(library.path()).len(), 4);
    run.service.shutdown();
}

#[test]
fn the_rest_of_an_earlier_transfer_never_joins_another_page() {
    let _report = common::report("blackboard: late bytes of a stalled transfer");
    let library = new_library();
    let board = board_with_pages(None);
    let first = board.stored_pages();
    added_beforehand(&board, library.path());
    // The review's first case: 140 bytes (20 whole records), a stall, the rest late. Retried on
    // the same link, the rest followed by the retry's first 140 bytes would make the page's
    // size, whole records of known statuses, in the wrong order.
    board.delay_next_download(140);
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    say!("late rest: {last:?}, {:?}", board.stats());
    assert_eq!((last.saved.len(), last.deleted, last.error), (3, 3, None));
    assert!(
        kept_bytes(library.path()) == sorted(&first),
        "every page as stored"
    );

    // The second case: a page entirely late. Its bytes would have completed the retry's count,
    // then the retry's own bytes would have become the start of the next page.
    let before = last_at(&status);
    board.delay_next_download(0);
    for page in reference_board_pages().iter().take(2) {
        board.draw_page(page);
    }
    let second = board.stored_pages();
    assert_eq!(second.len(), 2);
    let status = run.wait(|s| {
        synced_after(s, &before) && s.device.as_ref().is_some_and(|d| d.stored_pages == 0)
    });
    let last = status.last_sync.clone().unwrap();
    say!("late page: {last:?}, {:?}", board.stats());
    assert_eq!(last.error, None);
    let mut all = first.clone();
    all.extend(second);
    assert!(
        kept_bytes(library.path()) == sorted(&all),
        "every page as stored"
    );
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(board.stats().unknown_requests, 0);
    run.service.shutdown();
}

#[test]
fn a_cancelled_download_leaves_no_phantom_record_in_live_mode() {
    let _report = common::report("blackboard: cancel a download, then live mode");
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    let script = handwriting();
    let written: Vec<(u16, u16)> = script.points().map(|p| (p.x, p.y)).collect();
    let expected: Vec<(u16, u16, u16)> = script
        .points()
        .filter(|p| p.pressure > 0)
        .map(|p| (p.x, p.y, p.pressure))
        .collect();
    let later = Later::default();
    let (sender, inputs) = mpsc::channel();
    // The teacher cancels the sync to go live, in the middle of the first download. The page
    // comes over time, as from the real tablet: without the fresh link, the rest of it would
    // arrive after live mode started on the same link, and pass for pen records.
    board.pace_downloads(Duration::from_millis(10));
    let service = later.clone();
    board.on_next_download(move || {
        let service = service.service();
        service.cancel();
        service.start_live(Box::new(ChannelSink(sender)));
    });
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(Writer {
            board: board.clone(),
            script,
        }),
        store_with(|_| Ok(())),
    );
    later.set(&run);
    run.wait(|s| s.connection == Connection::Live);
    let mut received = Vec::new();
    while touching(&received).len() < expected.len() {
        match inputs.recv_timeout(WAIT).expect("records in time") {
            LiveInput::Records { records, .. } => received.extend(records),
            LiveInput::State(LiveState::Stopped) => panic!("live mode stopped"),
            _ => {}
        }
    }
    say!(
        "{} records received live, {:?}",
        received.len(),
        board.stats()
    );
    // Only what the hand wrote: the rest of the page cut short never passes for pen records.
    assert_eq!(touching(&received), expected);
    for record in &received {
        if let LiveRecord::Pen(point) = record {
            assert!(written.contains(&(point.x, point.y)), "a phantom record");
        }
    }
    // Live mode asked while the tablet holds pages, the sync allowed: they are fetched first
    // (SPEC §4.2), on the fresh link, then live mode starts.
    let status = run.service.status();
    let last = status.last_sync.unwrap();
    assert_eq!((last.saved.len(), last.deleted, last.error), (3, 3, None));
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(
        board.stats().connections,
        2,
        "a fresh link before live mode"
    );
    run.service.stop_live();
    run.service.shutdown();
}

#[test]
fn a_slow_delete_is_waited_for_and_an_ignored_one_stops_the_sync() {
    let _report = common::report("blackboard: slow and ignored deletes");
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    // The tablet takes 200 ms to erase the first page: described again once, a little later.
    board.delay_next_delete(Duration::from_millis(200));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    assert_eq!((last.saved.len(), last.deleted, last.error), (3, 3, None));
    assert_eq!(board.stored_page_count(), 0);

    // A delete the tablet ignores: the sync stops instead of importing the page again.
    board.ignore_next_delete();
    let before = last_at(&status);
    for page in reference_board_pages().iter().take(2) {
        board.draw_page(page);
    }
    let status = run.wait(|s| synced_after(s, &before));
    let last = status.last_sync.clone().unwrap();
    say!("ignored delete: {last:?}");
    assert_eq!(last.error.as_ref().unwrap().code, "pageNotDeleted");
    assert_eq!((last.saved.len(), last.deleted), (1, 0));
    assert_eq!(board.stored_page_count(), 2, "nothing lost");
    assert_eq!(status.device.unwrap().stored_pages, 2);
    assert_eq!(notes(library.path()).len(), 4);
    run.service.shutdown();
}

#[test]
fn an_unreadable_page_is_refused_and_stays_on_the_tablet() {
    let _report = common::report("blackboard: a page that is not records");
    let library = new_library();
    let board = SimBoard::blackboard();
    let pages = reference_board_pages();
    board.draw_page(&pages[0]);
    // Ten bytes: not whole records.
    board.store_raw_page(vec![0xa1, 1, 2, 3, 4, 5, 6, 0xa1, 1, 2]);
    board.draw_page(&pages[1]);
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    say!("{last:?}");
    let error = last.error.as_ref().unwrap();
    assert_eq!(error.code, "pageUnreadable");
    assert!(
        error
            .message
            .ends_with("1 records, 0 of an unknown status, 3 bytes of a partial record"),
        "{}",
        error.message
    );
    assert_eq!((last.saved.len(), last.deleted), (1, 1));
    assert_eq!(
        board.stored_page_count(),
        2,
        "the unreadable page and the next stay"
    );
    assert_eq!(notes(library.path()).len(), 1);
    // The diagnostic log has the reason, in counts.
    assert_eq!(run.service.status().connection, Connection::Connected);
    run.service.shutdown();
    let diagnostics = library.path().join("_ardoise").join("diagnostics");
    let logs: String = std::fs::read_dir(&diagnostics)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(logs.contains("3 bytes of a partial record"));
}

#[test]
fn the_status_names_the_blackboard_after_each_kind_of_sync() {
    let _report = common::report("blackboard: the status after a sync");
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    let later = Later::default();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    later.set(&run);
    let connected = |s: &TabletStatus| {
        s.connection == Connection::Connected && s.active == Some(TabletKind::Blackboard)
    };
    // The automatic sync at the connection: connected afterwards, the pages left going down.
    let status = run.wait(|s| s.last_sync.is_some());
    assert!(connected(&status), "{status:?}");
    let left: Vec<u16> = run
        .seen
        .iter()
        .filter(|s| s.connection == Connection::Syncing)
        .filter_map(|s| s.device.as_ref().map(|d| d.stored_pages))
        .collect();
    say!("pages left while syncing: {left:?}");
    assert!(left.contains(&2) && left.contains(&1), "{left:?}");

    // An explicit sync of nothing.
    let before = last_at(&status);
    run.service.sync_now(false).unwrap();
    let status = run.wait(|s| synced_after(s, &before));
    assert_eq!(status.last_sync.as_ref().unwrap().saved.len(), 0);
    assert!(connected(&status), "{status:?}");

    // An explicit sync of pages, with deletion off: confirmed.
    let options = options(true, false);
    run.service.set_options(options);
    run.wait(|s| s.options == options);
    for page in reference_board_pages().iter().take(2) {
        board.draw_page(page);
    }
    run.wait(|s| s.device.as_ref().is_some_and(|d| d.stored_pages == 2));
    let before = last_at(&run.service.status());
    assert_eq!(
        run.service.sync_now(false),
        Err(DeviceError::BlackboardConfirmDelete)
    );
    run.service.sync_now(true).unwrap();
    let status = run.wait(|s| synced_after(s, &before));
    assert_eq!(status.last_sync.as_ref().unwrap().deleted, 2);
    assert!(connected(&status), "{status:?}");

    // A cancelled sync: still connected; its stream was dirty, so the next sync opens the link
    // again first.
    for page in reference_board_pages().iter().take(2) {
        board.draw_page(page);
    }
    run.wait(|s| s.device.as_ref().is_some_and(|d| d.stored_pages == 2));
    let service = later.clone();
    board.on_next_download(move || service.service().cancel());
    let links = board.stats().connections;
    let before = last_at(&run.service.status());
    run.service.sync_now(true).unwrap();
    let status = run.wait(|s| synced_after(s, &before));
    let last = status.last_sync.clone().unwrap();
    assert_eq!((last.deleted, last.error), (0, None));
    assert!(connected(&status), "{status:?}");
    assert_eq!(status.device.as_ref().unwrap().stored_pages, 2);
    assert_eq!(board.stored_page_count(), 2);
    assert_eq!(
        board.stats().connections,
        links,
        "not while nothing needs the stream"
    );
    let before = last_at(&status);
    run.service.sync_now(true).unwrap();
    let status = run.wait(|s| synced_after(s, &before));
    assert_eq!(status.last_sync.as_ref().unwrap().deleted, 2);
    assert!(connected(&status), "{status:?}");
    assert_eq!(board.stats().connections, links + 1);
    run.service.shutdown();
}

#[test]
fn a_page_stored_during_a_failed_sync_is_counted_at_once() {
    let _report = common::report("blackboard: the page stored event during a sync");
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    let pressed = board.clone();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        // The user stores a page with the button while the first is saved (the event is taken
        // in before the second page); the second page cannot be saved.
        store_with(move |n| {
            if n == 1 {
                pressed.draw_page(&reference_board_pages()[0]);
            }
            if n == 2 {
                return Err("the disk is full".into());
            }
            Ok(())
        }),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    assert_eq!(
        status.last_sync.unwrap().error.unwrap().code,
        "libraryAccess"
    );
    // Counted at once (the virtual clock stands still while the link is idle): synced again.
    let status = run.wait(|s| {
        s.last_sync.as_ref().is_some_and(|l| l.error.is_none())
            && s.device.as_ref().is_some_and(|d| d.stored_pages == 0)
    });
    say!("{:?}", status.last_sync);
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(notes(library.path()).len(), 4);
    run.service.shutdown();
}

/// A Slate registered from `root`, with the identity `ID`.
fn slate_known(tablet: &SimTablet, root: &Path) {
    tablet.set_registered_id(Some(ID));
    let config = tablet.config();
    identity::save(
        root,
        &DeviceRecord {
            format: DEVICE_FORMAT,
            uuid: HostId(ID),
            address: config.address.clone(),
            name: config.name.clone(),
            protocol: "slate".into(),
            width: config.width,
            height: config.height,
            registered: "2026-10-24T14:00:00+02:00".into(),
            extra: Default::default(),
        },
    )
    .unwrap();
}

/// Waits until the virtual clock moved `by` (the worker searching meanwhile).
fn searched_for(clock: &ardoise_sim::VirtualClock, by: Duration) {
    let until = clock.monotonic() + by;
    let deadline = Instant::now() + WAIT;
    while clock.monotonic() < until {
        assert!(Instant::now() < deadline, "the worker does not search");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn live_mode_resumes_only_on_the_tablet_it_started_on() {
    let _report = common::report("two tablets: live mode keeps its tablet");
    let library = new_library();
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = SimBoard::with_clock(SimBoardConfig::blackboard(), tablet.clock());
    slate_known(&tablet, library.path());
    added_beforehand(&board, library.path());
    board.power_off();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected && s.active == Some(TabletKind::Slate));
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    let config = tablet.config();
    assert!(
        matches!(started, LiveInput::Started { width, height, .. } if (width, height) == (config.width, config.height))
    );
    run.wait(|s| s.connection == Connection::Live);

    // The Slate goes away; the blackboard, switched on, is not taken for it.
    board.power_on();
    tablet.power_off();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Reconnecting));
    searched_for(&tablet.clock(), Duration::from_secs(60));
    assert_eq!(board.stats().connections, 0, "the blackboard is left alone");
    tablet.power_on();
    let (next, _) = records_until(&inputs, |i| {
        matches!(
            i,
            LiveInput::State(LiveState::Live) | LiveInput::Started { .. }
        )
    });
    assert_eq!(
        next,
        LiveInput::State(LiveState::Live),
        "the same page goes on"
    );
    run.wait(|s| s.connection == Connection::Live && s.active == Some(TabletKind::Slate));
    run.service.stop_live();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    run.service.shutdown();

    // The other way: live mode on the blackboard, the Slate switched on while it is away.
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = SimBoard::with_clock(SimBoardConfig::blackboard(), tablet.clock());
    slate_known(&tablet, library.path());
    tablet.power_off();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected && s.active == Some(TabletKind::Blackboard));
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    assert!(matches!(
        started,
        LiveInput::Started {
            width: 20_500,
            height: 27_200,
            ..
        }
    ));
    tablet.power_on();
    board.power_off();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Reconnecting));
    searched_for(&tablet.clock(), Duration::from_secs(60));
    assert_eq!(tablet.stats().connections, 0, "the Slate is left alone");
    board.power_on();
    let (next, _) = records_until(&inputs, |i| {
        matches!(
            i,
            LiveInput::State(LiveState::Live) | LiveInput::Started { .. }
        )
    });
    assert_eq!(next, LiveInput::State(LiveState::Live));
    run.wait(|s| s.connection == Connection::Live && s.active == Some(TabletKind::Blackboard));
    run.service.stop_live();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    run.service.shutdown();

    // Live mode asked with nothing connected takes the first tablet that connects.
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = SimBoard::with_clock(SimBoardConfig::blackboard(), tablet.clock());
    slate_known(&tablet, library.path());
    tablet.power_off();
    board.power_off();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Searching);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Waiting));
    board.power_on();
    let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    assert!(matches!(
        started,
        LiveInput::Started {
            width: 20_500,
            height: 27_200,
            ..
        }
    ));
    run.service.stop_live();
    run.service.shutdown();
}

#[test]
fn the_blackboards_pages_are_deleted_only_with_a_permission() {
    let _report = common::report("blackboard: who may delete its pages");
    let off = options(true, false);

    // Both known, nothing connected, deletion off: a sync asked (for the Slate) does nothing
    // for the blackboard that connects, and keeps waiting for the Slate (Q28).
    let library = new_library();
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = board_with_pages(Some(tablet.clock()));
    slate_known(&tablet, library.path());
    added_beforehand(&board, library.path());
    tablet.power_off();
    board.power_off();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        off,
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Searching);
    run.service.sync_now(false).unwrap();
    run.wait(|s| s.pending == Some(ardoise_device::service::Pending::SlateSync));
    board.power_on();
    let status = run.wait(|s| s.connection == Connection::Connected);
    assert_eq!(status.active, Some(TabletKind::Blackboard));
    assert_eq!(
        status.pending,
        Some(ardoise_device::service::Pending::SlateSync)
    );
    assert_eq!(status.error, None);
    assert_eq!((board.stats().downloads, board.stored_page_count()), (0, 3));
    run.service.shutdown();

    // Deletion on at the start, a lost link, deletion turned off meanwhile: the sync resumed
    // does not delete.
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    let later = Later::default();
    let (dropped, service) = (board.clone(), later.clone());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(move |n| {
            if n == 1 {
                dropped.disconnect_at_next_request();
                service.service().set_options(off);
            }
            Ok(())
        }),
    );
    later.set(&run);
    let status = run.wait(|s| s.last_sync.is_some());
    assert_eq!(
        status.last_sync.unwrap().error.unwrap().code,
        "tabletNotConnected"
    );
    run.wait(|s| s.connection == Connection::Connected && s.options == off);
    let status = run.wait(|s| s.connection == Connection::Connected && s.pending.is_none());
    assert!(
        run.seen
            .iter()
            .filter(|s| s.connection == Connection::Syncing)
            .count()
            > 0
    );
    assert_eq!(status.device.unwrap().stored_pages, 3);
    assert_eq!(board.stats().downloads, 1);
    assert_eq!(
        board.stored_page_count(),
        3,
        "the first page kept, not deleted"
    );
    assert_eq!(notes(library.path()).len(), 1);
    run.service.shutdown();

    // A confirmed sync whose link drops before its first page goes on at the reconnection.
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        off,
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.disconnect_at_next_request();
    run.service.sync_now(true).unwrap();
    let status = run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.deleted == 3));
    assert_eq!(status.last_sync.unwrap().error, None);
    assert_eq!(board.stats().connections, 2);
    assert_eq!(board.stored_page_count(), 0);
    run.service.shutdown();

    // A confirmed sync goes on into the library chosen meanwhile.
    let library = new_library();
    let other = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    let later = Later::default();
    let (service, root, moved) = (
        later.clone(),
        library.path().to_owned(),
        other.path().to_owned(),
    );
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        off,
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(move |n| {
            if n == 1 {
                service
                    .service()
                    .set_library(Some(moved.clone()), Some(root.clone()));
            }
            Ok(())
        }),
    );
    later.set(&run);
    run.wait(|s| s.connection == Connection::Connected);
    run.service.sync_now(true).unwrap();
    run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.deleted == 2));
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(
        (notes(library.path()).len(), notes(other.path()).len()),
        (1, 2)
    );
    run.service.shutdown();
}

/// The permission of a sync under way: « delete after import » turned off ends the one that ran
/// because the option was on, between two pages; the one the user confirmed goes to its end.
#[test]
fn turning_deletion_off_during_a_sync_ends_it_unless_the_deletion_was_confirmed() {
    let _report = common::report("blackboard: deletion turned off during a sync");
    let (on, off) = (options(false, true), options(false, false));
    for (confirmed, deleted) in [(false, 1), (true, 3)] {
        let library = new_library();
        let board = board_with_pages(None);
        added_beforehand(&board, library.path());
        let later = Later::default();
        let service = later.clone();
        let mut run = Running::start(
            vec![SimDevice::Board(board.clone())],
            library.path(),
            if confirmed { off } else { on },
            Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
            store_with(move |n| {
                if n == 1 {
                    // For the confirmed sync, turned on then off again.
                    service.service().set_options(on);
                    service.service().set_options(off);
                }
                Ok(())
            }),
        );
        later.set(&run);
        run.wait(|s| s.connection == Connection::Connected);
        run.service.sync_now(confirmed).unwrap();
        let status = run.wait(|s| s.last_sync.is_some());
        let last = status.last_sync.unwrap();
        assert_eq!(
            (last.saved.len(), last.deleted, last.error),
            (deleted, u16::try_from(deleted).unwrap(), None),
            "confirmed: {confirmed}"
        );
        assert_eq!((status.options, status.pending), (off, None));
        assert_eq!(status.connection, Connection::Connected);
        assert_eq!(board.stored_page_count(), 3 - deleted);
        assert_eq!(notes(library.path()).len(), deleted);
        say!("confirmed: {confirmed}: {deleted} of 3 pages deleted");
        run.service.shutdown();
    }
}

#[test]
fn forgetting_a_tablet_ends_what_waits_for_it_unless_the_other_holds_the_link() {
    let _report = common::report("forget: what waits for the tablet");
    // A library that only knows a Slate, live mode waiting for it: as before the blackboard.
    let library = new_library();
    let tablet = SimTablet::new(SimConfig::slate_large());
    slate_known(&tablet, library.path());
    tablet.power_off();
    let mut run = Running::start(
        vec![SimDevice::Slate(tablet.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::with_delay(
            tablet.clone(),
            Duration::ZERO,
        )),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Searching);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    run.service.sync_now(false).unwrap();
    run.wait(|s| s.pending == Some(ardoise_device::service::Pending::Live));
    run.service.forget().unwrap();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    let status = run.wait(|s| s.connection == Connection::NotRegistered);
    assert_eq!((status.pending, status.registered), (None, None));
    run.service.shutdown();

    // A library that only knows the blackboard, live mode waiting for it.
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    board.power_off();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Searching);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    run.wait(|s| s.pending == Some(ardoise_device::service::Pending::Live));
    run.service.forget_blackboard().unwrap();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    let status = run.wait(|s| s.connection == Connection::NotRegistered);
    assert_eq!((status.pending, status.known.len()), (None, 0));
    run.service.shutdown();

    // Both known, the blackboard syncing: forgetting the Slate leaves its sync alone.
    let library = new_library();
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = board_with_pages(Some(tablet.clock()));
    slate_known(&tablet, library.path());
    added_beforehand(&board, library.path());
    tablet.power_off();
    let later = Later::default();
    let (service, started) = (later.clone(), Arc::new(Mutex::new(None)));
    let forgotten = started.clone();
    board.on_next_download(move || {
        let service = service.service();
        *forgotten.lock().unwrap() = Some(std::thread::spawn(move || service.forget()));
        // The request is sent while this download runs.
        std::thread::sleep(Duration::from_millis(100));
    });
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    later.set(&run);
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.unwrap();
    say!("{last:?}");
    assert_eq!((last.saved.len(), last.deleted, last.error), (3, 3, None));
    let forget = started
        .lock()
        .unwrap()
        .take()
        .expect("forgotten during the sync");
    forget.join().unwrap().unwrap();
    let status = run.service.status();
    assert_eq!(status.known[0].kind, TabletKind::Blackboard);
    assert!(identity::load(library.path()).unwrap().is_none());
    run.service.shutdown();
}

#[test]
fn an_unreadable_blackboard_file_means_no_blackboard_and_no_error() {
    let _report = common::report("blackboard: blackboard.json cannot be read");
    let library = new_library();
    let file = identity::blackboard_file(library.path());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ not json").unwrap();
    let board = board_with_pages(None);
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    let status = run.wait(|s| s.connection == Connection::NotRegistered);
    assert_eq!((status.error, status.known.len()), (None, 0));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(run.service.status().error, None);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{ not json",
        "left as it is"
    );
    assert_eq!(board.stats().connections, 0);
    run.service.shutdown();
}

/// Refuses the tablet that streams, as the live hub does with a sheet that tablet cannot write on.
struct Refusing(Sender<LiveInput>);

impl LiveSink for Refusing {
    fn input(&mut self, input: LiveInput) {
        let _ = self.0.send(input);
    }

    fn active(&self) -> bool {
        false
    }
}

#[test]
fn a_sink_that_refuses_the_tablet_ends_live_mode_and_the_link_stays() {
    let _report = common::report("blackboard: live mode refused by its sink");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(Writer {
            board: board.clone(),
            script: handwriting(),
        }),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(Refusing(sender)));
    let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    assert!(matches!(
        started,
        LiveInput::Started {
            kind: TabletKind::Blackboard,
            ..
        }
    ));
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    let status = run.wait(|s| s.connection == Connection::Connected && s.pending.is_none());
    assert_eq!(status.active, Some(TabletKind::Blackboard));
    assert!(!board.is_streaming());
    assert_eq!(board.stats().connections, 1);
    run.service.shutdown();
}

// --- after the second review of M18 ----------------------------------------------------------

/// Live inputs until `what` accepts one; fails on a stop or on a `Started` of another tablet
/// before it.
fn until_without_stop(
    inputs: &Receiver<LiveInput>,
    kind: TabletKind,
    what: impl Fn(&LiveInput) -> bool,
) -> Vec<LiveRecord> {
    let mut records = Vec::new();
    loop {
        let input = inputs.recv_timeout(WAIT).expect("live input in time");
        if what(&input) {
            return records;
        }
        match input {
            LiveInput::Records { records: r, .. } => records.extend(r),
            LiveInput::State(LiveState::Stopped) => panic!("live mode stopped"),
            LiveInput::Started { kind: other, .. } if other != kind => {
                panic!("live mode went on with the {}", other.name())
            }
            _ => {}
        }
    }
}

/// Every pen record received was written by the hand (`written`): nothing of a page.
fn assert_no_phantom(received: &[LiveRecord], written: &[(u16, u16)]) {
    for record in received {
        if let LiveRecord::Pen(point) = record {
            assert!(
                written.contains(&(point.x, point.y)),
                "a phantom record at {},{}",
                point.x,
                point.y
            );
        }
    }
}

#[test]
fn late_page_bytes_found_when_live_mode_starts_open_the_link_again() {
    let _report = common::report("blackboard: page bytes late at the start of live mode");
    let library = new_library();
    let board = SimBoard::blackboard();
    board.draw_page(&reference_board_pages()[0]);
    let page = board.stored_pages()[0].bytes.clone();
    added_beforehand(&board, library.path());
    board.power_off();
    let script = handwriting();
    let written: Vec<(u16, u16)> = script.points().map(|p| (p.x, p.y)).collect();
    let expected: Vec<(u16, u16, u16)> = script
        .points()
        .filter(|p| p.pressure > 0)
        .map(|p| (p.x, p.y, p.pressure))
        .collect();
    let later = Later::default();
    let (sender, inputs) = mpsc::channel();
    // Live mode is asked while the page downloads; right after the page is deleted, the tablet
    // sends more of it (a transfer thought complete): found just before live mode starts.
    let service = later.clone();
    board.on_next_download(move || service.service().start_live(Box::new(ChannelSink(sender))));
    let more = board.clone();
    board.on_next_delete(move || more.send_stream(&page[..14]));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(Writer {
            board: board.clone(),
            script,
        }),
        store_with(|_| Ok(())),
    );
    later.set(&run);
    board.power_on();
    until_without_stop(&inputs, TabletKind::Blackboard, |i| {
        matches!(i, LiveInput::Started { .. })
    });
    let mut received = Vec::new();
    while touching(&received).len() < expected.len() {
        match inputs.recv_timeout(WAIT).expect("records in time") {
            LiveInput::Records { records, .. } => received.extend(records),
            LiveInput::State(LiveState::Stopped) => panic!("live mode stopped"),
            _ => {}
        }
    }
    say!(
        "{} records received live, {:?}",
        received.len(),
        board.stats()
    );
    assert_eq!(touching(&received), expected);
    assert_no_phantom(&received, &written);
    let status = run.wait(|s| s.connection == Connection::Live);
    assert_eq!(status.active, Some(TabletKind::Blackboard));
    let last = status.last_sync.unwrap();
    assert_eq!((last.saved.len(), last.deleted, last.error), (1, 1, None));
    // The late bytes reopened the link (the same rule as for a sync), never shown as an error.
    assert_eq!(
        board.stats().connections,
        2,
        "a fresh link before live mode"
    );
    assert!(
        run.seen.iter().all(|s| s.error.is_none()),
        "{:?}",
        run.seen.iter().find_map(|s| s.error.clone())
    );
    run.service.stop_live();
    run.service.shutdown();
}

#[test]
fn bytes_after_a_page_use_up_its_retry_and_the_sync_ends() {
    let _report = common::report("blackboard: more of a page while its note is written");
    let library = new_library();
    let board = board_with_pages(None);
    let pages = board.stored_pages();
    added_beforehand(&board, library.path());
    board.power_off();
    // The first download stops short (its retry, on a fresh link); there the page comes whole,
    // but more of it arrives while its note is written: the retry is used up, the sync ends
    // rather than open the link again and again.
    board.stall_next_download(70);
    let more = board.clone();
    let extra = pages[0].bytes[..14].to_vec();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(move |n| {
            if n == 1 {
                more.send_stream(&extra);
            }
            Ok(())
        }),
    );
    board.power_on();
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    say!("{last:?}, {:?}", board.stats());
    assert_eq!(last.error.as_ref().unwrap().code, "transferIncomplete");
    // The note written before the bytes came stays (the guides say a doubtful transfer may
    // give a second note); nothing left the tablet.
    assert_eq!((last.saved.len(), last.deleted), (1, 0));
    assert_eq!(board.stored_page_count(), 3);
    assert_eq!(notes(library.path()).len(), 1);
    // The stream was dirty: no fresh link while nothing needs the stream, and no loop.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(run.service.status().connection, Connection::Connected);
    let stats = board.stats();
    assert_eq!(
        (stats.connections, stats.downloads, stats.deletes),
        (2, 2, 0)
    );
    assert_eq!(run.service.status().last_sync, Some(last));
    run.service.shutdown();
}

#[test]
fn a_tablet_streaming_unasked_never_gives_a_page_and_the_sync_ends() {
    let _report = common::report("blackboard: a stream that never goes quiet");
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    board.power_off();
    // A tablet still in live mode after a reconnection (not measured): the pen hovers for ten
    // minutes without a pause, streamed to every link without being asked.
    board.stream_without_asking(true);
    board.draw_live(PenScript::new().near(vec![
        Point {
            x: 4000,
            y: 6000,
            pressure: 0
        };
        72_000
    ]));
    let offered = Arc::new(AtomicU16::new(0));
    let count = offered.clone();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }),
    );
    board.power_on();
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    say!("{last:?}, {:?}", board.stats());
    assert_eq!(last.error.as_ref().unwrap().code, "transferIncomplete");
    assert_eq!((last.saved.len(), last.deleted), (0, 0));
    // No download was ever asked while the stream was busy: no page from live records.
    assert_eq!(board.stats().downloads, 0);
    assert_eq!(offered.load(Ordering::SeqCst), 0);
    assert_eq!(board.stored_page_count(), 3);
    // One fresh link for the page's retry, none after the sync failed while nothing needs the
    // stream; no loop.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(run.service.status().connection, Connection::Connected);
    assert_eq!(board.stats().connections, 2);
    assert_eq!(run.service.status().last_sync, Some(last));
    run.service.shutdown();
}

/// Both tablets in one library (and one clock): the Slate registered from it, the blackboard
/// added; both switched off.
fn both_known(library: &Path) -> (SimTablet, SimBoard) {
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = SimBoard::with_clock(SimBoardConfig::blackboard(), tablet.clock());
    slate_known(&tablet, library);
    added_beforehand(&board, library);
    tablet.power_off();
    board.power_off();
    (tablet, board)
}

/// Both tablets known, the blackboard connected last and off again: a live run that waits takes the
/// Slate's new orientation with the Slate's own drawing area, not with the blackboard's, which the
/// status still shows.
#[test]
fn the_slates_orientation_set_while_live_mode_waits_comes_with_the_slates_size() {
    let _report = common::report("two tablets: the Slate turned while live mode waits for it");
    let library = new_library();
    let (tablet, board) = both_known(library.path());
    board.power_on();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected && s.active == Some(TabletKind::Blackboard));
    board.power_off();
    let status = run.wait(|s| s.connection == Connection::Searching);
    let last = status.device.as_ref().unwrap();
    assert_eq!(last.kind, TabletKind::Blackboard, "still the last one seen");

    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Waiting));
    let config = tablet.config();
    for orientation in [Orientation::LandscapeFlipped, Orientation::PortraitLeft] {
        run.service.set_options(TabletOptions {
            orientation,
            ..TabletOptions::default()
        });
        let (told, _) = records_until(&inputs, |i| matches!(i, LiveInput::Reoriented { .. }));
        assert_eq!(
            told,
            LiveInput::Reoriented {
                width: config.width,
                height: config.height,
                orientation,
            }
        );
    }
    run.service.stop_live();
    run.service.shutdown();
}

#[test]
fn while_a_live_run_waits_for_its_tablet_no_other_tablet_is_registered_or_added() {
    let _report = common::report("live mode keeps its tablet: registering and adding wait");
    // Live mode on the blackboard, its link lost: registering a Slate meanwhile is refused (it
    // would take the link and the run), the Slate is left alone; the blackboard back, the same
    // page goes on.
    let library = new_library();
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = SimBoard::with_clock(SimBoardConfig::blackboard(), tablet.clock());
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(
            ardoise_sim::SimHooks::with_delay(tablet.clone(), Duration::ZERO)
                .with_board(board.clone()),
        ),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    records_until(&inputs, |i| {
        matches!(
            i,
            LiveInput::Started {
                kind: TabletKind::Blackboard,
                ..
            }
        )
    });
    board.power_off();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Reconnecting));
    run.service.register();
    let status = run.wait(|s| s.error.is_some());
    assert_eq!(status.error.unwrap().code, "tabletBusy");
    assert_eq!(
        (status.connection, status.register_step),
        (Connection::Searching, None)
    );
    searched_for(&tablet.clock(), Duration::from_secs(20));
    assert!(!tablet.in_register_mode());
    assert_eq!(tablet.stats().connections, 0, "the Slate is left alone");
    assert!(identity::load(library.path()).unwrap().is_none());
    board.power_on();
    until_without_stop(&inputs, TabletKind::Blackboard, |i| {
        *i == LiveInput::State(LiveState::Live)
    });
    run.wait(|s| s.connection == Connection::Live && s.active == Some(TabletKind::Blackboard));
    run.service.stop_live();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    run.service.shutdown();

    // Live mode on the Slate, its link lost: the search for a blackboard to add is refused (a
    // blackboard added would connect), the blackboard nearby is left alone.
    let library = new_library();
    let tablet = SimTablet::new(SimConfig::slate_large());
    let board = SimBoard::with_clock(SimBoardConfig::blackboard(), tablet.clock());
    slate_known(&tablet, library.path());
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    records_until(&inputs, |i| {
        matches!(
            i,
            LiveInput::Started {
                kind: TabletKind::Slate,
                ..
            }
        )
    });
    tablet.power_off();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Reconnecting));
    run.service.find_blackboards();
    let status = run.wait(|s| s.error.is_some());
    assert_eq!(status.error.unwrap().code, "tabletBusy");
    assert_eq!(
        (status.connection, status.board_search),
        (Connection::Searching, None)
    );
    assert_eq!(
        run.service.add_blackboard("00:00:5E:00:53:B1"),
        Err(DeviceError::TabletNotFound(
            "00:00:5E:00:53:B1 was not heard by the search".into()
        ))
    );
    searched_for(&tablet.clock(), Duration::from_secs(20));
    assert_eq!(board.stats().connections, 0, "the blackboard is left alone");
    assert!(identity::load_blackboard(library.path()).unwrap().is_none());
    tablet.power_on();
    until_without_stop(&inputs, TabletKind::Slate, |i| {
        *i == LiveInput::State(LiveState::Live)
    });
    run.service.stop_live();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    run.service.shutdown();
}

#[test]
fn a_live_run_whose_tablet_is_forgotten_elsewhere_ends_and_the_other_tablet_writes_nothing() {
    let _report = common::report("live mode keeps its tablet: forgotten from another computer");
    // Live mode on the blackboard, its link lost; another computer forgets it (blackboard.json
    // gone from the shared library) while the Slate is switched on: the run ends, the Slate
    // connects without live mode.
    let library = new_library();
    let (tablet, board) = both_known(library.path());
    board.power_on();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected && s.active == Some(TabletKind::Blackboard));
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    until_without_stop(&inputs, TabletKind::Blackboard, |i| {
        *i == LiveInput::State(LiveState::Live)
    });
    board.power_off();
    until_without_stop(&inputs, TabletKind::Blackboard, |i| {
        *i == LiveInput::State(LiveState::Reconnecting)
    });
    identity::forget_blackboard(library.path()).unwrap();
    tablet.power_on();
    // The run ends; nothing of the Slate ever reaches it.
    let after = until_without_stop(&inputs, TabletKind::Blackboard, |i| {
        *i == LiveInput::State(LiveState::Stopped)
    });
    assert!(after.is_empty());
    // Through either guard: the run ended before the search (this one, no error), or when the
    // Slate connected (`sheetOtherTablet` in the status).
    run.wait(|s| {
        s.connection == Connection::Connected
            && s.active == Some(TabletKind::Slate)
            && s.pending.is_none()
    });
    assert!(!tablet.is_streaming());
    std::thread::sleep(Duration::from_millis(100));
    assert!(inputs.try_recv().is_err(), "nothing after the stop");
    run.service.shutdown();

    // The other way: live mode on the Slate, device.json gone while it is away, the blackboard
    // switched on.
    let library = new_library();
    let (tablet, board) = both_known(library.path());
    tablet.power_on();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected && s.active == Some(TabletKind::Slate));
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    until_without_stop(&inputs, TabletKind::Slate, |i| {
        *i == LiveInput::State(LiveState::Live)
    });
    tablet.power_off();
    until_without_stop(&inputs, TabletKind::Slate, |i| {
        *i == LiveInput::State(LiveState::Reconnecting)
    });
    identity::forget(library.path()).unwrap();
    board.power_on();
    let after = until_without_stop(&inputs, TabletKind::Slate, |i| {
        *i == LiveInput::State(LiveState::Stopped)
    });
    assert!(after.is_empty());
    run.wait(|s| {
        s.connection == Connection::Connected
            && s.active == Some(TabletKind::Blackboard)
            && s.pending.is_none()
    });
    assert!(!board.is_streaming());
    assert_eq!(board.stats().live_records, 0);
    std::thread::sleep(Duration::from_millis(100));
    assert!(inputs.try_recv().is_err(), "nothing after the stop");
    run.service.shutdown();
}

/// A file of a known tablet that cannot be read for a moment is not a tablet forgotten: live mode
/// waiting for it goes on, and the other tablet, switched on, is left alone.
#[test]
fn live_mode_keeps_waiting_for_a_tablet_whose_file_cannot_be_read_for_a_moment() {
    let _report = common::report("live mode keeps its tablet: its file cannot be read");
    for kind in [TabletKind::Slate, TabletKind::Blackboard] {
        let library = new_library();
        let (tablet, board) = both_known(library.path());
        let switch = |of: TabletKind, on: bool| match (of, on) {
            (TabletKind::Slate, true) => tablet.power_on(),
            (TabletKind::Slate, false) => tablet.power_off(),
            (TabletKind::Blackboard, true) => board.power_on(),
            (TabletKind::Blackboard, false) => board.power_off(),
        };
        switch(kind, true);
        let mut run = Running::start(
            vec![
                SimDevice::Slate(tablet.clone()),
                SimDevice::Board(board.clone()),
            ],
            library.path(),
            TabletOptions::default(),
            Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
            store_with(|_| Ok(())),
        );
        run.wait(|s| s.connection == Connection::Connected && s.active == Some(kind));
        let (sender, inputs) = mpsc::channel();
        run.service.start_live(Box::new(ChannelSink(sender)));
        until_without_stop(&inputs, kind, |i| *i == LiveInput::State(LiveState::Live));
        switch(kind, false);
        until_without_stop(&inputs, kind, |i| {
            *i == LiveInput::State(LiveState::Reconnecting)
        });
        let file = match kind {
            TabletKind::Slate => identity::device_file(library.path()),
            TabletKind::Blackboard => identity::blackboard_file(library.path()),
        };
        let good = std::fs::read(&file).unwrap();
        std::fs::write(&file, "{ not json").unwrap();
        searched_for(&tablet.clock(), Duration::from_secs(20));
        assert_eq!(run.service.status().known.len(), 2, "{kind:?}");
        std::fs::write(&file, good).unwrap();
        switch(kind, true);
        until_without_stop(&inputs, kind, |i| *i == LiveInput::State(LiveState::Live));
        run.service.stop_live();
        records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
        run.service.shutdown();
    }
}

/// What the real tablet does (research note §6): the page of a screen not erased since it was
/// stored (here with the host connected and idle) is described in the long form (`12 0d 05`, 12
/// bytes instead of 8), and leaves the tablet by itself once downloaded. The sync once took that
/// description for a malformed frame; now the page comes like any other, its rescue copy is
/// written before its note and removed once the note is read back.
#[test]
fn a_page_stored_while_the_host_is_connected_is_imported_despite_its_long_description() {
    let _report = common::report("blackboard: an open page (long description)");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let offered = Arc::new(Mutex::new(Vec::new()));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        library_store(board.clone(), None, offered.clone()),
    );
    run.wait(|s| s.connection == Connection::Connected);
    assert_eq!(board.stored_page_count(), 0);

    // The hand writes and presses the store button, the host connected and idle; the screen is
    // not erased.
    board.write(&reference_board_pages()[0]);
    board.press_store();
    let stored = board.stored_pages();
    assert_eq!(stored.len(), 1);
    assert_eq!(board.open_page(), Some(stored[0].time));
    let status = run.wait(|s| {
        s.last_sync.as_ref().is_some_and(|l| !l.saved.is_empty())
            && s.device.as_ref().is_some_and(|d| d.stored_pages == 0)
    });
    let last = status.last_sync.unwrap();
    assert_eq!(last.error, None, "{last:?}");
    assert_eq!((last.saved.len(), last.deleted), (1, 1));
    // By the time its note was written the tablet no longer held it (measured): the delete
    // after it was harmless.
    assert_eq!(*offered.lock().unwrap(), [(stored[0].time, false)]);
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(kept_bytes(library.path()), [stored[0].bytes.clone()]);
    let stats = board.stats();
    assert!(stats.long_descriptions >= 1, "the long form");
    assert_eq!((stats.removed_after_download, stats.deletes), (1, 0));
    // Its rescue copy went once the note was read back.
    assert!(rescued(library.path(), RescueKind::Clean).is_empty());
    assert!(rescued(library.path(), RescueKind::Doubtful).is_empty());
    run.service.shutdown();
    // Nothing odd happened: no diagnostic log was kept (a malformed frame keeps one).
    assert!(!library.path().join("_ardoise").join("diagnostics").exists());
}

/// The erase button during live mode (`11 01 0c`, measured on the real tablet: research note §6)
/// reaches the live sink as a clean screen; the store button does not. Outside live mode the
/// tablet says nothing of it.
#[test]
fn erasing_the_screen_during_live_mode_tells_the_sink_and_only_then() {
    let _report = common::report("blackboard: the erase button during live mode");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let script = handwriting();
    let strokes = script.points().filter(|p| p.pressure > 0).count();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        // No automatic sync: the page stored below stays out of the way.
        options(false, true),
        Arc::new(Writer {
            board: board.clone(),
            script,
        }),
        library_store(board.clone(), None, Arc::default()),
    );
    run.wait(|s| s.connection == Connection::Connected);
    // Outside live mode: nothing is sent.
    board.erase();
    assert_eq!(board.stats().screen_erased_events, 0);

    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    let mut received = Vec::new();
    while touching(&received).len() < strokes {
        match inputs.recv_timeout(WAIT).expect("records in time") {
            LiveInput::Records { records, .. } => received.extend(records),
            LiveInput::ScreenErased => panic!("nothing was erased yet"),
            _ => {}
        }
    }
    // The store button says nothing to the sink; the erase button does, once, in order.
    board.press_store();
    board.erase();
    board.draw_live(handwriting());
    let (_, before) = records_until(&inputs, |i| *i == LiveInput::ScreenErased);
    assert!(touching(&before).is_empty(), "written after the erasure");
    let mut after = Vec::new();
    while touching(&after).len() < strokes {
        match inputs.recv_timeout(WAIT).expect("records in time") {
            LiveInput::Records { records, .. } => after.extend(records),
            LiveInput::ScreenErased => panic!("erased once only"),
            LiveInput::State(state) => panic!("live mode interrupted: {state:?}"),
            _ => {}
        }
    }
    assert_eq!(board.stats().screen_erased_events, 1);
    assert_eq!(board.stats().page_stored_events, 1);
    run.service.stop_live();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    run.service.shutdown();
    // Nothing odd happened: no diagnostic log was kept (an unknown frame keeps one).
    assert!(!library.path().join("_ardoise").join("diagnostics").exists());
}

/// The store button pressed again on a screen that was not erased gives a page holding the whole
/// screen (measured). With the automatic sync on, the "page stored" event is enough to sync,
/// whatever the count was. Here the first page's note cannot be written: the tablet removed the
/// page all the same once downloaded (measured), so its rescue copy is all there is; it comes at
/// the next sync, and the second store then updates its note (SPEC §4.1).
#[test]
fn a_screen_stored_again_is_synced_though_the_page_count_did_not_change() {
    let _report = common::report("blackboard: a screen stored again, the count unchanged");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let pages = reference_board_pages();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        // The first page offered cannot be saved.
        store_with(|n| match n {
            1 => Err("the disk is full".into()),
            _ => Ok(()),
        }),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.write(&pages[0]);
    board.press_store();
    let first = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.error.is_some()));
    let failed = status.last_sync;
    assert_eq!(
        failed.as_ref().unwrap().error.as_ref().unwrap().code,
        "pageRescued"
    );
    assert_eq!(
        board.stored_page_count(),
        0,
        "the tablet no longer holds it"
    );
    assert_eq!(
        rescued(library.path(), RescueKind::Clean),
        [(first.time, first.bytes.clone())]
    );

    // The hand writes on, the screen not erased, and stores again: a page holding the screen.
    board.write(&pages[1]);
    board.press_store();
    let stored = board.stored_pages();
    assert_eq!(stored.len(), 1);
    assert!(stored[0].bytes.len() > first.bytes.len());
    assert!(stored[0].bytes.starts_with(&first.bytes));
    let status = run.wait(|s| {
        synced_after(s, &failed) && s.device.as_ref().is_some_and(|d| d.stored_pages == 0)
    });
    let last = status.last_sync.unwrap();
    assert_eq!(last.error, None, "{last:?}");
    // The rescued page became a note, then the second store updated it: one note.
    assert_eq!((last.saved.len(), last.deleted), (1, 1));
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(kept_bytes(library.path()), [stored[0].bytes.clone()]);
    assert!(rescued(library.path(), RescueKind::Clean).is_empty());
    run.service.shutdown();
}

// --- open pages, rescue copies, live mode after the pages (H8, docs/design/blackboard.md §9) ----

/// The rescue copies of `kind` in the library: `(time, bytes)`, oldest first.
fn rescued(root: &Path, kind: RescueKind) -> Vec<(u32, Vec<u8>)> {
    let store = RescueStore::new(Some(root), None);
    store
        .pages(kind)
        .iter()
        .map(|file| (file.time, store.read(file).unwrap().bytes))
        .collect()
}

/// The diagnostic logs of the library, as one text.
fn logs(root: &Path) -> String {
    let diagnostics = root.join("_ardoise").join("diagnostics");
    match std::fs::read_dir(&diagnostics) {
        Ok(entries) => entries
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap_or_default())
            .collect(),
        Err(_) => String::new(),
    }
}

/// A store whose `n`-th page fails ("the disk is full"), the others written as the app does.
fn failing_at(failing: u16) -> PageStore {
    store_with(move |n| match n == failing {
        true => Err("the disk is full".into()),
        false => Ok(()),
    })
}

/// An open page whose note cannot be written: the tablet removed it once downloaded, its rescue
/// copy was written before the note was tried (checked by removing that copy: the bytes are
/// then gone), it comes at the next sync and goes once its note is read back.
#[test]
fn an_open_page_whose_note_cannot_be_written_is_kept_aside_and_comes_at_the_next_sync() {
    let _report = common::report("blackboard: an open page rescued");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        failing_at(1),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.write(&reference_board_pages()[0]);
    board.press_store();
    let page = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.error.is_some()));
    let failed = status.last_sync.clone();
    let error = failed.as_ref().unwrap().error.clone().unwrap();
    say!("{error:?}");
    assert_eq!(error.code, "pageRescued");
    assert!(
        error.message.contains("the disk is full"),
        "{}",
        error.message
    );
    assert_eq!(board.stored_page_count(), 0);
    assert!(notes(library.path()).is_empty());
    assert_eq!(
        rescued(library.path(), RescueKind::Clean),
        [(page.time, page.bytes.clone())]
    );

    // The next sync (asked: the tablet holds nothing) imports it, then the copy goes.
    run.service.sync_now(false).unwrap();
    let status = run.wait(|s| synced_after(s, &failed));
    let last = status.last_sync.clone().unwrap();
    assert_eq!(
        (last.saved.len(), last.error.clone()),
        (1, None),
        "{last:?}"
    );
    assert_eq!(
        kept_bytes(library.path()),
        std::slice::from_ref(&page.bytes)
    );
    assert!(rescued(library.path(), RescueKind::Clean).is_empty());
    // Once more: nothing new.
    run.service.sync_now(false).unwrap();
    let again = run.wait(|s| synced_after(s, &status.last_sync));
    assert_eq!(again.last_sync.unwrap().saved.len(), 0);
    assert_eq!(notes(library.path()).len(), 1);
    run.service.shutdown();
    assert!(logs(library.path()).contains("clean copy"));
}

/// When the library's `_ardoise` folder cannot take the copy, the local fallback does; when
/// nothing can, the page is held in memory (`pageNotSaved`) and written out at the next sync.
#[test]
fn a_rescue_copy_goes_to_the_local_folder_or_stays_in_memory() {
    let _report = common::report("blackboard: rescue copies elsewhere");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    // A file where the library's rescue folder would be.
    let blocked = library.path().join("_ardoise").join("rescued-pages");
    std::fs::write(&blocked, b"not a folder").unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut run = Running::start_with(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        failing_at(1),
        Some(local.path().to_owned()),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.write(&reference_board_pages()[0]);
    board.press_store();
    let page = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.error.is_some()));
    assert_eq!(
        status
            .last_sync
            .as_ref()
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .code,
        "pageRescued"
    );
    let local_copies =
        RescueStore::new(Some(library.path()), Some(local.path())).pages(RescueKind::Clean);
    assert_eq!(local_copies.len(), 1);
    assert_eq!(std::fs::read(&local_copies[0].path).unwrap(), page.bytes);
    run.service.sync_now(false).unwrap();
    let done = run.wait(|s| synced_after(s, &status.last_sync));
    assert_eq!(done.last_sync.as_ref().unwrap().error, None);
    assert_eq!(
        kept_bytes(library.path()),
        std::slice::from_ref(&page.bytes)
    );
    assert!(
        RescueStore::new(Some(library.path()), Some(local.path()))
            .pages(RescueKind::Clean)
            .is_empty()
    );
    run.service.shutdown();

    // Nowhere to write: held in memory, then written out and imported once the folder can be.
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let blocked = library.path().join("_ardoise").join("rescued-pages");
    std::fs::write(&blocked, b"not a folder").unwrap();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        failing_at(1),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.write(&reference_board_pages()[1]);
    board.press_store();
    let page = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.error.is_some()));
    assert_eq!(
        status
            .last_sync
            .as_ref()
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .code,
        "pageNotSaved"
    );
    assert_eq!(board.stored_page_count(), 0);
    std::fs::remove_file(&blocked).unwrap();
    run.service.sync_now(false).unwrap();
    let done = run.wait(|s| synced_after(s, &status.last_sync));
    assert_eq!(done.last_sync.as_ref().unwrap().error, None, "{done:?}");
    assert_eq!(
        kept_bytes(library.path()),
        std::slice::from_ref(&page.bytes)
    );
    assert!(rescued(library.path(), RescueKind::Clean).is_empty());
    run.service.shutdown();
}

/// An open page that comes with more bytes than it announced: the tablet sent all of it, so it
/// no longer holds it; what came is kept apart as doubtful, never made into a note, and the sync
/// says so (`pageDoubtful`). Checked by removing the doubtful copy: the bytes are then lost.
#[test]
fn an_open_page_received_with_more_bytes_is_kept_apart_and_never_a_note() {
    let _report = common::report("blackboard: an open page received with more bytes");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.write(&reference_board_pages()[0]);
    let more = board.clone();
    let extra = vec![0xa1, 1, 2, 3, 4, 1, 0, 0xa1, 1, 2, 3, 4, 1, 0];
    let sent = extra.clone();
    board.on_next_download(move || more.send_stream(&sent));
    board.press_store();
    let page = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    say!("{last:?}, {:?}", board.stats());
    assert_eq!(last.error.as_ref().unwrap().code, "pageDoubtful");
    assert_eq!(last.saved.len(), 0);
    assert!(notes(library.path()).is_empty(), "never a note on its own");
    assert_eq!(board.stored_page_count(), 0);
    let mut whole = page.bytes.clone();
    whole.extend(&extra);
    assert_eq!(
        rescued(library.path(), RescueKind::Doubtful),
        [(page.time, whole)]
    );
    assert!(rescued(library.path(), RescueKind::Clean).is_empty());
    run.service.shutdown();
}

/// An open page whose download stalls (supposed to stay on the tablet, not measured): what came
/// is copied apart at once, then the page comes whole on the fresh link and the doubtful copy
/// goes with its note written.
#[test]
fn an_open_page_that_stalls_comes_whole_on_a_fresh_link_and_its_doubtful_copy_goes() {
    let _report = common::report("blackboard: an open page that stalls");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.stall_next_download(70);
    board.write(&reference_board_pages()[0]);
    board.press_store();
    let page = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    assert_eq!(
        (last.saved.len(), last.error.clone()),
        (1, None),
        "{last:?}"
    );
    assert_eq!(
        kept_bytes(library.path()),
        std::slice::from_ref(&page.bytes)
    );
    assert_eq!(board.stats().connections, 2, "the retry on a fresh link");
    assert!(rescued(library.path(), RescueKind::Doubtful).is_empty());
    assert!(rescued(library.path(), RescueKind::Clean).is_empty());
    run.service.shutdown();
    assert!(logs(library.path()).contains("doubtful copy of 70 bytes"));
}

/// More stream bytes while the note of an open page is written: the note stays (the tablet no
/// longer holds the page), its copy is kept apart, and the sync says so.
#[test]
fn bytes_after_an_open_page_keep_its_note_and_its_copy_apart() {
    let _report = common::report("blackboard: bytes after an open page");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let more = board.clone();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(move |n| {
            if n == 1 {
                more.send_stream(&[0xa1, 9, 9, 9, 9, 1, 0]);
            }
            Ok(())
        }),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.write(&reference_board_pages()[0]);
    board.press_store();
    let page = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    assert_eq!(last.error.as_ref().unwrap().code, "pageDoubtful");
    assert_eq!(
        kept_bytes(library.path()),
        std::slice::from_ref(&page.bytes),
        "the note stays"
    );
    assert_eq!(
        rescued(library.path(), RescueKind::Doubtful),
        [(page.time, page.bytes.clone())]
    );
    assert!(rescued(library.path(), RescueKind::Clean).is_empty());
    run.service.shutdown();
}

/// Research note §6: `12 01 05` asked before any `12 01 04` on a link answered the bare frame
/// although a page was stored. The per-page step counts first on a link that did not (checked by
/// removing the count: the page is then never seen).
#[test]
fn the_count_comes_before_the_first_description_on_a_link() {
    struct Keep(Vec<u32>);
    impl PageKeeper for Keep {
        type Kept = ();
        fn keep(&mut self, page: DownloadedPage) -> Result<(), DeviceError> {
            self.0.push(u32::try_from(page.timestamp.unwrap()).unwrap());
            Ok(())
        }
        fn rescue(&mut self, _: &DownloadedPage, _: RescueKind) -> Rescued {
            Rescued::Written
        }
        fn doubt(&mut self, _: u32) {}
        fn release(&mut self, _: u32) {}
    }
    let library = new_library();
    let board = SimBoard::blackboard();
    board.draw_page(&reference_board_pages()[0]);
    let time = board.stored_pages()[0].time;
    let log = DiagnosticLog::in_memory("sim", board.clock()).shared();
    let mut manager = Manager::new(Box::new(board.connector()), library.path().to_owned(), log);
    // Only the clock is set on this link before the step.
    let mut session = manager.connect_blackboard(&board.config().address).unwrap();
    let mut keeper = Keep(Vec::new());
    let mut sync = BoardSync::default();
    let step = session.sync_page(&mut sync, &mut keeper).unwrap();
    assert!(matches!(step, PageStep::Kept { .. }), "{step:?}");
    assert_eq!(keeper.0, [time]);
    assert_eq!(board.stats().uncounted_descriptions, 0);
}

/// Pushes of a page (the erase button) during live mode: notifications of more than six records,
/// and the last, short, chunk of each, never reach the sink; the pen around them does, and the
/// log says how many bytes were set aside. Checked by removing the filter: phantom records.
#[test]
fn a_page_pushed_during_live_mode_never_reaches_the_sink() {
    let _report = common::report("blackboard: a page pushed during live mode");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let script = handwriting();
    let written: Vec<(u16, u16)> = script.points().map(|p| (p.x, p.y)).collect();
    let expected = script.points().filter(|p| p.pressure > 0).count();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(Writer {
            board: board.clone(),
            script,
        }),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    run.wait(|s| s.connection == Connection::Live);
    // Records of a page drawn elsewhere on the board (never under the pen of the script).
    let far = |n: usize| -> Vec<u8> {
        (0..n)
            .flat_map(|i| {
                let x = 15_000u16 + u16::try_from(i % 500).unwrap();
                let [x0, x1] = x.to_le_bytes();
                [0xa1, x0, x1, 0x20, 0x4e, 0x00, 0x04]
            })
            .collect()
    };
    // 518 bytes: chunks of 244, 244 and 30 (cut inside records); 1 743 bytes: seven full chunks
    // (1 708 bytes, whole records) and a last one of 35 bytes, whole records too.
    board.send_stream(&far(74));
    board.send_stream(&far(249));
    let mut received = Vec::new();
    while touching(&received).len() < expected {
        match inputs.recv_timeout(WAIT).expect("records in time") {
            LiveInput::Records { records, .. } => received.extend(records),
            LiveInput::State(LiveState::Stopped) => panic!("live mode stopped"),
            _ => {}
        }
    }
    assert_no_phantom(&received, &written);
    run.service.stop_live();
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));
    run.service.shutdown();
    let log = logs(library.path());
    // Both pushes, set aside in one go or two.
    assert!(
        log.contains("live mode: 2261 bytes")
            || (log.contains("live mode: 518 bytes") && log.contains("live mode: 1743 bytes")),
        "{log}"
    );
}

/// A page the erase button pushes outside live mode after a sync (here sent as such) costs
/// nothing: the link is not opened again while nothing needs it, and the next page comes clean
/// (checked by reopening at once: one more connection).
#[test]
fn a_page_pushed_after_a_sync_does_not_reopen_the_link_for_nothing() {
    let _report = common::report("blackboard: a push after a sync");
    let library = new_library();
    let board = board_with_pages(None);
    let first = board.stored_pages();
    added_beforehand(&board, library.path());
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    assert_eq!(status.last_sync.as_ref().unwrap().error, None);
    assert_eq!(board.stats().connections, 1);
    board.send_stream(&first[0].bytes);
    // The worker idles in real time while the virtual clock stands still.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(board.stats().connections, 1, "not reopened while idle");
    assert_eq!(run.service.status().connection, Connection::Connected);
    run.service.shutdown();
}

/// SPEC §4.2: live mode asked while the blackboard holds pages, the automatic sync and "delete
/// after import" on: the pages are imported first, nothing asked of the stream before they are
/// in the library, then live mode starts. Both orders: connected then asked, asked then
/// connected (checked by removing the step: live mode then streams with the pages on the
/// tablet).
#[test]
fn live_mode_asked_with_pages_on_the_blackboard_imports_them_first() {
    let _report = common::report("blackboard: the pages before live mode");
    for asked_first in [false, true] {
        let library = new_library();
        let board = board_with_pages(None);
        added_beforehand(&board, library.path());
        // The pages stay at the connection: the first one offered cannot be written.
        let streaming = Arc::new(Mutex::new(Vec::new()));
        let seen = streaming.clone();
        let watched = board.clone();
        let store = store_with(move |n| {
            seen.lock().unwrap().push(watched.is_streaming());
            match n {
                1 if !asked_first => Err("the disk is full".into()),
                _ => Ok(()),
            }
        });
        if asked_first {
            board.power_off();
        }
        let mut run = Running::start(
            vec![SimDevice::Board(board.clone())],
            library.path(),
            TabletOptions::default(),
            Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
            store,
        );
        if !asked_first {
            run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.error.is_some()));
            assert_eq!(board.stored_page_count(), 3);
            assert_eq!(run.service.live_pages_first(), Ok(()));
        }
        let (sender, inputs) = mpsc::channel();
        run.service.start_live(Box::new(ChannelSink(sender)));
        if asked_first {
            board.power_on();
        }
        let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
        assert!(matches!(
            started,
            LiveInput::Started {
                kind: TabletKind::Blackboard,
                ..
            }
        ));
        let status = run.wait(|s| s.connection == Connection::Live);
        say!("asked first: {asked_first}, {:?}", status.last_sync);
        assert_eq!(
            board.stored_page_count(),
            0,
            "every page in the library first"
        );
        assert_eq!(notes(library.path()).len(), 3);
        assert!(
            streaming.lock().unwrap().iter().all(|s| !s),
            "nothing asked of the stream before the pages were kept"
        );
        let syncing = run
            .seen
            .iter()
            .position(|s| s.connection == Connection::Syncing && s.pending.is_some());
        assert!(syncing.is_some(), "the sync shown while live mode waits");
        run.service.stop_live();
        run.service.shutdown();
    }
}

/// SPEC §4.2: without the automatic sync or without "delete after import", live mode does not
/// start while the blackboard holds pages: refused at once while it is connected, or as soon as
/// it connects; nothing asked of the tablet; once the user's confirmed sync imported them, live
/// mode starts (checked by removing the refusal: live mode then streams).
#[test]
fn without_the_permission_live_mode_waits_for_the_pages_to_be_imported() {
    let _report = common::report("blackboard: the pages first, asked");
    for (options, asked_first) in [
        (options(true, false), false),
        (options(false, true), false),
        (options(true, false), true),
    ] {
        let library = new_library();
        let board = board_with_pages(None);
        added_beforehand(&board, library.path());
        if asked_first {
            board.power_off();
        }
        let mut run = Running::start(
            vec![SimDevice::Board(board.clone())],
            library.path(),
            options,
            Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
            store_with(|_| Ok(())),
        );
        if !asked_first {
            run.wait(|s| s.connection == Connection::Connected);
            assert_eq!(
                run.service.live_pages_first(),
                Err(DeviceError::BlackboardPagesFirst { pages: 3 })
            );
        }
        // Asked anyway (a race with the connection, or before it): refused by the service.
        let (sender, inputs) = mpsc::channel();
        run.service.start_live(Box::new(ChannelSink(sender)));
        if asked_first {
            board.power_on();
        }
        let input = inputs.recv_timeout(WAIT).unwrap();
        let input = match input {
            LiveInput::State(LiveState::Waiting) => inputs.recv_timeout(WAIT).unwrap(),
            other => other,
        };
        assert_eq!(input, LiveInput::PagesFirst { pages: 3 });
        let status = run.wait(|s| s.connection == Connection::Connected && s.pending.is_none());
        assert_eq!(status.device.unwrap().stored_pages, 3);
        assert!(!board.is_streaming());
        assert_eq!(board.stats().live_records, 0);
        assert_eq!((board.stats().downloads, board.stored_page_count()), (0, 3));
        // The user confirms the import; then live mode starts.
        run.service.sync_now(true).unwrap();
        run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.deleted == 3));
        assert_eq!(run.service.live_pages_first(), Ok(()));
        let (sender, inputs) = mpsc::channel();
        run.service.start_live(Box::new(ChannelSink(sender)));
        records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
        run.wait(|s| s.connection == Connection::Live);
        run.service.stop_live();
        run.service.shutdown();
    }
}

/// The note made from a page of the blackboard, and the library.
fn the_note(root: &Path) -> (PathBuf, ardoise_core::format::NoteFile) {
    let paths = notes(root);
    assert_eq!(paths.len(), 1, "{paths:?}");
    let file = Library::open(root).unwrap().read(&paths[0]).unwrap().file;
    (paths[0].clone(), file)
}

/// SPEC §4.1: a screen stored, synced, written on, stored again, synced: one note, holding all
/// of it, at the same path with its title, tags and favourite mark (after a retitle), its
/// creation date kept; a sync run again imports nothing.
#[test]
fn a_screen_stored_again_updates_its_note() {
    let _report = common::report("blackboard: a screen stored again updates its note");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let pages = reference_board_pages();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.write(&pages[0]);
    board.press_store();
    let first = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.is_some());
    let (path, _) = the_note(library.path());
    let opened = Library::open(library.path()).unwrap();
    let retitled = opened.retitle(&path, "Leçon du jour", None).unwrap().path;
    opened
        .set_tags(&retitled, &["classe".to_owned()], None)
        .unwrap();
    opened.set_favorite(&retitled, true, None).unwrap();

    board.write(&pages[1]);
    board.press_store();
    let second = board.stored_pages()[0].clone();
    assert!(second.bytes.starts_with(&first.bytes));
    let status = run.wait(|s| synced_after(s, &status.last_sync));
    let last = status.last_sync.clone().unwrap();
    assert_eq!(last.error, None);
    let (path, file) = the_note(library.path());
    assert_eq!(path, retitled, "the same file");
    assert_eq!(last.saved, [path.display().to_string()]);
    assert_eq!(file.note.title, "Leçon du jour");
    assert_eq!(file.note.tags, ["classe"]);
    assert!(file.note.favorite);
    assert_eq!(file.note.created, i64::from(first.time) * 1000);
    assert_eq!(file.original.as_deref(), Some(second.bytes.as_slice()));
    let page = DownloadedPage {
        announced_size: 0,
        bytes: second.bytes.clone(),
        timestamp: Some(i64::from(second.time)),
        kind: TabletKind::Blackboard,
        previous: None,
    };
    assert_eq!(
        file.note.id,
        page_note_id(&page),
        "the id of the page it holds"
    );
    // Nothing new afterwards, however often it syncs.
    run.service.sync_now(false).unwrap();
    let again = run.wait(|s| synced_after(s, &status.last_sync));
    assert_eq!(again.last_sync.unwrap().saved.len(), 0);
    assert_eq!(notes(library.path()).len(), 1);
    run.service.shutdown();
}

/// SPEC §4.1, a day without the PC: the screen of a note is written on and stored twice with no
/// host near, never erased. The page in between left the tablet unseen; the last one, which names
/// it, still updates the note.
#[test]
fn a_screen_stored_twice_between_two_syncs_updates_its_note() {
    let _report = common::report("blackboard: a screen stored twice between two syncs");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let pages = reference_board_pages();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    board.write(&pages[0]);
    board.press_store();
    let first = board.stored_pages()[0].clone();
    let status = run.wait(|s| s.last_sync.is_some());
    let (path, _) = the_note(library.path());

    board.power_off();
    run.wait(|s| s.connection != Connection::Connected);
    board.clock().advance(Duration::from_secs(60));
    board.write(&pages[1]);
    board.press_store();
    let missed = board.stored_pages()[0].clone();
    board.clock().advance(Duration::from_secs(60));
    board.write(&pages[0]);
    board.press_store();
    let stored = board.stored_pages();
    assert_eq!(stored.len(), 1, "the page in between is replaced");
    assert!(first.time < missed.time && missed.time < stored[0].time);
    board.power_on();
    let status = run.wait(|s| synced_after(s, &status.last_sync));
    assert_eq!(status.last_sync.unwrap().error, None);
    let (after, file) = the_note(library.path());
    assert_eq!(after, path, "the same file");
    assert_eq!(file.original.as_ref(), Some(&stored[0].bytes));
    assert_eq!(file.note.created, i64::from(first.time) * 1000);
    run.service.shutdown();
}

/// SPEC §4.1: the earlier note is updated only when it was not edited since its import and the
/// new page holds it whole; otherwise a new note, as for any page. Edited ink, the note in the
/// trash, a page that does not start with the earlier one: two notes (each guard checked by
/// removing it: one note then).
#[test]
fn a_screen_stored_again_adds_a_note_when_its_earlier_note_was_edited_or_is_not_held_whole() {
    let _report = common::report("blackboard: a screen stored again, a second note");
    for case in ["edited", "trash", "not held whole"] {
        let library = new_library();
        let board = SimBoard::blackboard();
        added_beforehand(&board, library.path());
        let pages = reference_board_pages();
        let mut run = Running::start(
            vec![SimDevice::Board(board.clone())],
            library.path(),
            TabletOptions::default(),
            Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
            store_with(|_| Ok(())),
        );
        run.wait(|s| s.connection == Connection::Connected);
        board.write(&pages[0]);
        board.press_store();
        let first = board.stored_pages()[0].clone();
        let status = run.wait(|s| s.last_sync.is_some());
        let (path, file) = the_note(library.path());
        let opened = Library::open(library.path()).unwrap();
        match case {
            "edited" => {
                let loaded = opened.read(&path).unwrap();
                let mut edited = loaded.file.clone();
                edited.note.strokes.pop();
                opened.save(&path, &edited, &loaded.stamp).unwrap();
            }
            "trash" => {
                opened.trash(&path).unwrap();
            }
            _ => {}
        }
        if case == "not held whole" {
            board.store_raw_screen(second_screen(&first.bytes));
        } else {
            board.write(&pages[1]);
            board.press_store();
        }
        let second = board.stored_pages()[0].clone();
        let status = run.wait(|s| synced_after(s, &status.last_sync));
        let last = status.last_sync.clone().unwrap();
        say!("{case}: {last:?}");
        assert_eq!(last.error, None);
        let expected = match case {
            "trash" => 1,
            _ => 2,
        };
        assert_eq!(notes(library.path()).len(), expected, "{case}");
        let kept = kept_bytes(library.path());
        assert!(kept.contains(&second.bytes), "{case}");
        if case != "trash" {
            // The earlier note is as it was.
            let back = opened.read(&path).unwrap().file;
            assert_eq!(back.original, file.original, "{case}");
        }
        run.service.shutdown();
    }
}

/// Records that do not start with `earlier`: the same screen's records shifted by one record.
fn second_screen(earlier: &[u8]) -> Vec<u8> {
    let mut bytes = earlier[7..].to_vec();
    bytes.extend_from_slice(&earlier[..7]);
    bytes.extend_from_slice(earlier);
    bytes
}

// --- Positions (H8, Q17): the blackboard held four ways (docs/design/blackboard.md, « Positions ») ---

/// Where the user's "up" and "right" point in the blackboard's own frame (x across its screen, y
/// down to its buttons), held as `position`: from where its buttons are, not from the code that
/// turns its points. Held with the buttons on the left, the tablet was turned a quarter turn
/// clockwise: its left edge is at the top, its top edge on the right.
fn user_axes(position: BoardPosition) -> ((i32, i32), (i32, i32)) {
    match position {
        // (up, right)
        BoardPosition::ButtonsBottom => ((0, -1), (1, 0)),
        BoardPosition::ButtonsTop => ((0, 1), (-1, 0)),
        BoardPosition::ButtonsLeft => ((-1, 0), (0, -1)),
        BoardPosition::ButtonsRight => ((1, 0), (0, 1)),
    }
}

/// What the user holding the blackboard as `position` writes: a "Γ", up from the middle of the
/// screen then to the right, as two point lists in the tablet's own frame. A wrong turn or a
/// mirror sends one of its two strokes the wrong way.
fn gamma(position: BoardPosition) -> [Vec<Point>; 2] {
    let ((ux, uy), (rx, ry)) = user_axes(position);
    let (cx, cy) = (10_000_i32, 13_000_i32);
    let at = |x: i32, y: i32| Point {
        x: u16::try_from(x).unwrap(),
        y: u16::try_from(y).unwrap(),
        pressure: 900,
    };
    let up: Vec<Point> = (0..20)
        .map(|i| at(cx + ux * i * 200, cy + uy * i * 200))
        .collect();
    let (tx, ty) = (cx + ux * 19 * 200, cy + uy * 19 * 200);
    let right: Vec<Point> = (0..10)
        .map(|i| at(tx + rx * i * 200, ty + ry * i * 200))
        .collect();
    [up, right]
}

fn stroke_of(points: Vec<Point>) -> ardoise_proto::stroke::Stroke {
    ardoise_proto::stroke::Stroke {
        time: ardoise_proto::stroke::StrokeTime::Unknown,
        pen: None,
        points,
        lost_points: 0,
    }
}

/// The direction a list of page points goes, as (sign of dx, sign of dy).
fn heading(points: &[(f32, f32)]) -> (i32, i32) {
    let (first, last) = (points[0], points[points.len() - 1]);
    let sign = |d: f32| {
        if d.abs() < 1.0 {
            0
        } else if d > 0.0 {
            1
        } else {
            -1
        }
    };
    (sign(last.0 - first.0), sign(last.1 - first.1))
}

/// The page points of each stroke of a note.
fn page_points(note: &ardoise_core::note::Note) -> Vec<Vec<(f32, f32)>> {
    note.strokes
        .iter()
        .map(|s| s.points.iter().map(|p| (p.x, p.y)).collect())
        .collect()
}

/// SPEC §4.1 (Q17): a page written with the blackboard held in each position becomes an upright
/// note: its "Γ" goes up then right on the page, which is landscape for a landscape position; the
/// note keeps the tablet's bytes and says the position.
#[test]
fn in_each_position_a_stored_page_becomes_an_upright_note() {
    let _report = common::report("blackboard: the four positions, stored pages");
    for position in BoardPosition::ALL {
        let library = new_library();
        let board = SimBoard::blackboard();
        added_beforehand(&board, library.path());
        let [up, right] = gamma(position);
        board.draw_page(&[stroke_of(up), stroke_of(right)]);
        let stored = board.stored_pages()[0].clone();
        let mut run = Running::start(
            vec![SimDevice::Board(board.clone())],
            library.path(),
            TabletOptions {
                board_position: position,
                // The Slate's own setting plays no part.
                orientation: Orientation::PortraitRight,
                ..TabletOptions::default()
            },
            Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
            store_with(|_| Ok(())),
        );
        let status = run.wait(|s| s.last_sync.is_some());
        assert_eq!(status.last_sync.unwrap().error, None);
        let (_, file) = the_note(library.path());
        let page = file.note.page;
        assert_eq!(page, board_page(position), "{position:?}");
        assert_eq!(page.width > page.height, position.is_landscape());
        let strokes = page_points(&file.note);
        assert_eq!(strokes.len(), 2, "{position:?}");
        assert_eq!(heading(&strokes[0]), (0, -1), "{position:?}: up the page");
        assert_eq!(heading(&strokes[1]), (1, 0), "{position:?}: then right");
        for &(x, y) in strokes.iter().flatten() {
            assert!(
                x <= page.width as f32 && y <= page.height as f32,
                "{position:?}"
            );
        }
        assert_eq!(file.original.as_deref(), Some(stored.bytes.as_slice()));
        assert_eq!(board_position_of(&file), Ok(position));
        say!("{position:?}: {} × {}", page.width, page.height);
        run.service.shutdown();
    }
}

/// Touching live records as page points, until `n` of them came. A `Reoriented` or a `Started` among
/// them is a failure: a test that expects one reads it first.
fn touching_points(inputs: &Receiver<LiveInput>, n: usize) -> Vec<(f32, f32)> {
    let mut received = Vec::new();
    while touching(&received).len() < n {
        match inputs.recv_timeout(WAIT).expect("records in time") {
            LiveInput::Records { records, .. } => received.extend(records),
            LiveInput::State(LiveState::Stopped) => panic!("live mode stopped"),
            input @ (LiveInput::Reoriented { .. } | LiveInput::Started { .. }) => {
                panic!("unexpected {input:?}")
            }
            _ => {}
        }
    }
    touching(&received)
        .into_iter()
        .map(|(x, y, _)| (f32::from(x), f32::from(y)))
        .collect()
}

/// A script writing the "Γ" of `position`.
fn gamma_script(position: BoardPosition) -> PenScript {
    let [up, right] = gamma(position);
    PenScript::new()
        .near(up)
        .away(Duration::from_millis(300))
        .near(right)
        .away(Duration::from_millis(300))
}

/// The "Γ" received live goes up then right on a page of `size`.
fn upright_gamma(points: &[(f32, f32)], size: ardoise_core::note::PageSize, what: &str) {
    let (up, right) = points.split_at(20);
    assert_eq!(heading(up), (0, -1), "{what}: up the page");
    assert_eq!(heading(right), (1, 0), "{what}: then right");
    for &(x, y) in points {
        assert!(x <= size.width as f32 && y <= size.height as f32, "{what}");
    }
}

/// The position a quarter turn clockwise from `position`.
fn quarter_turn_from(position: BoardPosition) -> BoardPosition {
    BoardPosition::ALL
        .into_iter()
        .find(|p| p.quarter_turns() == (position.quarter_turns() + 1) % 4)
        .unwrap()
}

/// The `Reoriented` the service sends when the blackboard is set to `position` during its run.
fn reoriented_for(position: BoardPosition) -> LiveInput {
    LiveInput::Reoriented {
        width: 20_500,
        height: 27_200,
        orientation: Orientation::from_quarter_turns(position.quarter_turns()),
    }
}

/// SPEC §4.2 (Q17, Q19): in live mode each record is turned as it arrives, for the position of the
/// run: `Started` gives its quarter turns (the live page's size follows), the "Γ" goes up then
/// right on the page. A position set during the run (the live window's switch, or the settings) is
/// taken at once: the sink is told (`Reoriented`, with the new position's quarter turns, before
/// any record turned the new way) and what the hand writes from then on comes upright for it; the
/// Slate's orientation still turns nothing. The next run starts with the new position.
#[test]
fn in_each_position_live_mode_is_upright_and_a_run_takes_a_new_position_at_once() {
    let _report = common::report("blackboard: the four positions, live mode");
    for position in BoardPosition::ALL {
        let library = new_library();
        let board = SimBoard::blackboard();
        added_beforehand(&board, library.path());
        let options = TabletOptions {
            board_position: position,
            ..TabletOptions::default()
        };
        let mut run = Running::start(
            vec![SimDevice::Board(board.clone())],
            library.path(),
            options,
            Arc::new(Writer {
                board: board.clone(),
                script: gamma_script(position),
            }),
            store_with(|_| Ok(())),
        );
        run.wait(|s| s.connection == Connection::Connected);
        let (sender, inputs) = mpsc::channel();
        run.service.start_live(Box::new(ChannelSink(sender)));
        let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
        assert_eq!(
            started,
            LiveInput::Started {
                width: 20_500,
                height: 27_200,
                orientation: Orientation::from_quarter_turns(position.quarter_turns()),
                kind: TabletKind::Blackboard,
            },
            "{position:?}"
        );
        let what = format!("{position:?}");
        upright_gamma(&touching_points(&inputs, 30), board_page(position), &what);

        // The user turns the tablet a quarter turn clockwise and sets it so during the run: the
        // run takes it at once.
        let other = quarter_turn_from(position);
        run.service.set_options(TabletOptions {
            board_position: other,
            ..options
        });
        let (reoriented, between) = records_until(&inputs, |i| {
            matches!(i, LiveInput::Reoriented { .. } | LiveInput::Started { .. })
        });
        assert_eq!(
            reoriented,
            reoriented_for(other),
            "{position:?} to {other:?}"
        );
        assert!(
            touching(&between).is_empty(),
            "nothing was written meanwhile"
        );
        run.wait(|s| s.options.board_position == other);
        board.draw_live(gamma_script(other));
        let what = format!("{position:?}, then {other:?} during the run");
        upright_gamma(&touching_points(&inputs, 30), board_page(other), &what);

        // The Slate's orientation turns nothing (`touching_points` fails on a `Reoriented`).
        run.service.set_options(TabletOptions {
            board_position: other,
            orientation: Orientation::PortraitRight,
            ..options
        });
        run.wait(|s| s.options.orientation == Orientation::PortraitRight);
        board.draw_live(gamma_script(other));
        let what = format!("{other:?}, the Slate's orientation changed");
        upright_gamma(&touching_points(&inputs, 30), board_page(other), &what);
        run.service.stop_live();
        records_until(&inputs, |i| *i == LiveInput::State(LiveState::Stopped));

        // The next run starts as set now.
        let (sender, inputs) = mpsc::channel();
        run.service.start_live(Box::new(ChannelSink(sender)));
        let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
        let LiveInput::Started { orientation, .. } = started else {
            unreachable!()
        };
        assert_eq!(
            orientation.quarter_turns(),
            other.quarter_turns(),
            "{other:?}"
        );
        // The hand of the hook writes as before, holding the tablet as `position`: what it writes
        // comes turned a quarter turn clockwise more, the tablet being set to `other` now.
        let points = touching_points(&inputs, 30);
        let (up, right) = points.split_at(20);
        assert_eq!(heading(up), (1, 0), "{other:?}: the old hand's up");
        assert_eq!(heading(right), (0, 1), "{other:?}: the old hand's right");
        board.draw_live(gamma_script(other));
        let what = format!("{other:?}, the next run");
        upright_gamma(&touching_points(&inputs, 30), board_page(other), &what);
        run.service.stop_live();
        run.service.shutdown();
    }
}

/// A sink slower than the blackboard (called on the service's thread, it holds it up): the
/// notifications written meanwhile wait in the link, as they would behind a busy hub. Counts the
/// notifications of records it was given.
struct SlowSink(Sender<LiveInput>, Arc<AtomicU16>);

impl LiveSink for SlowSink {
    fn input(&mut self, input: LiveInput) {
        if matches!(input, LiveInput::Records { .. }) {
            self.1.fetch_add(1, Ordering::SeqCst);
            // Two notifications of the blackboard's pace (6 records at 120 a second) or so.
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.0.send(input);
    }
}

/// Q19: the position changed while the blackboard streams, at a moment the test does not choose
/// (real time, from another thread than the service's, notifications waiting in the link behind a
/// slow sink): every record reaches the sink exactly once, in order, those before the one
/// `Reoriented` turned the old way, those after it the new way, whether they were written before
/// the switch or not. The worker turns each record as it reads it and takes the change between two
/// notifications, so a record in flight is never turned twice (the page turns only what came
/// before `Reoriented`) nor left unturned.
#[test]
fn a_position_changed_while_records_stream_turns_each_record_once_the_way_of_its_moment() {
    let _report = common::report("blackboard: a switch racing with the records");
    let library = new_library();
    let board = SimBoard::real_time(SimBoardConfig::blackboard());
    added_beforehand(&board, library.path());
    // One long stroke of distinct points (2 s at the blackboard's rate).
    let written: Vec<Point> = (0..240_u16)
        .map(|i| Point {
            x: 2000 + i * 50,
            y: 3000 + i * 70,
            pressure: 900,
        })
        .collect();
    let (old, new) = (BoardPosition::ButtonsBottom, BoardPosition::ButtonsLeft);
    let mut run = Running::start_in_real_time(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions {
            board_position: old,
            ..TabletOptions::default()
        },
        Arc::new(Writer {
            board: board.clone(),
            script: PenScript::new()
                .near(written.clone())
                .away(Duration::from_millis(200)),
        }),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let (sender, inputs) = mpsc::channel();
    let delivered = Arc::new(AtomicU16::new(0));
    run.service
        .start_live(Box::new(SlowSink(sender, delivered.clone())));
    records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    let streaming = Instant::now();
    // Some of the stroke first, then the switch while the rest streams.
    let mut before = Vec::new();
    while touching(&before).len() < 60 {
        if let LiveInput::Records { records, .. } = inputs.recv_timeout(WAIT).unwrap() {
            before.extend(records);
        }
    }
    // By now the blackboard has written more than the sink was given: the rest waits in the link.
    let elapsed = streaming.elapsed();
    let given = touching(&before).len();
    let notifications = delivered.load(Ordering::SeqCst);
    run.service.set_options(TabletOptions {
        board_position: new,
        ..TabletOptions::default()
    });
    let (reoriented, more) = records_until(&inputs, |i| matches!(i, LiveInput::Reoriented { .. }));
    assert_eq!(reoriented, reoriented_for(new));
    before.extend(more);
    let mut after = Vec::new();
    while touching(&before).len() + touching(&after).len() < written.len() {
        match inputs.recv_timeout(WAIT).expect("the rest of the stroke") {
            LiveInput::Records { records, .. } => after.extend(records),
            other => assert!(
                !matches!(
                    other,
                    LiveInput::Reoriented { .. } | LiveInput::Started { .. }
                ),
                "{other:?}"
            ),
        }
    }
    let (before, after) = (touching(&before), touching(&after));
    let written_by_then = elapsed.as_secs_f64() * 120.0;
    say!(
        "switch after {elapsed:?} ({notifications} notifications, {given} records given, about \
         {written_by_then:.0} written): {} records turned the old way, {} the new way",
        before.len(),
        after.len()
    );
    assert!(
        written_by_then > given as f64 + 12.0,
        "records were waiting in the link when the switch came"
    );
    assert!(
        !after.is_empty(),
        "the switch came while the stroke was streaming"
    );
    let turned = |point: &Point, position: BoardPosition| {
        let (x, y) = orient_board(point.x, point.y, position);
        (x, y, point.pressure)
    };
    let (first, rest) = written.split_at(before.len());
    let expected_before: Vec<_> = first.iter().map(|p| turned(p, old)).collect();
    let expected_after: Vec<_> = rest.iter().map(|p| turned(p, new)).collect();
    assert_eq!(
        before, expected_before,
        "before the switch: the old way, once each"
    );
    assert_eq!(
        after, expected_after,
        "after the switch: the new way, once each"
    );
    run.service.stop_live();
    run.service.shutdown();
}

/// Q19: after a position set during the run, a lost link and its reconnection keep it: no second
/// `Started` (the hub keeps the page it turned), and the records of the new link come turned for the
/// new position.
#[test]
fn a_run_that_reconnects_after_a_position_change_keeps_the_new_position() {
    let _report = common::report("blackboard: reconnecting after a switch");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    // The tablet is held with its buttons on the left, set upright by mistake.
    let held = BoardPosition::ButtonsLeft;
    let options = TabletOptions::default();
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        options,
        // Writes a "Γ" each time live mode starts on the blackboard, the new link's included.
        Arc::new(Writer {
            board: board.clone(),
            script: gamma_script(held),
        }),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    touching_points(&inputs, 30);
    run.service.set_options(TabletOptions {
        board_position: held,
        ..options
    });
    let (reoriented, _) = records_until(&inputs, |i| matches!(i, LiveInput::Reoriented { .. }));
    assert_eq!(reoriented, reoriented_for(held));
    board.disconnect_after(Duration::from_millis(100));
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Reconnecting));
    records_until(&inputs, |i| *i == LiveInput::State(LiveState::Live));
    // `touching_points` fails on a second `Started` or another `Reoriented`.
    let what = "the new link, after the switch";
    upright_gamma(&touching_points(&inputs, 30), board_page(held), what);
    assert_eq!(board.stats().links_lost, 1);
    run.service.stop_live();
    run.service.shutdown();
}

/// SPEC §4.1 (Q17): a screen stored with the blackboard held on its left side, the position then
/// set to the right, the same screen written on and stored again: its note is updated and stays
/// the way up it was made in (the same screen), through the service and its sync. A new screen
/// then comes the way it is set now.
#[test]
fn a_screen_stored_again_after_the_position_changed_keeps_the_way_up_of_its_note() {
    let _report = common::report("blackboard: a screen stored again in another position");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let options = TabletOptions {
        board_position: BoardPosition::ButtonsLeft,
        ..TabletOptions::default()
    };
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        options,
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    run.wait(|s| s.connection == Connection::Connected);
    let [up, right] = gamma(BoardPosition::ButtonsLeft);
    board.write(&[stroke_of(up)]);
    board.press_store();
    let status = run.wait(|s| s.last_sync.is_some());
    let (path, file) = the_note(library.path());
    assert_eq!(board_position_of(&file), Ok(BoardPosition::ButtonsLeft));

    run.service.set_options(TabletOptions {
        board_position: BoardPosition::ButtonsRight,
        ..options
    });
    run.wait(|s| s.options.board_position == BoardPosition::ButtonsRight);
    board.write(&[stroke_of(right)]);
    board.press_store();
    let second = board.stored_pages()[0].clone();
    let status = run.wait(|s| synced_after(s, &status.last_sync));
    assert_eq!(status.last_sync.as_ref().unwrap().error, None);
    let (again, file) = the_note(library.path());
    assert_eq!(again, path, "the same note");
    assert_eq!(file.original.as_deref(), Some(second.bytes.as_slice()));
    assert_eq!(board_position_of(&file), Ok(BoardPosition::ButtonsLeft));
    assert_eq!(file.note.page, board_page(BoardPosition::ButtonsLeft));
    let strokes = page_points(&file.note);
    assert_eq!(heading(&strokes[0]), (0, -1), "up the page");
    assert_eq!(heading(&strokes[1]), (1, 0), "then right");

    // A new screen comes the way it is set now.
    board.erase();
    let [up, _] = gamma(BoardPosition::ButtonsRight);
    board.draw_page(&[stroke_of(up)]);
    let status = run.wait(|s| synced_after(s, &status.last_sync));
    let last = status.last_sync.unwrap();
    assert_eq!((last.error, last.saved.len()), (None, 1));
    let newest = PathBuf::from(&last.saved[0]);
    assert_ne!(newest, path);
    let file = Library::open(library.path())
        .unwrap()
        .read(&newest)
        .unwrap()
        .file;
    assert_eq!(board_position_of(&file), Ok(BoardPosition::ButtonsRight));
    assert_eq!(heading(&page_points(&file.note)[0]), (0, -1));
    run.service.shutdown();
}

// --- after the review of the H8 work -------------------------------------------------------------

/// The app's page store, failing for the pages whose time is in `failing` (shared: the test
/// changes it), and telling whether the tablet streamed when each page was offered.
fn store_failing_for(
    failing: Arc<Mutex<Vec<u32>>>,
    board: SimBoard,
    streaming: Arc<Mutex<Vec<bool>>>,
) -> PageStore {
    Box::new(
        move |root: &Path, page: DownloadedPage, context: &PageContext| {
            streaming.lock().unwrap().push(board.is_streaming());
            let time = u32::try_from(page.timestamp.unwrap_or(0)).unwrap_or(0);
            if failing.lock().unwrap().contains(&time) {
                return Err("the disk is full".into());
            }
            let library = Library::open(root).map_err(|e| e.to_string())?;
            let mut sink = LibrarySink::new(&library, "", context.size, "Calque 1", || NOW_MS)
                .with_orientation(context.orientation);
            sink.store_page(page)
        },
    )
}

/// A live run waiting for the blackboard, which then connects with its pages: the pre-live sync
/// is cut by a lost link in the middle; at the reconnection the sync resumes, and live mode
/// starts only once the pages are in the library (finding 1 of the review: the run was marked
/// checked before its sync ran, and started on the reconnection with the pages on the tablet).
#[test]
fn a_pre_live_sync_cut_by_a_lost_link_resumes_before_live_mode() {
    let _report = common::report("blackboard: the pre-live sync cut by a lost link");
    let library = new_library();
    let board = board_with_pages(None);
    added_beforehand(&board, library.path());
    board.power_off();
    let streaming = Arc::new(Mutex::new(Vec::new()));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_failing_for(Arc::default(), board.clone(), streaming.clone()),
    );
    // The link drops when the host deletes the first page (its note is written).
    let cut = board.clone();
    board.on_next_download(move || cut.disconnect_at_next_request());
    let (sender, inputs) = mpsc::channel();
    run.service.start_live(Box::new(ChannelSink(sender)));
    board.power_on();
    let (started, _) = records_until(&inputs, |i| matches!(i, LiveInput::Started { .. }));
    assert!(matches!(
        started,
        LiveInput::Started {
            kind: TabletKind::Blackboard,
            ..
        }
    ));
    say!("{:?}", board.stats());
    assert_eq!(board.stats().links_lost, 1, "the link was cut");
    assert_eq!(
        board.stored_page_count(),
        0,
        "every page fetched before live mode"
    );
    assert_eq!(notes(library.path()).len(), 3);
    assert!(streaming.lock().unwrap().iter().all(|s| !s));
    run.wait(|s| s.connection == Connection::Live);
    run.service.stop_live();
    run.service.shutdown();
}

/// SPEC §4.2: when the pre-live sync leaves pages on the tablet (a page that cannot be written
/// here), live mode does not start: the run ends with `PagesFirst`, the sync's error stays in
/// `lastSync`, nothing is asked of the stream (finding 2 of the review: live mode started
/// whatever the sync's outcome). Both orders.
#[test]
fn a_pre_live_sync_that_leaves_pages_ends_the_run_with_pages_first() {
    let _report = common::report("blackboard: the pre-live sync leaves pages");
    for asked_first in [true, false] {
        let library = new_library();
        let board = board_with_pages(None);
        let first = board.stored_pages()[0].time;
        added_beforehand(&board, library.path());
        if asked_first {
            board.power_off();
        }
        let failing = Arc::new(Mutex::new(vec![first]));
        let streaming = Arc::new(Mutex::new(Vec::new()));
        let mut run = Running::start(
            vec![SimDevice::Board(board.clone())],
            library.path(),
            TabletOptions::default(),
            Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
            store_failing_for(failing.clone(), board.clone(), streaming.clone()),
        );
        if !asked_first {
            // The automatic sync at the connection fails on the first page too.
            run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.error.is_some()));
        }
        let (sender, inputs) = mpsc::channel();
        run.service.start_live(Box::new(ChannelSink(sender)));
        if asked_first {
            board.power_on();
        }
        let refused = loop {
            match inputs.recv_timeout(WAIT).expect("live input in time") {
                LiveInput::PagesFirst { pages } => break pages,
                LiveInput::Started { .. } => panic!("live mode started with pages on the tablet"),
                _ => {}
            }
        };
        assert_eq!(refused, 3);
        let status = run.wait(|s| s.connection == Connection::Connected && s.pending.is_none());
        let last = status.last_sync.unwrap();
        assert_eq!(
            last.error.unwrap().code,
            "libraryAccess",
            "the sync's error stays"
        );
        assert!(!board.is_streaming());
        assert_eq!(board.stats().live_records, 0);
        assert!(streaming.lock().unwrap().iter().all(|s| !s));
        assert_eq!(board.stored_page_count(), 3);
        run.service.shutdown();
    }
}

/// Clean rescue copies are imported first; one that cannot be imported stops neither the next
/// copy nor the tablet's pages, stays, and is said at the end (finding 3 of the review: it ended
/// the sync before anything else, at every sync).
#[test]
fn a_rescue_copy_that_cannot_be_imported_stops_nothing_else() {
    let _report = common::report("blackboard: a rescue copy that cannot be imported");
    let library = new_library();
    let board = SimBoard::blackboard();
    board.draw_page(&reference_board_pages()[2]);
    added_beforehand(&board, library.path());
    // Two copies kept aside by an earlier sync, of pages the tablet no longer holds.
    let store = RescueStore::new(Some(library.path()), None);
    let copy = |time: u32, page: usize| {
        let other = SimBoard::blackboard();
        other.draw_page(&reference_board_pages()[page]);
        let bytes = other.stored_pages()[0].bytes.clone();
        let page = DownloadedPage {
            announced_size: 0,
            bytes: bytes.clone(),
            timestamp: Some(i64::from(time)),
            kind: TabletKind::Blackboard,
            previous: None,
        };
        store.save(&page, RescueKind::Clean).unwrap();
        bytes
    };
    let tablet_page = board.stored_pages()[0].clone();
    let first = tablet_page.time - 120;
    let _ = copy(first, 0);
    let second = copy(tablet_page.time - 60, 1);
    let failing = Arc::new(Mutex::new(vec![first]));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_failing_for(failing.clone(), board.clone(), Arc::default()),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    say!("{last:?}");
    assert_eq!(last.error.as_ref().unwrap().code, "pageRescued");
    assert_eq!(last.saved.len(), 2, "the second copy and the tablet's page");
    let kept = kept_bytes(library.path());
    assert!(kept.contains(&second) && kept.contains(&tablet_page.bytes));
    assert_eq!(board.stored_page_count(), 0);
    assert_eq!(
        rescued(library.path(), RescueKind::Clean)
            .iter()
            .map(|(time, _)| *time)
            .collect::<Vec<_>>(),
        [first],
        "the copy that failed stays"
    );
    // Once it can be written, the next sync brings it.
    failing.lock().unwrap().clear();
    run.service.sync_now(false).unwrap();
    let done = run.wait(|s| synced_after(s, &status.last_sync));
    assert_eq!(done.last_sync.unwrap().error, None);
    assert_eq!(notes(library.path()).len(), 3);
    assert!(rescued(library.path(), RescueKind::Clean).is_empty());
    run.service.shutdown();
}

/// A page set apart as doubtful (a short-form page taken by another application while its
/// transfer stalled), then a later page that stops the sync: the error said is the later page's,
/// the doubtful one is in the log (finding 5 of the review: it replaced any such error).
#[test]
fn a_later_error_is_not_replaced_by_an_earlier_doubtful_page() {
    let _report = common::report("blackboard: the error of the page that stopped the sync");
    let library = new_library();
    let board = SimBoard::blackboard();
    board.draw_page(&reference_board_pages()[0]);
    let taken = board.stored_pages()[0].time;
    // Not whole records: unreadable.
    board.store_raw_page(vec![0xa1, 1, 2, 3, 4, 5, 6, 0xa1, 1, 2]);
    added_beforehand(&board, library.path());
    board.stall_next_download(70);
    let elsewhere = board.clone();
    board.on_next_download(move || elsewhere.page_taken_elsewhere(taken));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(|_| Ok(())),
    );
    let status = run.wait(|s| s.last_sync.is_some());
    let last = status.last_sync.clone().unwrap();
    say!("{last:?}");
    assert_eq!(last.error.as_ref().unwrap().code, "pageUnreadable");
    assert_eq!(
        rescued(library.path(), RescueKind::Doubtful)
            .iter()
            .map(|(time, bytes)| (*time, bytes.len()))
            .collect::<Vec<_>>(),
        [(taken, 70)],
        "what came of the page taken elsewhere is kept apart"
    );
    run.service.shutdown();
    assert!(logs(library.path()).contains("kept apart as doubtful"));
}

/// A page of the blackboard set apart as doubtful by a sync cut short by a lost link, then a sync
/// of the Slate that reads a page in part: the doubtful page is said first (its page may be lost,
/// the Slate's is safe in its note), and the other by the Slate's next sync.
#[test]
fn a_page_of_the_slate_read_in_part_never_hides_an_earlier_doubtful_page() {
    let library = new_library();
    let (tablet, board) = both_known(library.path());
    board.draw_page(&reference_board_pages()[0]);
    board.draw_page(&reference_board_pages()[1]);
    let taken = board.stored_pages()[0].time;
    board.stall_next_download(70);
    let elsewhere = board.clone();
    board.on_next_download(move || elsewhere.page_taken_elsewhere(taken));
    board.power_on();
    // The link is lost while the second page is stored, before its deletion.
    let lost = board.clone();
    let mut run = Running::start(
        vec![
            SimDevice::Slate(tablet.clone()),
            SimDevice::Board(board.clone()),
        ],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_with(move |n| {
            if n == 1 {
                lost.power_off();
            }
            Ok(())
        }),
    );
    let cut = run.wait(|s| s.last_sync.is_some()).last_sync.unwrap();
    assert_eq!(cut.error.unwrap().code, "tabletNotConnected");
    assert_eq!(rescued(library.path(), RescueKind::Doubtful).len(), 1);

    tablet.store_raw_page(vec![0x62, 0x38, 0x62, 0x74, 0x04, 0x01]);
    tablet.power_on();
    let status = run.wait(|s| {
        s.last_sync
            .as_ref()
            .is_some_and(|l| l.at != cut.at || l.deleted == 1)
    });
    let first = status.last_sync.unwrap();
    assert_eq!((first.saved.len(), first.deleted), (1, 1));
    assert_eq!(first.error.unwrap().code, "pageDoubtful");
    assert_eq!(tablet.stored_page_count(), 0);

    run.service.sync_now(false).unwrap();
    let status = run.wait(|s| {
        s.last_sync
            .as_ref()
            .is_some_and(|l| l.error.as_ref().is_none_or(|e| e.code != "pageDoubtful"))
    });
    assert_eq!(status.last_sync.unwrap().error.unwrap().code, "pagePartial");
    run.service.sync_now(false).unwrap();
    let status = run.wait(|s| s.last_sync.as_ref().is_some_and(|l| l.error.is_none()));
    assert_eq!(status.error, None, "each is said once");
    run.service.shutdown();
}

/// Pages held in memory (nothing could be written anywhere) all stay held when the first of them
/// cannot be written again; each comes once it can (finding 6 of the review).
#[test]
fn pages_held_in_memory_stay_held_until_each_can_be_written() {
    let _report = common::report("blackboard: pages held in memory");
    let library = new_library();
    let board = SimBoard::blackboard();
    added_beforehand(&board, library.path());
    let blocked = library.path().join("_ardoise").join("rescued-pages");
    std::fs::write(&blocked, b"not a folder").unwrap();
    let failing = Arc::new(Mutex::new(Vec::new()));
    let mut run = Running::start(
        vec![SimDevice::Board(board.clone())],
        library.path(),
        TabletOptions::default(),
        Arc::new(ardoise_sim::SimHooks::for_board(board.clone())),
        store_failing_for(failing.clone(), board.clone(), Arc::default()),
    );
    run.wait(|s| s.connection == Connection::Connected);
    // Each page fails while its time is in `failing` (the store sees the page's time).
    let mut pages = Vec::new();
    let mut before = None;
    for drawing in &reference_board_pages()[..2] {
        board.write(drawing);
        board.clock().advance(Duration::from_secs(2));
        // The page's time is the tablet's clock when stored (later than any page before).
        let time = u32::try_from(board.tablet_time()).unwrap();
        failing.lock().unwrap().extend([time, time + 1]);
        board.press_store();
        let page = board.stored_pages()[0].clone();
        failing.lock().unwrap().push(page.time);
        let status = run.wait(|s| synced_after(s, &before));
        assert_eq!(
            status
                .last_sync
                .as_ref()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .code,
            "pageNotSaved"
        );
        before = status.last_sync.clone();
        board.erase();
        pages.push(page);
    }
    assert_eq!(board.stored_page_count(), 0, "both left the tablet");
    // The first held page still cannot be written; the second can.
    let first = pages[0].time;
    failing.lock().unwrap().retain(|time| *time == first);
    run.service.sync_now(false).unwrap();
    let status = run.wait(|s| synced_after(s, &before));
    assert_eq!(
        status
            .last_sync
            .as_ref()
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .code,
        "pageNotSaved"
    );
    assert_eq!(
        kept_bytes(library.path()),
        std::slice::from_ref(&pages[1].bytes)
    );
    // Then the first too.
    failing.lock().unwrap().clear();
    run.service.sync_now(false).unwrap();
    let done = run.wait(|s| synced_after(s, &status.last_sync));
    assert_eq!(done.last_sync.unwrap().error, None);
    let mut expected = vec![pages[0].bytes.clone(), pages[1].bytes.clone()];
    expected.sort();
    assert_eq!(kept_bytes(library.path()), expected);
    run.service.shutdown();
}
