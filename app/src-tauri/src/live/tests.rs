//! Tests of the live hub: windows and batches, pages written to the library and read back,
//! the JSON shapes of `app/ui/src/lib/live.ts`, and the latency of the Rust side.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use ardoise_core::format::NoteFile;
use ardoise_core::library::Library;
use ardoise_core::note::{Origin, PageObject, PageSize, Paper};
use ardoise_core::settings::{LiveButton, Orientation};
use ardoise_device::service::{LiveInput, LiveSink, LiveState};
use ardoise_device::transport::TabletKind;
use ardoise_ink::{Rgba, Tool};
use ardoise_media::microphone::{CaptureStatus, Level, simulated_narration};
use ardoise_media::replay::ReplayOptions;
use ardoise_media::{AudioClip, MediaError, Narration, NarrationBase, decode_narration};
use ardoise_proto::live::LiveRecord;
use ardoise_proto::stroke::Point as PenPoint;
use serde_json::{Value, json};
use tauri::ipc::{Channel, InvokeResponseBody};

use super::hub::{
    BatchSink, ButtonSetting, HubConfig, HubSink, LiveError, LiveHub, Start, StartOptions,
    save_wait,
};
use super::model::{
    ForkReason, ForkedSheet, LiveBatch, LiveCommand, LiveCommandKind, LiveEvent, LiveMark, LivePen,
    LivePoint, LiveSessionState, LiveStroke, LiveStyle, LiveViewState, MAX_MARK_POINTS, MAX_MARKS,
    MAX_MARKS_POINTS, MarkPoint,
};
use super::pen::tests::RED_PEN;
use super::pen::{ComputerPenInput, ComputerSample};
use super::session::LiveSession;
use crate::commands::CommandError;
use crate::library::tests::{library, sample_note};
use crate::library::{now_ms, path_text};
use crate::narration::{
    NarrationRuntime, NarrationTarget, PageChange, PageLog, Source, give_to_hub, start_in,
};
use crate::presentation::MonitorInfo;

pub(super) const A5: PageSize = PageSize {
    width: 21_600,
    height: 14_800,
};

/// A window: keeps the batches it receives; refuses them once `closed`.
#[derive(Default)]
pub(super) struct Window {
    batches: Mutex<Vec<LiveBatch>>,
    closed: AtomicBool,
}

impl BatchSink for Window {
    fn send(&self, batch: LiveBatch) -> Result<(), String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("the window is closed".into());
        }
        self.batches.lock().unwrap().push(batch);
        Ok(())
    }
}

impl Window {
    pub(super) fn events(&self) -> Vec<LiveEvent> {
        self.batches
            .lock()
            .unwrap()
            .iter()
            .flat_map(|batch| batch.events.clone())
            .collect()
    }

    pub(super) fn has(&self, wanted: impl Fn(&LiveEvent) -> bool) -> bool {
        self.events().iter().any(wanted)
    }
}

fn is_stroke_end(event: &LiveEvent) -> bool {
    matches!(event, LiveEvent::StrokeEnd { .. })
}

/// Points carried by strokeStart and points events.
fn points_of(events: &[LiveEvent]) -> Vec<LivePoint> {
    events
        .iter()
        .flat_map(|event| match event {
            LiveEvent::StrokeStart { stroke, .. } => stroke.points.clone(),
            LiveEvent::Points { points, .. } => points.clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// A text frame of the editor (two lines, Andika, 6 mm) on layer `layer`, shown at `t` ms of its
/// note, its origin at (`x`, `y`), its box measured as the format measures it (so that it reads
/// back from a file as it was written). Built from its `note.json` keys: the tests of the app do
/// not see the fonts' crate.
pub(crate) fn text_frame(id: &str, layer: u32, t: u32, x: f32, y: f32) -> PageObject {
    let mut object: PageObject = serde_json::from_value(json!({
        "kind": "text",
        "id": id,
        "layer": layer,
        "t": t,
        "x": x,
        "y": y,
        "text": "Exercice 1\nRéponds ici",
        "font": "andika",
        "size": 600,
    }))
    .unwrap();
    assert!(
        object.as_text().is_some(),
        "a text frame this version reads"
    );
    object.measure();
    assert!(object.width > 0.0 && object.height > 0.0);
    object
}

pub(super) fn config() -> HubConfig {
    HubConfig {
        flush_interval: Duration::from_millis(4),
        save_interval: Duration::from_millis(150),
    }
}

pub(super) fn fixed(button: LiveButton) -> ButtonSetting {
    Arc::new(move || button)
}

pub(super) fn options(library: &Library, button: ButtonSetting) -> StartOptions {
    StartOptions {
        library: library.clone(),
        french: true,
        size: A5,
        orientation: Orientation::Landscape,
        button,
    }
}

/// Starts a session that streams from an A5 tablet.
pub(super) fn start(hub: &LiveHub, options: StartOptions) -> HubSink {
    let Start::New { mut sink, snapshot } = hub.start(options).unwrap() else {
        panic!("a session is already running");
    };
    assert_eq!(snapshot.state, LiveSessionState::Waiting);
    sink.input(LiveInput::Started {
        width: A5.width,
        height: A5.height,
        orientation: Orientation::Landscape,
        kind: TabletKind::Slate,
    });
    sink
}

pub(super) fn pen(x: u16, y: u16, pressure: u16) -> LiveRecord {
    LiveRecord::Pen(PenPoint { x, y, pressure })
}

pub(super) fn send(sink: &mut HubSink, records: &[LiveRecord]) {
    sink.input(LiveInput::Records {
        records: records.to_vec(),
        received: SystemTime::now(),
    });
}

/// `n` samples with pressure, then the pen lifted (hovering), in notifications of 3 records.
pub(super) fn stroke(sink: &mut HubSink, x: u16, n: u16) {
    let mut records: Vec<LiveRecord> = (0..n)
        .map(|i| pen(x + i * 10, 1000 + i * 5, 800 + i))
        .collect();
    records.push(pen(x + n * 10, 1000, 0));
    for chunk in records.chunks(3) {
        send(sink, chunk);
    }
}

pub(super) fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(super) fn notes_in(library: &Library) -> Vec<PathBuf> {
    library.list().notes.into_iter().map(|e| e.path).collect()
}

pub(super) fn stroke_count(library: &Library, path: &Path) -> Option<usize> {
    library
        .read(path)
        .ok()
        .map(|loaded| loaded.file.note.strokes.len())
}

#[test]
fn every_window_gets_the_same_batches_and_a_closed_one_is_dropped() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let main = Arc::new(Window::default());
    let projector = Arc::new(Window::default());
    let closed = Arc::new(Window::default());
    closed.closed.store(true, Ordering::SeqCst);
    let first = hub.subscribe("main", main.clone());
    assert_eq!(first.state, LiveSessionState::Idle);
    assert_eq!(first.page_count, 1);
    hub.subscribe("presentation", projector.clone());
    hub.subscribe("other", closed.clone());

    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 20);
    wait_until("the end of the stroke in both windows", || {
        main.has(is_stroke_end) && projector.has(is_stroke_end)
    });
    wait_until("the closed window to be dropped", || {
        hub.subscriber_count() == 2
    });

    let (a, b) = (main.events(), projector.events());
    let common = a.len().min(b.len());
    assert_eq!(a[..common], b[..common]);
    // The first batch starts with the snapshot the subscription returned.
    assert!(
        matches!(&a[0], LiveEvent::Snapshot { snapshot } if snapshot.state == LiveSessionState::Idle)
    );
    // Every point once, in order, sent after it was received.
    let points = points_of(&a);
    assert_eq!(points.len(), 20);
    assert!(points.windows(2).all(|w| w[0].t + 5 <= w[1].t));
    let batches = main.batches.lock().unwrap();
    for batch in batches.iter() {
        for point in points_of(&batch.events) {
            assert!(batch.sent_at >= point.recv);
        }
    }
    // A window subscribing again replaces its subscription.
    drop(batches);
    hub.subscribe("main", Arc::new(Window::default()));
    assert_eq!(hub.subscriber_count(), 2);
    hub.stop().unwrap();
}

/// `LiveSnapshot.tablet` (M18): `null` until the service says which tablet streams, then that
/// tablet, kept while it reconnects; a new session starts again from `null`. With the blackboard,
/// `boardPosition` follows its run (`Started`, then `Reoriented`, Q19).
#[test]
fn the_snapshot_names_the_tablet_the_session_writes_with() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let Start::New { mut sink, snapshot } = hub
        .start(options(&library, fixed(LiveButton::NewPage)))
        .unwrap()
    else {
        panic!("a session is already running");
    };
    assert_eq!(snapshot.tablet, None);
    sink.input(LiveInput::Started {
        width: 20_500,
        height: 27_200,
        orientation: Orientation::Landscape,
        kind: TabletKind::Blackboard,
    });
    assert_eq!(hub.snapshot().tablet, Some(TabletKind::Blackboard));
    // The blackboard's position, from the quarter turns of its run (Q19): upright here.
    assert_eq!(
        hub.snapshot().board_position,
        Some(ardoise_core::settings::BoardPosition::ButtonsBottom)
    );
    // Its switch: the run held with its buttons on the left from now.
    sink.input(LiveInput::Reoriented {
        width: 20_500,
        height: 27_200,
        orientation: Orientation::PortraitLeft,
    });
    assert_eq!(
        hub.snapshot().board_position,
        Some(ardoise_core::settings::BoardPosition::ButtonsLeft)
    );
    sink.input(LiveInput::State(LiveState::Reconnecting));
    let reconnecting = hub.snapshot();
    assert_eq!(reconnecting.state, LiveSessionState::Reconnecting);
    assert_eq!(reconnecting.tablet, Some(TabletKind::Blackboard));
    let wire = serde_json::to_value(&reconnecting).unwrap();
    assert_eq!(wire["tablet"], "blackboard");
    assert_eq!(wire["boardPosition"], "buttonsLeft");
    assert_eq!(
        reconnecting.page.page.width, 27_200,
        "the page turned with it"
    );
    hub.stop().unwrap();
    let Start::New { snapshot, .. } = hub
        .start(options(&library, fixed(LiveButton::NewPage)))
        .unwrap()
    else {
        panic!("the session was stopped");
    };
    assert_eq!(snapshot.tablet, None);
    hub.stop().unwrap();
}

#[test]
fn a_portrait_session_has_portrait_pages_and_switching_turns_the_page_in_progress() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let portrait = PageSize {
        width: A5.height,
        height: A5.width,
    };
    let Start::New { mut sink, snapshot } = hub
        .start(StartOptions {
            orientation: Orientation::PortraitLeft,
            ..options(&library, fixed(LiveButton::NewPage))
        })
        .unwrap()
    else {
        panic!("a session is already running");
    };
    assert_eq!(snapshot.orientation, Orientation::PortraitLeft);
    assert_eq!(snapshot.page.page, portrait);
    sink.input(LiveInput::Started {
        width: A5.width,
        height: A5.height,
        orientation: Orientation::PortraitLeft,
        kind: TabletKind::Slate,
    });
    // The service hands over points that are already page coordinates.
    stroke(&mut sink, 3000, 20);
    wait_until("the note of page 1", || notes_in(&library).len() == 1);
    let path = notes_in(&library).remove(0);
    let note = library.read(&path).unwrap().file.note;
    assert_eq!(note.page, portrait);
    let first = note.strokes[0].points[0];
    assert_eq!((first.x, first.y), (3000.0, 1000.0));

    // The other portrait position: a half turn, page size unchanged, ink turned with it.
    sink.input(LiveInput::Reoriented {
        width: A5.width,
        height: A5.height,
        orientation: Orientation::PortraitRight,
    });
    wait_until("the page rewritten turned", || {
        library
            .read(&path)
            .is_ok_and(|loaded| loaded.file.note.strokes[0].points[0].x != 3000.0)
    });
    let turned = library.read(&path).unwrap().file.note;
    assert_eq!(turned.page, portrait);
    let first = turned.strokes[0].points[0];
    assert_eq!((first.x, first.y), (14_800.0 - 3000.0, 21_600.0 - 1000.0));
    assert_eq!(turned.strokes[0].points.len(), 20);
    // Every window got a snapshot with the new position and the ink.
    assert!(window.has(|e| matches!(
        e,
        LiveEvent::Snapshot { snapshot } if snapshot.orientation == Orientation::PortraitRight
            && snapshot.page.strokes.len() == 1
    )));

    // A quarter turn more: the page becomes landscape, its ink turned a quarter.
    sink.input(LiveInput::Reoriented {
        width: A5.width,
        height: A5.height,
        orientation: Orientation::Landscape,
    });
    wait_until("the page rewritten as landscape", || {
        library
            .read(&path)
            .is_ok_and(|loaded| loaded.file.note.page == A5)
    });
    let landscape = library.read(&path).unwrap().file.note;
    // PortraitRight -> Landscape is one quarter turn clockwise: (x, y) on the 14 800 x 21 600
    // page becomes (21 600 - y, x).
    let first = landscape.strokes[0].points[0];
    assert_eq!((first.x, first.y), (21_600.0 - 20_600.0, 11_800.0));
    hub.stop().unwrap();
}

#[test]
fn batches_go_through_tauri_channels_as_the_interface_reads_them() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let received = Arc::new(Mutex::new(Vec::<String>::new()));
    let channel = {
        let received = received.clone();
        Channel::<LiveBatch>::new(move |body| {
            if let InvokeResponseBody::Json(json) = body {
                received.lock().unwrap().push(json);
            }
            Ok(())
        })
    };
    hub.subscribe("main", Arc::new(channel));
    let gone = Channel::<LiveBatch>::new(|_| Err(tauri::Error::WebviewNotFound));
    hub.subscribe("presentation", Arc::new(gone));
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 4);
    wait_until("the stroke's end", || {
        received
            .lock()
            .unwrap()
            .iter()
            .any(|json| json.contains(r#""type":"strokeEnd""#))
    });
    wait_until("the closed window to be dropped", || {
        hub.subscriber_count() == 1
    });
    let batches: Vec<Value> = received
        .lock()
        .unwrap()
        .iter()
        .map(|json| serde_json::from_str(json).unwrap())
        .collect();
    for batch in &batches {
        assert_eq!(keys(batch), ["events", "sentAt"]);
        assert!(batch["sentAt"].as_f64().unwrap() > 1.7e12);
    }
    assert_eq!(batches[0]["events"][0]["type"], "snapshot");
    hub.stop().unwrap();
}

#[test]
fn a_window_opened_mid_stroke_gets_the_stroke_so_far() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    send(
        &mut sink,
        &[pen(100, 100, 500), pen(110, 100, 500), pen(120, 100, 500)],
    );
    let late = Arc::new(Window::default());
    let snapshot = hub.subscribe("presentation", late.clone());
    assert!(
        snapshot.page.strokes.is_empty(),
        "the stroke is in progress"
    );
    send(&mut sink, &[pen(130, 100, 500), pen(140, 100, 0)]);
    wait_until("the stroke's end", || late.has(is_stroke_end));
    let events = late.events();
    assert!(matches!(events[0], LiveEvent::Snapshot { .. }));
    assert!(matches!(events[1], LiveEvent::StrokeStart { .. }));
    let xs: Vec<f32> = points_of(&events).iter().map(|p| p.x).collect();
    assert_eq!(xs, [100.0, 110.0, 120.0, 130.0]);
    hub.stop().unwrap();
}

#[test]
fn pages_become_notes_written_atomically_and_read_back() {
    let (dir, library) = library();
    let hub = LiveHub::new(config());
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));

    // Hovering writes nothing; the note appears when the first stroke ends.
    send(&mut sink, &[pen(10, 10, 0), pen(20, 20, 0)]);
    std::thread::sleep(Duration::from_millis(30));
    assert!(notes_in(&library).is_empty());
    stroke(&mut sink, 3000, 30);
    wait_until("the note of page 1", || notes_in(&library).len() == 1);
    let path = notes_in(&library).remove(0);
    assert_eq!(path.parent(), Some(dir.path()), "in the library root");
    let loaded = library.read(&path).unwrap();
    let note = &loaded.file.note;
    assert_eq!(note.origin, Origin::Live);
    assert_eq!(note.title, "");
    assert_eq!(note.page, A5);
    assert_eq!(note.layers[0].name, "Calque 1");
    assert_eq!(note.background.paper, Paper::White);
    assert_eq!(note.strokes.len(), 1);
    let points = &note.strokes[0].points;
    assert_eq!(points.len(), 30);
    assert_eq!(points[0].t, 0);
    // Stored in 1/65535 (format/strokes.rs).
    assert!((points[0].pressure - 800.0 / 2047.0).abs() < 1e-4);
    assert!(loaded.file.thumbnail.is_some(), "the library grid shows it");
    let first_path = path_text(&path);
    wait_until("the saved event", || {
        window.has(|e| {
            *e == LiveEvent::Saved {
                paths: vec![first_path.clone()],
            }
        })
    });

    // More strokes: the same file is rewritten within the save interval.
    stroke(&mut sink, 6000, 10);
    wait_until("page 1 rewritten", || {
        stroke_count(&library, &path) == Some(2)
    });
    assert_eq!(notes_in(&library), std::slice::from_ref(&path));

    // Page 2 on the blackboard: a second note.
    hub.command(LiveCommandKind::NextPage).unwrap();
    let mut view = hub.snapshot().view;
    view.board = true;
    hub.set_view(view).unwrap();
    stroke(&mut sink, 9000, 5);
    stroke(&mut sink, 9500, 5);
    wait_until("the note of page 2", || notes_in(&library).len() == 2);

    // Stop: everything written, the paths in page order.
    let saved = hub.stop().unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0], first_path);
    assert_eq!(hub.snapshot().saved, saved);
    assert_eq!(hub.snapshot().state, LiveSessionState::Idle);
    let second = library.read(Path::new(&saved[1])).unwrap().file.note;
    assert_eq!(second.strokes.len(), 2);
    assert_eq!(second.background.paper, Paper::Slate);
    assert_eq!(
        (second.strokes[0].tool, second.strokes[0].color),
        (Tool::Chalk, Rgba::WHITE)
    );
    assert_ne!(second.id, note.id);
    // The atomic writes leave nothing behind.
    let mut names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "_ardoise")
        .collect();
    names.sort();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        names.iter().all(|name| name.ends_with(".ardoise")),
        "{names:?}"
    );

    // The tablet's input after the stop is ignored; stopping again changes nothing.
    stroke(&mut sink, 3000, 5);
    assert_eq!(hub.stop().unwrap(), saved);
    assert_eq!(stroke_count(&library, Path::new(&saved[1])), Some(2));
}

#[test]
fn a_note_moved_meanwhile_is_followed_and_one_changed_elsewhere_is_kept() {
    let (dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    let created = notes_in(&library).remove(0);

    // Moved to a binder from the library grid: the next writes follow it.
    let moved = library.move_to(&created, Path::new("Classe")).unwrap();
    stroke(&mut sink, 4000, 5);
    wait_until("the moved note rewritten", || {
        stroke_count(&library, &moved) == Some(2)
    });
    assert_eq!(notes_in(&library), std::slice::from_ref(&moved));

    // Its ink changed elsewhere (edited on another PC): left alone, the page goes on in a new note.
    let mut loaded = library.read(&moved).unwrap();
    let extra = loaded.file.note.strokes[0].clone();
    loaded.file.note.strokes.push(extra);
    library
        .save(&loaded.path, &loaded.file, &loaded.stamp)
        .unwrap();
    stroke(&mut sink, 5000, 5);
    wait_until("a new note", || notes_in(&library).len() == 2);
    let kept = library.read(&moved).unwrap().file.note;
    assert_eq!(kept.strokes.len(), 3);
    let saved = hub.stop().unwrap();
    assert_eq!(saved.len(), 1);
    let new = library.read(Path::new(&saved[0])).unwrap().file.note;
    assert_eq!(Path::new(&saved[0]).parent(), Some(dir.path()));
    assert_eq!(new.strokes.len(), 3);
    assert_ne!(new.id, kept.id);
}

#[test]
fn a_note_retitled_or_tagged_meanwhile_keeps_receiving_the_pages() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    let created = notes_in(&library).remove(0);
    let id = library.read(&created).unwrap().file.note.id;

    // Retitled and tagged from the library (the file is renamed and rewritten) during the lesson.
    let renamed = library.retitle(&created, "Cours", None).unwrap().path;
    library
        .set_tags(&renamed, &["4e".to_string()], None)
        .unwrap();
    stroke(&mut sink, 4000, 5);
    wait_until("the renamed note rewritten", || {
        stroke_count(&library, &renamed) == Some(2)
    });
    // The same note: no duplicate, the outside title and tags kept, the page's id unchanged.
    assert_eq!(notes_in(&library), std::slice::from_ref(&renamed));
    let note = library.read(&renamed).unwrap().file.note;
    assert_eq!(
        (note.title.as_str(), note.tags.clone()),
        ("Cours", vec!["4e".to_string()])
    );
    assert_eq!(note.id, id);

    // Tagged again without a rename: the conflict is merged too, and the first changes survive
    // the writes that follow.
    library
        .set_tags(&renamed, &["4e".to_string(), "optique".to_string()], None)
        .unwrap();
    stroke(&mut sink, 5000, 5);
    wait_until("the third stroke", || {
        stroke_count(&library, &renamed) == Some(3)
    });
    stroke(&mut sink, 6000, 5);
    wait_until("the fourth stroke", || {
        stroke_count(&library, &renamed) == Some(4)
    });
    assert_eq!(notes_in(&library), std::slice::from_ref(&renamed));
    let note = library.read(&renamed).unwrap().file.note;
    assert_eq!(note.title, "Cours");
    assert_eq!(note.tags, ["4e", "optique"]);
    assert_eq!(hub.stop().unwrap(), [path_text(&renamed)]);
}

#[test]
fn commands_need_a_session_and_stop_can_be_repeated() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    assert!(matches!(
        hub.command(LiveCommandKind::NextPage),
        Err(LiveError::NotRunning)
    ));
    assert!(matches!(
        hub.set_style(LiveStyle::chalk()),
        Err(LiveError::NotRunning)
    ));
    assert!(matches!(
        hub.set_view(LiveViewState::whole(A5)),
        Err(LiveError::NotRunning)
    ));
    assert!(hub.stop().unwrap().is_empty());

    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    let Start::Running(running) = hub
        .start(options(&library, fixed(LiveButton::NewPage)))
        .unwrap()
    else {
        panic!("a second session started");
    };
    assert_eq!(running.state, LiveSessionState::Live);
    assert!(
        hub.stop().unwrap().is_empty(),
        "nothing drawn, nothing written"
    );
    // Stopped, the session stays shown and its pages can still be turned.
    hub.command(LiveCommandKind::NewPage).unwrap();
    assert_eq!(hub.snapshot().page_count, 2);
    // A new session replaces it; the old one's input is ignored.
    let mut new = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    assert_eq!(hub.snapshot().page_count, 1);
    stroke(&mut sink, 3000, 5);
    assert!(hub.snapshot().page.strokes.is_empty());
    stroke(&mut new, 3000, 5);
    assert_eq!(hub.snapshot().page.strokes.len(), 1);
    assert_eq!(hub.stop().unwrap().len(), 1);
    assert!(notes_in(&library).len() == 1);
}

#[test]
fn a_stopped_session_no_longer_changes_its_notes() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewLayer)));
    stroke(&mut sink, 3000, 5);
    let saved = hub.stop().unwrap();
    assert_eq!(saved.len(), 1);
    let path = Path::new(&saved[0]);
    let written = std::fs::read(path).unwrap();

    // Clearing, a new layer (also through the button) and the blackboard would rewrite it.
    for kind in [
        LiveCommandKind::ClearPage,
        LiveCommandKind::NewLayer,
        LiveCommandKind::Button,
    ] {
        assert!(
            matches!(hub.command(kind), Err(LiveError::Stopped)),
            "{kind:?}"
        );
    }
    let mut view = hub.snapshot().view;
    view.board = true;
    assert!(matches!(hub.set_view(view), Err(LiveError::Stopped)));
    // Paging through, moving the view and the style are still allowed.
    let mut view = hub.snapshot().view;
    view.zoom = 2.0;
    view.laser = true;
    hub.set_view(view).unwrap();
    hub.set_style(LiveStyle::chalk()).unwrap();
    hub.command(LiveCommandKind::NextPage).unwrap();
    hub.command(LiveCommandKind::PreviousPage).unwrap();
    let snapshot = hub.snapshot();
    assert_eq!((snapshot.page_count, snapshot.page_index), (2, 0));
    assert_eq!(snapshot.page.strokes.len(), 1);
    assert_eq!(snapshot.page.layers.len(), 1);
    assert_eq!(snapshot.page.background.paper, Paper::White);
    assert_eq!(hub.stop().unwrap(), saved);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        std::fs::read(path).unwrap(),
        written,
        "the note is unchanged"
    );

    // The button set to a new page only pages.
    let hub = LiveHub::new(config());
    start(&hub, options(&library, fixed(LiveButton::NewPage)));
    hub.stop().unwrap();
    hub.command(LiveCommandKind::Button).unwrap();
    assert_eq!(hub.snapshot().page_count, 2);
}

/// The page of a new session is that of the tablet it waits for, held as that tablet is: the one
/// connected, else the blackboard when it is the only one known, else the Slate (the choice of the
/// live window, `onBoard` in `LiveView.svelte`).
#[test]
fn a_session_starts_with_the_page_of_the_tablet_it_waits_for() {
    use ardoise_core::note::A4_LANDSCAPE;
    use ardoise_core::settings::BoardPosition;
    use ardoise_device::pages::{BLACKBOARD_PAGE, board_page, oriented_size};
    use ardoise_device::service::{
        DeviceDetails, KnownTablet, RegisteredTablet, TabletOptions, TabletStatus,
    };

    let known = |kind: TabletKind, size: PageSize| KnownTablet {
        kind,
        name: String::new(),
        address: String::new(),
        added: String::new(),
        width: size.width,
        height: size.height,
        model: String::new(),
    };
    let device = |kind: TabletKind, size: PageSize| DeviceDetails {
        kind,
        name: String::new(),
        firmware: String::new(),
        battery_percent: 80,
        charging: false,
        width: size.width,
        height: size.height,
        stored_pages: 0,
        model: String::new(),
        read_at: 0,
        memory: None,
    };
    let slate = known(TabletKind::Slate, A5);
    let board = known(TabletKind::Blackboard, BLACKBOARD_PAGE);
    let way = Orientation::PortraitRight;
    for position in BoardPosition::ALL {
        let status = |known: &[&KnownTablet], last: Option<DeviceDetails>, active| TabletStatus {
            known: known.iter().map(|&tablet| tablet.clone()).collect(),
            device: last,
            active,
            ..TabletStatus::initial(
                false,
                TabletOptions {
                    board_position: position,
                    ..TabletOptions::default()
                },
            )
        };
        let page = |status: &TabletStatus| {
            let (size, orientation) = super::first_page(status, way);
            (oriented_size(size, orientation), orientation)
        };
        let on_board = (
            board_page(position),
            Orientation::from_quarter_turns(position.quarter_turns()),
        );
        let on_slate = (oriented_size(A5, way), way);
        let board_details = || Some(device(TabletKind::Blackboard, BLACKBOARD_PAGE));
        let slate_details = || Some(device(TabletKind::Slate, A5));

        // The blackboard alone: switched off so far, seen earlier, connected.
        assert_eq!(page(&status(&[&board], None, None)), on_board);
        assert_eq!(page(&status(&[&board], board_details(), None)), on_board);
        let connected = status(&[&board], board_details(), Some(TabletKind::Blackboard));
        assert_eq!(page(&connected), on_board);
        // The Slate alone.
        assert_eq!(page(&status(&[&slate], None, None)), on_slate);
        assert_eq!(page(&status(&[&slate], slate_details(), None)), on_slate);
        // Both: the one connected, else the Slate, whichever was there last.
        let both = [&slate, &board];
        let connected = status(&both, board_details(), Some(TabletKind::Blackboard));
        assert_eq!(page(&connected), on_board);
        let connected = status(&both, slate_details(), Some(TabletKind::Slate));
        assert_eq!(page(&connected), on_slate);
        assert_eq!(page(&status(&both, None, None)), on_slate);
        assert_eq!(page(&status(&both, board_details(), None)), on_slate);
        // The blackboard being connected, its details not read yet; the Slate's are the last.
        let connecting = status(&both, slate_details(), Some(TabletKind::Blackboard));
        assert_eq!(page(&connecting), on_board);
        // A Slate registered this very moment, not among the tablets known yet.
        let registered = TabletStatus {
            registered: Some(RegisteredTablet {
                name: String::new(),
                address: String::new(),
                width: A5.width,
                height: A5.height,
                registered: String::new(),
            }),
            ..status(&[&board], None, None)
        };
        assert_eq!(page(&registered), on_slate);
        // None known: the page of an A4 Slate.
        assert_eq!(
            page(&status(&[], None, None)),
            (oriented_size(A4_LANDSCAPE, way), way)
        );
    }
}

/// The chalk of a page that was already there when the blackboard was turned on, on another page:
/// its note is on slate, or the chalk would be white on white everywhere but in live mode.
#[test]
fn chalk_on_a_page_from_before_the_blackboard_is_saved_on_slate() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    hub.command(LiveCommandKind::NewPage).unwrap();
    let view = LiveViewState {
        board: true,
        ..hub.snapshot().view
    };
    hub.set_view(view).unwrap();
    hub.command(LiveCommandKind::PreviousPage).unwrap();
    stroke(&mut sink, 3000, 5);
    let saved = hub.stop().unwrap();
    assert_eq!(saved.len(), 1);
    let note = library.read(Path::new(&saved[0])).unwrap().file.note;
    assert_eq!(note.strokes[0].tool, LiveStyle::chalk().tool);
    assert_eq!(note.background.paper, Paper::Slate);
}

/// The library folder renamed, moved or on a drive that went away while live mode runs: no save
/// makes an empty folder in its place. The page is not saved, and says so; it goes on in its own
/// note once the folder is back, or to the backup folder when the app closes before.
#[test]
fn a_library_folder_that_went_away_is_not_made_again_by_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Notes");
    let away = dir.path().join("Notes 2026");
    std::fs::create_dir(&root).unwrap();
    ardoise_core::library::init(&root).unwrap();
    let library = Library::open(&root).unwrap();
    let hub = LiveHub::new(config());
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    let note = notes_in(&library)[0].clone();
    let rename = |from: &Path, to: &Path| {
        let _held = hub.hold_saves();
        std::fs::rename(from, to).unwrap();
    };

    rename(&root, &away);
    stroke(&mut sink, 4000, 5);
    wait_until("the failure", || !save_failures(&window).is_empty());
    std::thread::sleep(config().save_interval * 4);
    assert!(!root.exists(), "no folder in its place");
    assert_eq!(save_failures(&window), [0]);

    rename(&away, &root);
    wait_until("the page in its own note", || {
        stroke_count(&library, &note) == Some(2)
    });
    assert_eq!(notes_in(&library), [note]);

    // A page without a note yet, and the app closed while the folder is away.
    rename(&root, &away);
    hub.command(LiveCommandKind::NewPage).unwrap();
    stroke(&mut sink, 5000, 5);
    let backup = dir.path().join("live-backup");
    let unsaved = super::close_session(&hub, &backup, &|| {});
    assert!(!root.exists(), "no folder in its place");
    assert_eq!(unsaved.len(), 1);
    let copy = unsaved[0].1.as_ref().unwrap();
    let copy = ardoise_core::format::read_note(copy).unwrap().note;
    assert_eq!(copy.strokes.len(), 1);
}

/// Makes the folder of the library at `root` unusable (a file takes its place), or usable again.
///
/// The saver of `hub` is held meanwhile: Windows does not rename a folder in which a file is open,
/// and a pass between the two steps of either way would fail for another reason than the one a
/// test sets up.
pub(super) fn break_folder(hub: &LiveHub, root: &Path, broken: bool) {
    let _held = hub.hold_saves();
    let away = root.with_extension("away");
    if broken {
        std::fs::rename(root, &away).unwrap();
        std::fs::write(root, b"not a folder").unwrap();
    } else {
        std::fs::remove_file(root).unwrap();
        std::fs::rename(&away, root).unwrap();
    }
}

pub(super) fn save_failures(window: &Window) -> Vec<usize> {
    window
        .events()
        .iter()
        .filter_map(|e| match e {
            LiveEvent::SaveFailed { page_index, .. } => Some(*page_index),
            _ => None,
        })
        .collect()
}

#[test]
fn a_page_that_cannot_be_written_is_shown_and_backed_up_when_the_app_closes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Notes");
    std::fs::create_dir(&root).unwrap();
    ardoise_core::library::init(&root).unwrap();
    let library = Library::open(&root).unwrap();
    let hub = LiveHub::new(config());
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));

    // The library cannot be written: the windows are told once, however often it is retried.
    break_folder(&hub, &root, true);
    stroke(&mut sink, 3000, 5);
    wait_until("the failure", || !save_failures(&window).is_empty());
    std::thread::sleep(config().save_interval * 4);
    assert_eq!(save_failures(&window), [0]);
    let message = window
        .events()
        .iter()
        .find_map(|e| match e {
            LiveEvent::SaveFailed { message, .. } => Some(message.clone()),
            _ => None,
        })
        .unwrap();
    assert!(!message.is_empty());
    // A window opened meanwhile learns it too.
    let late = Arc::new(Window::default());
    hub.subscribe("presentation", late.clone());
    wait_until("the failure in the late window", || {
        save_failures(&late) == [0]
    });

    // It can be written again: `saved` follows, the failure is over.
    break_folder(&hub, &root, false);
    wait_until("the note", || notes_in(&library).len() == 1);
    wait_until("the saved event", || {
        window.has(|e| matches!(e, LiveEvent::Saved { paths } if paths.len() == 1))
    });

    // It fails again: told again (once); a page written meanwhile does not hide it.
    break_folder(&hub, &root, true);
    stroke(&mut sink, 4000, 5);
    wait_until("the second failure", || save_failures(&window) == [0, 0]);
    std::thread::sleep(config().save_interval * 3);
    assert_eq!(save_failures(&window), [0, 0]);

    // The app closes: the page goes to the backup folder, complete, and the path is logged.
    let backup = dir.path().join("live-backup");
    let unsaved = super::close_session(&hub, &backup, &|| {});
    assert_eq!(unsaved.len(), 1);
    let (page, copy) = &unsaved[0];
    let path = copy.as_ref().unwrap();
    assert_eq!(*page, 0);
    assert_eq!(path.parent(), Some(backup.as_path()));
    let copy = ardoise_core::format::read_note(path).unwrap().note;
    assert_eq!(copy.strokes.len(), 2);
    assert_eq!(copy.origin, Origin::Live);
    assert_ne!(copy.id, hub.snapshot().page.id, "a copy, with its own id");
    let log = std::fs::read_to_string(backup.join("live-backup.log")).unwrap();
    assert!(log.contains(&path.display().to_string()), "{log}");
    assert_eq!(
        std::fs::read_dir(&backup).unwrap().count(),
        2,
        "the copy and the log: the atomic write leaves nothing behind"
    );

    // Nothing left to save: nothing backed up.
    break_folder(&hub, &root, false);
    assert_eq!(hub.stop().unwrap().len(), 1);
    assert!(super::close_session(&hub, &backup, &|| {}).is_empty());
    assert!(super::backup_dir().ends_with(Path::new("Ardoise").join("live-backup")));
}

/// Background work reads whether live mode runs without the hub's lock: the flag follows every
/// way a session starts and ends, failures included.
#[test]
fn the_activity_follows_every_start_and_end_of_live_mode() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Notes");
    std::fs::create_dir(&root).unwrap();
    ardoise_core::library::init(&root).unwrap();
    let library = Library::open(&root).unwrap();
    let hub = LiveHub::new(config());
    let activity = hub.activity();
    assert!(!activity.busy(), "not before the first start");

    // Started, streaming, then the tablet's service leaves live mode by itself (tablet gone).
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    assert!(activity.live() && activity.busy());
    sink.input(LiveInput::State(LiveState::Reconnecting));
    assert!(activity.live(), "still live while reconnecting");
    sink.input(LiveInput::State(LiveState::Stopped));
    assert!(!activity.live());
    assert!(!hub.page_position().unwrap().running);

    // Started again and stopped by the user.
    start(&hub, options(&library, fixed(LiveButton::NewPage)));
    assert!(activity.live());
    hub.stop().unwrap();
    assert!(!activity.live());

    // The service could not start the session.
    let Start::New { sink, .. } = hub
        .start(options(&library, fixed(LiveButton::NewPage)))
        .unwrap()
    else {
        panic!("already running");
    };
    assert!(activity.live());
    hub.abort_start(sink.session());
    assert!(!activity.live());

    // Stopped while the pages cannot be written: live mode has ended all the same.
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    break_folder(&hub, &root, true);
    let _ = hub.stop();
    assert!(!activity.live());
    break_folder(&hub, &root, false);

    // The app closes while live mode runs.
    start(&hub, options(&library, fixed(LiveButton::NewPage)));
    let backup = tempfile::tempdir().unwrap();
    super::close_session(&hub, backup.path(), &|| {});
    assert!(!activity.live());

    // The presentation window has its own part; the session's view of it does not count.
    hub.set_presentation(Some(MonitorInfo::new(
        "HDMI", 1920, 0, 1920, 1080, 1.0, false, None,
    )));
    assert!(!activity.busy());
    let window = activity.presentation_opened();
    assert!(activity.busy() && !activity.live());
    activity.presentation_closed(window);
    assert!(!activity.busy());
}

#[test]
fn the_tablet_button_does_what_the_settings_say() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let setting = Arc::new(AtomicU8::new(0));
    let button: ButtonSetting = {
        let setting = setting.clone();
        Arc::new(move || {
            if setting.load(Ordering::SeqCst) == 1 {
                LiveButton::NewLayer
            } else {
                LiveButton::NewPage
            }
        })
    };
    let mut sink = start(&hub, options(&library, button));
    sink.input(LiveInput::Button);
    assert_eq!(hub.snapshot().page_count, 2);
    // Changed during live mode: read at every press.
    setting.store(1, Ordering::SeqCst);
    sink.input(LiveInput::Button);
    let snapshot = hub.snapshot();
    assert_eq!((snapshot.page_count, snapshot.layer), (2, 1));
    hub.command(LiveCommandKind::Button).unwrap();
    assert_eq!(hub.snapshot().layer, 2);
    assert_eq!(hub.snapshot().page.layers[2].name, "Calque 3");
    hub.stop().unwrap();
}

/// The Xiaomi blackboard's erase button (SPEC §4.2): what is written next goes to a new page,
/// whatever the button's setting; a page with no ink stays, so erasing twice, or before the first
/// stroke, makes no blank page.
#[test]
fn erasing_the_tablets_screen_goes_to_a_new_page_once_the_page_has_ink() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    // The button set to a new layer: an erased screen does not follow that setting.
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewLayer)));
    sink.input(LiveInput::ScreenErased);
    assert_eq!(hub.snapshot().page_count, 1, "nothing written yet");

    stroke(&mut sink, 3000, 5);
    sink.input(LiveInput::ScreenErased);
    let snapshot = hub.snapshot();
    assert_eq!((snapshot.page_count, snapshot.page_index), (2, 1));
    assert_eq!(snapshot.page.layers.len(), 1, "a page, not a layer");
    assert!(snapshot.page.strokes.is_empty());
    sink.input(LiveInput::ScreenErased);
    assert_eq!(hub.snapshot().page_count, 2, "still blank: no third page");

    stroke(&mut sink, 4000, 5);
    assert_eq!(hub.snapshot().page.strokes.len(), 1);
    hub.command(LiveCommandKind::PreviousPage).unwrap();
    assert_eq!(
        hub.snapshot().page.strokes.len(),
        1,
        "the first page kept its ink"
    );
    // Erased while an earlier page is on screen: the writing goes on a new page at the end.
    sink.input(LiveInput::ScreenErased);
    let snapshot = hub.snapshot();
    assert_eq!((snapshot.page_count, snapshot.page_index), (3, 2));
    assert_eq!(hub.stop().unwrap().len(), 2, "the two pages with ink");
}

/// SPEC §4.2: the blackboard holds stored pages that must be imported first: the service ends the
/// run with `PagesFirst`, which reaches the windows as the `refused` event (`blackboardPagesFirst`)
/// and leaves the session idle; nothing is written, and the sink takes nothing more.
#[test]
fn a_run_ended_for_the_blackboards_pages_is_refused_with_its_code() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    sink.input(LiveInput::PagesFirst { pages: 2 });
    assert!(!sink.active());
    wait_until("the refusal", || {
        window
            .events()
            .iter()
            .any(|event| matches!(event, LiveEvent::Refused { .. }))
    });
    let refused: Vec<String> = window
        .events()
        .into_iter()
        .filter_map(|event| match event {
            LiveEvent::Refused { code, .. } => Some(code),
            _ => None,
        })
        .collect();
    assert_eq!(refused, ["blackboardPagesFirst"]);
    assert_eq!(hub.snapshot().state, LiveSessionState::Idle);
    stroke(&mut sink, 3000, 5);
    assert!(hub.snapshot().page.strokes.is_empty(), "nothing written");
    assert!(hub.stop().unwrap().is_empty());
}

#[test]
fn the_tablet_states_are_shown() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    assert_eq!(hub.snapshot().state, LiveSessionState::Live);
    assert_eq!(hub.snapshot().page.page, A5);
    send(&mut sink, &[pen(1, 1, 300)]);
    sink.input(LiveInput::State(LiveState::Reconnecting));
    assert_eq!(hub.snapshot().state, LiveSessionState::Reconnecting);
    assert_eq!(hub.snapshot().page.strokes.len(), 1, "the stroke ended");
    sink.input(LiveInput::State(LiveState::Live));
    sink.input(LiveInput::ProximityIn {
        received: SystemTime::now(),
    });
    assert_eq!(hub.snapshot().state, LiveSessionState::Live);
    sink.input(LiveInput::State(LiveState::Stopped));
    assert_eq!(hub.snapshot().state, LiveSessionState::Idle);
    wait_until("the page written", || notes_in(&library).len() == 1);
    hub.stop().unwrap();
}

#[test]
fn the_presentation_window_is_announced_to_every_window() {
    let hub = LiveHub::new(config());
    let main = Arc::new(Window::default());
    hub.subscribe("main", main.clone());
    hub.subscribe("presentation", Arc::new(Window::default()));
    let screen = MonitorInfo::new("HDMI", 1920, 0, 1920, 1080, 1.0, false, None);
    hub.set_presentation(Some(screen.clone()));
    assert_eq!(hub.snapshot().presentation, Some(screen.clone()));
    hub.presentation_closed("presentation");
    assert_eq!(hub.subscriber_count(), 1);
    assert_eq!(hub.snapshot().presentation, None);
    wait_until("both snapshots", || {
        let presentations: Vec<Option<MonitorInfo>> = main
            .events()
            .iter()
            .filter_map(|e| match e {
                LiveEvent::Snapshot { snapshot } => Some(snapshot.presentation.clone()),
                _ => None,
            })
            .collect();
        presentations == [None, Some(screen.clone()), None]
    });
}

/// A red mark of `n` points starting at `x`.
fn mark(x: f32, n: usize) -> LiveMark {
    LiveMark {
        tool: Tool::FeltTip,
        color: Rgba {
            r: 220,
            g: 38,
            b: 38,
            a: 255,
        },
        width: 140.0,
        points: (0..n)
            .map(|i| MarkPoint {
                x: x + i as f32 * 10.0,
                y: 500.0,
                p: 0.5,
            })
            .collect(),
    }
}

fn marks_of(events: &[LiveEvent]) -> Vec<Vec<LiveMark>> {
    events
        .iter()
        .filter_map(|event| match event {
            LiveEvent::Marks { marks } => Some(marks.clone()),
            _ => None,
        })
        .collect()
}

fn marks_session() -> LiveSession {
    let mut session = LiveSession::new(
        1,
        A5,
        LiveStyle::default(),
        LiveViewState::whole(A5),
        false,
        0,
    );
    let mut out = Vec::new();
    session.set_state(LiveSessionState::Waiting, &mut out);
    session.started(A5.width, A5.height, Orientation::Landscape, &mut out);
    session
}

#[test]
fn the_marks_of_a_page_are_kept_until_the_page_changes() {
    let mut session = marks_session();
    let mut out = Vec::new();
    assert_eq!(session.marks_event(), None);

    session.set_marks(0, vec![mark(100.0, 5)], &mut out);
    assert_eq!(marks_of(&out), [vec![mark(100.0, 5)]]);
    assert_eq!(
        session.marks_event(),
        Some(LiveEvent::Marks {
            marks: vec![mark(100.0, 5)]
        })
    );

    // The same list again says nothing; a list for another page is not the page's.
    out.clear();
    session.set_marks(0, vec![mark(100.0, 5)], &mut out);
    session.set_marks(3, vec![mark(7.0, 2)], &mut out);
    assert!(out.is_empty());
    assert!(session.marks_event().is_some());

    // A change of style does not touch them, nor does clearing the page (the presentation
    // window keeps its marks then too).
    session.set_style(LiveStyle::chalk(), &mut out);
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    assert!(marks_of(&out).is_empty());
    assert!(session.marks_event().is_some());

    // The page changes: the snapshot is followed by an empty list, and nothing is kept.
    out.clear();
    session.command(LiveCommandKind::NextPage, LiveButton::NewPage, 0, &mut out);
    assert!(matches!(out[0], LiveEvent::Snapshot { .. }));
    assert_eq!(marks_of(&out), [Vec::<LiveMark>::new()]);
    assert_eq!(session.marks_event(), None);

    // On the new page: again, then back to the first page.
    out.clear();
    session.set_marks(1, vec![mark(1.0, 3), mark(50.0, 4)], &mut out);
    session.command(
        LiveCommandKind::PreviousPage,
        LiveButton::NewPage,
        0,
        &mut out,
    );
    assert_eq!(
        marks_of(&out),
        [vec![mark(1.0, 3), mark(50.0, 4)], Vec::new()]
    );

    // The window clearing its marks (an empty list) is a change only when there are some.
    out.clear();
    session.set_marks(0, vec![mark(1.0, 1)], &mut out);
    session.set_marks(0, Vec::new(), &mut out);
    session.set_marks(0, Vec::new(), &mut out);
    assert_eq!(marks_of(&out), [vec![mark(1.0, 1)], Vec::new()]);
}

#[test]
fn closing_the_presentation_window_removes_its_marks() {
    let mut session = marks_session();
    let mut out = Vec::new();
    // Marks without a presentation window announced (the control window or a test sent them):
    // they stay.
    session.set_marks(0, vec![mark(1.0, 2)], &mut out);
    session.set_presentation(None, &mut out);
    assert!(session.marks_event().is_some());

    let screen = MonitorInfo::new("HDMI", 1920, 0, 1920, 1080, 1.0, false, None);
    session.set_presentation(Some(screen), &mut out);
    out.clear();
    session.set_presentation(None, &mut out);
    assert!(matches!(out[0], LiveEvent::Snapshot { .. }));
    assert_eq!(marks_of(&out), [Vec::<LiveMark>::new()]);
    assert_eq!(session.marks_event(), None);
}

#[test]
fn turning_the_page_over_removes_the_marks() {
    let mut session = marks_session();
    let mut out = Vec::new();
    session.set_marks(0, vec![mark(100.0, 5)], &mut out);
    out.clear();
    // The quick switch of the orientation keeps the page index but turns the page.
    session.reorient(A5.height, A5.width, Orientation::PortraitLeft, &mut out);
    assert!(matches!(out[0], LiveEvent::Snapshot { .. }));
    assert_eq!(marks_of(&out), [Vec::<LiveMark>::new()]);
}

#[test]
fn the_marks_are_bounded_and_cleaned() {
    let mut session = marks_session();
    let mut out = Vec::new();

    // Too many marks: the first ones stay.
    let many: Vec<LiveMark> = (0..MAX_MARKS + 50).map(|i| mark(i as f32, 2)).collect();
    session.set_marks(0, many, &mut out);
    let kept = &marks_of(&out)[0];
    assert_eq!(kept.len(), MAX_MARKS);
    assert_eq!(kept[MAX_MARKS - 1].points[0].x, (MAX_MARKS - 1) as f32);

    // Too many points in one mark, and in all of them.
    out.clear();
    session.set_marks(0, vec![mark(0.0, MAX_MARK_POINTS + 10)], &mut out);
    assert_eq!(marks_of(&out)[0][0].points.len(), MAX_MARK_POINTS);
    out.clear();
    let wide: Vec<LiveMark> = (0..10).map(|i| mark(i as f32, MAX_MARK_POINTS)).collect();
    session.set_marks(0, wide, &mut out);
    let total: usize = marks_of(&out)[0].iter().map(|m| m.points.len()).sum();
    assert_eq!(total, MAX_MARKS_POINTS);

    // Values a tool cannot draw.
    out.clear();
    let mut odd = mark(10.0, 3);
    odd.points[1].x = f32::NAN;
    odd.points[2] = MarkPoint {
        x: 1.0e9,
        y: -1.0e9,
        p: 7.0,
    };
    odd.points.push(MarkPoint {
        x: 20.0,
        y: 20.0,
        p: f32::NAN,
    });
    let mut infinite = mark(0.0, 3);
    infinite.width = f32::INFINITY;
    let mut thin = mark(0.0, 3);
    thin.width = 0.0;
    let mut huge = mark(5.0, 2);
    huge.width = 1.0e7;
    let empty = mark(0.0, 0);
    session.set_marks(0, vec![odd, infinite, thin, empty, huge], &mut out);
    let cleaned = &marks_of(&out)[0];
    assert_eq!(cleaned.len(), 2);
    // The point without coordinates is gone; the others are brought back within bounds.
    let points = &cleaned[0].points;
    assert_eq!(points.len(), 3);
    assert_eq!(
        points[1],
        MarkPoint {
            x: 2.0 * A5.width as f32,
            y: -(A5.height as f32),
            p: 1.0
        }
    );
    assert_eq!(points[2].p, 1.0);
    assert_eq!(cleaned[1].width, 5000.0);
}

#[test]
fn the_marks_json_is_what_the_viewer_draws() {
    let event = LiveEvent::Marks {
        marks: vec![mark(100.0, 2)],
    };
    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        json!({
            "type": "marks",
            "marks": [{
                "tool": "feltTip",
                "color": { "r": 220, "g": 38, "b": 38, "a": 255 },
                "width": 140.0,
                "points": [{ "x": 100.0, "y": 500.0, "p": 0.5 }, { "x": 110.0, "y": 500.0, "p": 0.5 }]
            }]
        })
    );
    // What the window sends is read as it is written.
    let read: Vec<LiveMark> = serde_json::from_value(json!([{
        "tool": "feltTip", "color": { "r": 220, "g": 38, "b": 38, "a": 255 }, "width": 140,
        "points": [{ "x": 100, "y": 500, "p": 0.5 }, { "x": 110, "y": 500, "p": 0.5 }]
    }]))
    .unwrap();
    assert_eq!(read, vec![mark(100.0, 2)]);
    let unknown = json!([{ "tool": "laser", "color": {}, "width": 1, "points": [] }]);
    assert!(serde_json::from_value::<Vec<LiveMark>>(unknown).is_err());
}

#[test]
fn the_marks_reach_the_windows_coalesced_and_late_ones_start_from_them() {
    let (_dir, library) = library();
    // A long flush interval: the changes made meanwhile wait in the queue and are merged.
    let hub = LiveHub::new(HubConfig {
        flush_interval: Duration::from_millis(400),
        ..config()
    });
    assert!(matches!(
        hub.set_marks(0, vec![mark(1.0, 1)]),
        Err(LiveError::NotRunning)
    ));
    let window = Arc::new(Window::default());
    hub.subscribe("presentation", window.clone());
    let _sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    wait_until("the first batch", || !window.events().is_empty());

    for n in 1..=30 {
        hub.set_marks(0, vec![mark(1.0, n)]).unwrap();
    }
    wait_until("the marks", || {
        marks_of(&window.events())
            .last()
            .map(|marks| marks[0].points.len())
            == Some(30)
    });
    let seen = marks_of(&window.events());
    assert!(seen.len() <= 3, "{} lists for 30 changes", seen.len());

    // A viewer arriving later (and the frozen image of a paused share) start from them.
    let late = Arc::new(Window::default());
    hub.subscribe("share:1", late.clone());
    wait_until("the late window's first batch", || {
        !late.events().is_empty()
    });
    let events = late.events();
    assert!(matches!(events[0], LiveEvent::Snapshot { .. }));
    assert_eq!(marks_of(&events), [vec![mark(1.0, 30)]]);
    assert_eq!(marks_of(&hub.current_events()), [vec![mark(1.0, 30)]]);

    // The page changes: both windows are told, and the image taken after that has no marks.
    hub.command(LiveCommandKind::NextPage).unwrap();
    wait_until("the empty lists", || {
        marks_of(&window.events()).last() == Some(&Vec::new())
            && marks_of(&late.events()).last() == Some(&Vec::new())
    });
    assert!(marks_of(&hub.current_events()).is_empty());
    // A list written for the page just left is refused.
    hub.set_marks(0, vec![mark(1.0, 4)]).unwrap();
    assert!(marks_of(&hub.current_events()).is_empty());

    // Marks stay allowed once the session is stopped (the presentation stays up); a new
    // session starts without them.
    hub.set_marks(1, vec![mark(2.0, 4)]).unwrap();
    hub.stop().unwrap();
    hub.set_marks(1, vec![mark(2.0, 5)]).unwrap();
    assert_eq!(marks_of(&hub.current_events()), [vec![mark(2.0, 5)]]);
    let _again = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    assert!(marks_of(&hub.current_events()).is_empty());
    wait_until("the empty list of the new session", || {
        marks_of(&late.events()).last() == Some(&Vec::new())
    });
}

pub(super) fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn the_json_has_the_shapes_of_live_ts() {
    let mut session = LiveSession::new(
        1,
        A5,
        LiveStyle::default(),
        LiveViewState::whole(A5),
        false,
        0,
    );
    let mut out = Vec::new();
    session.set_state(LiveSessionState::Waiting, &mut out);
    session.started(A5.width, A5.height, Orientation::Landscape, &mut out);
    session.records(&[pen(10, 20, 0), pen(30, 40, 2047)], 1.5e12, &mut out);
    session.records(
        &[pen(50, 60, 1024), pen(70, 80, 0)],
        1.5e12 + 10.0,
        &mut out,
    );
    let mut view = session.view();
    view.zoom = 2.0;
    session.set_view(view, &mut out);
    session.records(&[LiveRecord::ProximityOut], 1.5e12 + 20.0, &mut out);
    out.push(LiveEvent::Saved {
        paths: vec!["C:\\Notes\\2026-10-24.ardoise".into()],
    });
    out.push(LiveEvent::SaveFailed {
        page_index: 1,
        code: "libraryAccess".into(),
        message: "disk full".into(),
    });
    let json: Vec<Value> = out
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .collect();
    let types: Vec<&str> = json.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(
        types,
        [
            "snapshot",
            "snapshot",
            "hover",
            "hoverEnd",
            "strokeStart",
            "points",
            "strokeEnd",
            "hover",
            "view",
            "hoverEnd",
            "saved",
            "saveFailed"
        ]
    );

    let snapshot = &json[1]["snapshot"];
    assert_eq!(
        keys(snapshot),
        [
            "boardPosition",
            "boardPositions",
            "canRedo",
            "canTurnPage",
            "canUndo",
            "computerLayer",
            "hover",
            "imagePixels",
            "layer",
            "orientation",
            "page",
            "pageCount",
            "pageIndex",
            "pagePaper",
            "presentation",
            "revision",
            "saved",
            "state",
            "style",
            "tablet",
            "view"
        ]
    );
    assert_eq!(snapshot["state"], "live");
    // No tablet said yet (a session the service has not started): `null`, and so is the
    // blackboard's position; the four positions are open (Q19).
    assert_eq!(snapshot["tablet"], Value::Null);
    assert_eq!(snapshot["boardPosition"], Value::Null);
    assert_eq!(
        snapshot["boardPositions"],
        json!(["buttonsBottom", "buttonsTop", "buttonsRight", "buttonsLeft"])
    );
    assert_eq!(
        (snapshot["pageIndex"].clone(), snapshot["pageCount"].clone()),
        (json!(0), json!(1))
    );
    assert_eq!(snapshot["layer"], 0);
    assert_eq!(snapshot["computerLayer"], 0);
    assert_eq!(snapshot["canTurnPage"], true);
    assert_eq!(snapshot["hover"], Value::Null);
    assert_eq!(snapshot["presentation"], Value::Null);
    assert_eq!(snapshot["saved"], json!([]));
    assert_eq!(
        snapshot["style"],
        json!({ "tool": "ballpoint", "color": { "r": 0, "g": 0, "b": 0, "a": 255 }, "width": 60.0 })
    );
    assert_eq!(
        snapshot["view"],
        json!({ "zoom": 1.0, "x": 10800.0, "y": 7400.0, "board": false, "laser": false })
    );
    // The page is a `Note` (note.ts).
    let page = &snapshot["page"];
    assert_eq!(
        keys(page),
        [
            "background",
            "created",
            "id",
            "layers",
            "modified",
            "origin",
            "page",
            "strokes",
            "tags",
            "timing",
            "title"
        ]
    );
    assert_eq!(page["origin"], json!({ "kind": "live" }));
    assert_eq!(page["page"], json!({ "width": 21600, "height": 14800 }));
    assert_eq!(page["background"]["paper"], "white");

    assert_eq!(json[2], json!({ "type": "hover", "x": 10.0, "y": 20.0 }));
    assert_eq!(json[3], json!({ "type": "hoverEnd" }));
    let start = &json[4];
    assert_eq!(keys(start), ["pageIndex", "stroke", "type"]);
    assert_eq!(
        keys(&start["stroke"]),
        ["color", "layer", "points", "tool", "width"]
    );
    assert_eq!(
        start["stroke"]["points"][0],
        json!({ "x": 30.0, "y": 40.0, "p": 1.0, "t": 0, "recv": 1.5e12 })
    );
    assert_eq!(keys(&json[5]), ["pageIndex", "points", "type"]);
    assert_eq!(json[5]["points"][0]["t"], 5);
    assert_eq!(json[6], json!({ "type": "strokeEnd", "pageIndex": 0 }));
    assert_eq!(
        json[8],
        json!({ "type": "view", "view": { "zoom": 2.0, "x": 10800.0, "y": 7400.0, "board": false, "laser": false } })
    );
    assert_eq!(
        json[10],
        json!({ "type": "saved", "paths": ["C:\\Notes\\2026-10-24.ardoise"] })
    );
    assert_eq!(
        json[11],
        json!({ "type": "saveFailed", "pageIndex": 1, "code": "libraryAccess", "message": "disk full" })
    );
    let batch = serde_json::to_value(LiveBatch {
        events: vec![LiveEvent::HoverEnd],
        sent_at: 1.5e12 + 0.25,
    })
    .unwrap();
    assert_eq!(
        batch,
        json!({ "events": [{ "type": "hoverEnd" }], "sentAt": 1.5e12 + 0.25 })
    );
    for (state, text) in [
        (LiveSessionState::Idle, "idle"),
        (LiveSessionState::Waiting, "waiting"),
        (LiveSessionState::Live, "live"),
        (LiveSessionState::Reconnecting, "reconnecting"),
    ] {
        assert_eq!(serde_json::to_value(state).unwrap(), text);
    }
}

#[test]
fn the_interface_values_are_read() {
    let style: LiveStyle = serde_json::from_value(json!({
        "tool": "chalk", "color": { "r": 255, "g": 255, "b": 255, "a": 255 }, "width": 180
    }))
    .unwrap();
    assert_eq!(style, LiveStyle::chalk());
    let view: LiveViewState = serde_json::from_value(json!({
        "zoom": 2, "x": 100, "y": 200.5, "board": true, "laser": false
    }))
    .unwrap();
    assert_eq!(
        (view.zoom, view.x, view.y, view.board),
        (2.0, 100.0, 200.5, true)
    );
    for (text, kind) in [
        ("nextPage", LiveCommandKind::NextPage),
        ("previousPage", LiveCommandKind::PreviousPage),
        ("newPage", LiveCommandKind::NewPage),
        ("newLayer", LiveCommandKind::NewLayer),
        ("clearPage", LiveCommandKind::ClearPage),
        ("button", LiveCommandKind::Button),
    ] {
        let command: LiveCommand = serde_json::from_value(json!({ "kind": text })).unwrap();
        assert_eq!(command.kind, kind);
    }
    assert!(serde_json::from_value::<LiveCommand>(json!({ "kind": "undo" })).is_err());
}

/// Latency of the hub (SPEC §4.2: under 30 ms from a point's receipt to its display): 3 s of
/// simulated handwriting streamed in real time (a notification of up to 3 records every 15 ms,
/// stamped when it is "received"), measured as `sentAt − recv` for every point a window gets.
/// `cargo test -p ardoise hub_latency -- --nocapture` prints the figures.
#[test]
fn hub_latency() {
    let (_dir, library) = library();
    let hub = LiveHub::new(HubConfig::default());
    struct Latency(Mutex<Vec<f64>>);
    impl BatchSink for Latency {
        fn send(&self, batch: LiveBatch) -> Result<(), String> {
            let mut samples = self.0.lock().unwrap();
            for point in points_of(&batch.events) {
                samples.push(batch.sent_at - point.recv);
            }
            Ok(())
        }
    }
    let latency = Arc::new(Latency(Mutex::new(Vec::new())));
    hub.subscribe("main", latency.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));

    let script = ardoise_sim::drawings::live_script(3, A5.width, A5.height);
    let begin = Instant::now();
    let mut due = Duration::ZERO;
    let sample = Duration::from_millis(5);
    for segment in script.segments() {
        match segment {
            ardoise_sim::PenSegment::Near(points) => {
                let records: Vec<LiveRecord> = points
                    .iter()
                    .map(|p| LiveRecord::Pen(*p))
                    .chain([LiveRecord::ProximityOut])
                    .collect();
                for chunk in records.chunks(3) {
                    due += sample * u32::try_from(chunk.len()).unwrap();
                    std::thread::sleep((begin + due).saturating_duration_since(Instant::now()));
                    send(&mut sink, chunk);
                }
            }
            ardoise_sim::PenSegment::Away(pause) => due += *pause,
        }
    }
    std::thread::sleep(Duration::from_millis(50));
    let mut samples = latency.0.lock().unwrap().clone();
    hub.stop().unwrap();

    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    assert!(n > 200, "{n} points");
    let median = samples[n / 2];
    let p95 = samples[(n * 95 / 100).min(n - 1)];
    println!(
        "hub latency (sentAt - recv): {n} points, median {median:.3} ms, p95 {p95:.3} ms, max {:.3} ms",
        samples[n - 1]
    );
    assert!(samples[0] >= 0.0);
    assert!(median < 10.0, "median {median} ms");
    assert!(p95 < 30.0, "95th percentile {p95} ms");
}

// End to end on the Rust side: simulated tablet in real time → tablet service → hub → window.
/// Registers a simulated tablet, then streams `seconds` of handwriting in real time through the
/// tablet service into `hub` (live mode started and stopped as the app does). `while_live` runs
/// on the calling thread once the stream has started; the stream stops one second after its
/// end. Returns `sentAt − recv` of every point the window got, sorted (milliseconds).
pub(crate) fn stream_simulated_live(
    hub: &LiveHub,
    library: &Library,
    seconds: u32,
    while_live: impl FnOnce(),
) -> Vec<f64> {
    let start = || {
        hub.start(options(library, fixed(LiveButton::NewPage)))
            .unwrap()
    };
    stream_simulated_start(hub, library, seconds, while_live, start)
}

/// [`stream_simulated_live`], for the session `start` makes.
pub(super) fn stream_simulated_start(
    hub: &LiveHub,
    library: &Library,
    seconds: u32,
    while_live: impl FnOnce(),
    start: impl FnOnce() -> Start,
) -> Vec<f64> {
    use ardoise_device::service::{
        ConnectorFactory, PageStore, ServiceConfig, ServiceHooks, TabletOptions, TabletService,
    };
    use ardoise_device::transport::{Connector, TransportError};
    use ardoise_sim::SimTablet;
    use ardoise_sim::realtime::RealTimeConnector;

    struct Factory(SimTablet);
    impl ConnectorFactory for Factory {
        fn connector(&mut self) -> Result<Box<dyn Connector>, TransportError> {
            Ok(Box::new(RealTimeConnector::new(self.0.clone())))
        }
    }
    /// The person in front of the simulated tablet.
    struct Hands(SimTablet, u32);
    impl ServiceHooks for Hands {
        fn registration_started(&self) {
            self.0.hold_button();
        }
        fn waiting_for_button(&self) {
            self.0.press_button();
        }
        fn live_started(&self) {
            self.0
                .draw_live(ardoise_sim::drawings::live_script(self.1, 29_700, 21_600));
        }
    }

    let identity = tempfile::tempdir().unwrap();
    let tablet = SimTablet::slate_large();
    let status = Arc::new(Mutex::new(None));
    let on_status = {
        let status = status.clone();
        Box::new(move |s: &ardoise_device::service::TabletStatus| {
            *status.lock().unwrap() = Some(s.clone());
        })
    };
    let store_page: PageStore = Box::new(|_, _, _| Err("no page expected".into()));
    let service = TabletService::start(
        ServiceConfig {
            library: Some(library.root().to_path_buf()),
            identity_root: Some(identity.path().to_path_buf()),
            options: TabletOptions::default(),
            simulated: true,
            rescue_fallback: None,
        },
        Box::new(Factory(tablet.clone())),
        Arc::new(Hands(tablet.clone(), seconds)),
        on_status,
        store_page,
    );
    service.register();
    wait_until("the registration", || {
        status
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|s| s.registered.is_some())
    });

    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let Start::New { sink, .. } = start() else {
        panic!("already running");
    };
    service.start_live(Box::new(sink));
    let begin = Instant::now();
    while_live();
    std::thread::sleep(
        (begin + Duration::from_secs(u64::from(seconds) + 1))
            .saturating_duration_since(Instant::now()),
    );
    service.stop_live();
    hub.stop().unwrap();
    service.shutdown();
    hub.unsubscribe("main");

    let mut samples: Vec<f64> = window
        .batches
        .lock()
        .unwrap()
        .iter()
        .flat_map(|batch| {
            points_of(&batch.events)
                .into_iter()
                .map(move |point| batch.sent_at - point.recv)
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    samples
}

/// Median, 95th percentile and maximum of sorted `samples`.
pub(crate) fn figures(samples: &[f64]) -> (f64, f64, f64) {
    let n = samples.len();
    assert!(n > 0, "no samples");
    (
        samples[n / 2],
        samples[(n * 95 / 100).min(n - 1)],
        samples[n - 1],
    )
}

/// The whole Rust part of the latency: the simulator streams 10 s of handwriting in real time
/// through the tablet service (registration included) to the hub; prints the median and the
/// 95th percentile of `sentAt − recv`.
#[test]
fn simulator_service_hub_latency() {
    let (_dir, library) = library();
    let hub = LiveHub::new(HubConfig::default());
    let samples = stream_simulated_live(&hub, &library, 10, || {});
    let n = samples.len();
    assert!(n > 500, "{n} points");
    let (median, p95, _) = figures(&samples);
    println!(
        "simulator -> service -> hub latency (sentAt - recv): {n} points, median {median:.3} ms, p95 {p95:.3} ms",
    );
    assert!(median < 10.0);
}

// --- Narration recorded in live mode ------------------------------------------------------------

pub(super) fn note_narration(seconds: f64, start_ms: i64) -> Narration {
    Narration {
        clip: simulated_narration(Duration::from_secs_f64(seconds), 1),
        base: NarrationBase::Note,
        options: ReplayOptions::default(),
        start_ms,
    }
}

pub(super) fn audio_of(library: &Library, path: &Path) -> Option<Vec<u8>> {
    library.read(path).ok().and_then(|loaded| loaded.file.audio)
}

pub(super) fn change(at: Duration, page: usize) -> PageChange {
    PageChange { at, page }
}

#[test]
fn the_position_and_time_origins_of_the_pages_are_known() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    assert_eq!(hub.page_position(), None, "never started");
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    let first = hub.page_position().unwrap();
    assert!(first.running);
    assert_eq!(first.page, 0);
    // No stroke yet: no time origin.
    assert_eq!(hub.page_origins(first.session), Some(vec![None]));
    let before = now_ms();
    stroke(&mut sink, 3000, 5);
    let origin = hub.page_origins(first.session).unwrap()[0].unwrap();
    // The first sample of a notification is timed 5 ms per record before its receipt.
    assert!((before - 20..=now_ms()).contains(&origin), "{origin}");
    assert_eq!(origin, hub.snapshot().page.created);
    hub.command(LiveCommandKind::NextPage).unwrap();
    assert_eq!(
        hub.page_origins(first.session),
        Some(vec![Some(origin), None])
    );
    assert_eq!(hub.page_position().unwrap().page, 1);
    assert_eq!(hub.page_origins(first.session + 1), None);
    hub.stop().unwrap();
    let stopped = hub.page_position().unwrap();
    assert!(!stopped.running);
    assert_eq!(stopped.session, first.session);
}

#[test]
fn the_narration_of_a_page_is_written_with_it_and_kept_on_later_writes() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    let path = notes_in(&library).remove(0);
    assert_eq!(audio_of(&library, &path), None);

    // Ready-made bytes: what the hub writes, not what the encoder makes.
    let audio = b"OggS narration of page 1".to_vec();
    assert!(hub.set_page_audio(0, audio.clone()));
    wait_until("the audio member", || {
        audio_of(&library, &path).as_ref() == Some(&audio)
    });
    // Later writes of the page keep it.
    stroke(&mut sink, 4000, 5);
    wait_until("page 1 rewritten", || {
        stroke_count(&library, &path) == Some(2)
    });
    assert_eq!(audio_of(&library, &path), Some(audio.clone()));
    // A page without any stroke gets nothing.
    hub.command(LiveCommandKind::NextPage).unwrap();
    assert!(!hub.set_page_audio(1, b"x".to_vec()));
    let saved = hub.stop().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(audio_of(&library, &path), Some(audio.clone()));

    // A page that cannot be written keeps its narration in the backup copy.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Notes");
    std::fs::create_dir(&root).unwrap();
    ardoise_core::library::init(&root).unwrap();
    let broken = Library::open(&root).unwrap();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&broken, fixed(LiveButton::NewPage)));
    break_folder(&hub, &root, true);
    stroke(&mut sink, 3000, 5);
    assert!(hub.set_page_audio(0, audio.clone()));
    let copies = hub.back_up_unsaved(&dir.path().join("backup"));
    assert_eq!(copies.len(), 1);
    let copy = copies[0].1.as_ref().unwrap();
    assert_eq!(
        ardoise_core::format::read_note(copy).unwrap().audio,
        Some(audio.clone())
    );
    // Written once the library is back, with its narration.
    break_folder(&hub, &root, false);
    let saved = hub.stop().unwrap();
    assert_eq!(audio_of(&broken, Path::new(&saved[0])), Some(audio));
}

// --- With the media pipeline (Opus encoding, merging) ---

#[test]
fn live_narration_goes_to_its_pages_through_the_hub() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    let session = hub.page_position().unwrap().session;
    stroke(&mut sink, 3000, 5);
    hub.command(LiveCommandKind::NextPage).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    stroke(&mut sink, 3000, 5);
    hub.command(LiveCommandKind::NextPage).unwrap();
    let origins = hub.page_origins(session).unwrap();
    let (first, second) = (origins[0].unwrap(), origins[1].unwrap());

    // 3 s recorded from 1 s before page 1's first stroke: page 1, page 2, page 3 (no stroke).
    let clip = simulated_narration(Duration::from_secs(3), 1);
    let log = PageLog {
        changes: vec![
            change(Duration::ZERO, 0),
            change(Duration::from_secs(1), 1),
            change(Duration::from_secs(2), 2),
        ],
        anchor_ms: None,
    };
    let wall_start = (first - 1000) as f64;
    let given = give_to_hub(&hub, session, &log, wall_start, clip);
    assert!(given.problem.is_none());
    assert_eq!(given.pages, 2);
    let saved = hub.stop().unwrap();
    assert_eq!(saved.len(), 2);
    let narrations: Vec<Narration> = saved
        .iter()
        .map(|path| decode_narration(&audio_of(&library, Path::new(path)).unwrap()).unwrap())
        .collect();
    assert_eq!(narrations[0].base, NarrationBase::Note);
    assert_eq!(narrations[0].start_ms, -1000);
    assert_eq!(narrations[1].start_ms, first - second);
    for narration in &narrations {
        let ms = narration.duration().as_millis();
        assert!((990..=1010).contains(&ms), "{ms}");
    }

    // A second recording on page 1 is merged with the first one (also after the stop).
    assert!(
        hub.attach_narration(session, 0, note_narration(1.0, 5_000))
            .unwrap()
    );
    let saved = hub.stop().unwrap();
    let merged = decode_narration(&audio_of(&library, Path::new(&saved[0])).unwrap()).unwrap();
    assert_eq!(merged.start_ms, -1000);
    let ms = merged.duration().as_millis();
    assert!((6990..=7010).contains(&ms), "{ms}");
    // Another session took its place, or a page without any stroke: nothing attached.
    assert!(matches!(
        hub.attach_narration(session + 1, 0, note_narration(1.0, 0)),
        Err(LiveError::NarrationSessionGone)
    ));
    assert!(
        !hub.attach_narration(session, 2, note_narration(1.0, 0))
            .unwrap()
    );

    // The page keeps only the encoded narration, decoded again to merge: a page whose
    // narration cannot be read again keeps it as it is, and the new sound is kept apart.
    let damaged = b"OggS damaged".to_vec();
    assert!(hub.set_page_audio(1, damaged.clone()));
    assert!(matches!(
        hub.attach_narration(session, 1, note_narration(1.0, 0)),
        Err(LiveError::NarrationKeptApart { .. })
    ));
    let saved = hub.stop().unwrap();
    assert_eq!(audio_of(&library, Path::new(&saved[1])), Some(damaged));
}

/// A stroke begun on a new page, then dropped (Esc), gives the page its time origin: a narration has
/// a part for it (`split_live_recording`), which the hub takes. The page is then written for its
/// sound, a note without ink, rather than the sound lost without a word.
#[test]
fn a_narration_given_to_a_page_without_ink_is_written_with_it() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let _sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    let session = hub.page_position().unwrap().session;
    let begin = ComputerPenInput::Begin {
        stroke: 1,
        page_index: 0,
        style: LiveStyle::default(),
        samples: vec![computer_sample(100.0), computer_sample(200.0)],
        now: 0.0,
    };
    assert!(hub.computer_pen(begin).unwrap());
    assert!(
        hub.computer_pen(ComputerPenInput::Cancel { stroke: 1 })
            .unwrap()
    );
    let origin = hub.page_origins(session).unwrap()[0];
    assert!(origin.is_some(), "a stroke was begun on the page");
    let pieces = crate::narration::split_live_recording(
        simulated_narration(Duration::from_secs(1), 1),
        &[change(Duration::ZERO, 0)],
        origin.unwrap() as f64,
        &[origin],
    )
    .pieces;
    assert_eq!(pieces.len(), 1, "the page has its part of the recording");
    let (page, narration) = pieces.into_iter().next().unwrap();
    assert!(hub.attach_narration(session, page, narration).unwrap());
    let saved = hub.stop().unwrap();
    assert_eq!(saved.len(), 1, "the sound is not lost");
    let written = library.read(Path::new(&saved[0])).unwrap().file;
    assert!(written.note.strokes.is_empty());
    assert!(written.audio.is_some());
}

// --- What is said when live mode stops, and the end of the Windows session -----------------------

/// A hub that writes a page at its first stroke, then not again until it is told to.
fn patient_hub() -> LiveHub {
    LiveHub::new(HubConfig {
        flush_interval: Duration::from_millis(4),
        save_interval: Duration::from_secs(3600),
    })
}

#[test]
fn a_fork_at_the_last_write_is_in_what_live_stop_answers() {
    let (dir, library) = library();
    let mut file = NoteFile::new(sample_note("Fiche"));
    file.note.page = A5;
    let path = library.create(Path::new("Classe"), &file).unwrap().path;
    let hub = patient_hub();
    let Start::New { mut sink, .. } = hub
        .resume(options(&library, fixed(LiveButton::NewPage)), &path)
        .unwrap()
    else {
        panic!("already running");
    };
    sink.input(LiveInput::Started {
        width: A5.width,
        height: A5.height,
        orientation: Orientation::Landscape,
        kind: TabletKind::Slate,
    });
    let strokes = file.note.strokes.len();
    stroke(&mut sink, 3000, 5);
    wait_until("the first write", || {
        stroke_count(&library, &path) == Some(strokes + 1)
    });
    assert_eq!(hub.forked_sheets(), []);

    // Changed elsewhere; the next write, the very last, can only go beside it.
    let mut elsewhere = library.read(&path).unwrap();
    elsewhere.file.note.strokes.pop();
    library
        .save(&path, &elsewhere.file, &elsewhere.stamp)
        .unwrap();
    stroke(&mut sink, 4000, 5);
    let answer = super::stopped(&hub, None).unwrap();
    assert_eq!(answer.saved.len(), 1);
    let new_path = PathBuf::from(&answer.saved[0]);
    assert_eq!(
        new_path.parent(),
        Some(dir.path().join("Classe")).as_deref()
    );
    assert_eq!(
        answer.forks,
        [ForkedSheet {
            page_index: 0,
            reason: ForkReason::Changed,
            original: path_text(&path),
            path: answer.saved[0].clone(),
        }]
    );
    assert_eq!(answer.narration.as_ref().map(|e| e.code()), None);

    // As `live.ts` reads it.
    let json = serde_json::to_value(&answer).unwrap();
    assert_eq!(keys(&json), ["forks", "narration", "saved"]);
    assert_eq!(
        keys(&json["forks"][0]),
        ["original", "pageIndex", "path", "reason"]
    );
    assert_eq!(json["forks"][0]["reason"], "changed");
    assert_eq!(json["narration"], Value::Null);
    let told = super::stopped(
        &hub,
        Some(CommandError::new("narrationUnreadable", "a.ardoise")),
    )
    .unwrap();
    let json = serde_json::to_value(&told).unwrap();
    assert_eq!(
        json["narration"],
        serde_json::json!({ "code": "narrationUnreadable", "message": "a.ardoise" })
    );
}

/// A microphone that has received its whole clip.
struct FakeMicrophone(AudioClip);

impl Source for FakeMicrophone {
    fn device_name(&self) -> &str {
        "Fake microphone"
    }

    fn level(&self) -> Level {
        Level::default()
    }

    fn elapsed(&self) -> Duration {
        self.0.duration()
    }

    fn status(&self) -> CaptureStatus {
        CaptureStatus::Receiving
    }

    fn recorded(&self, from: usize, max: usize) -> Vec<i16> {
        let samples = self.0.samples.iter().skip(from).take(max);
        samples.copied().collect()
    }

    fn stop(self: Box<Self>) -> Result<AudioClip, MediaError> {
        Ok(self.0)
    }
}

/// The same, whose clock stays at one second until it stops.
struct FirstSecond(FakeMicrophone);

impl Source for FirstSecond {
    fn device_name(&self) -> &str {
        self.0.device_name()
    }

    fn level(&self) -> Level {
        self.0.level()
    }

    fn elapsed(&self) -> Duration {
        Duration::from_secs(1)
    }

    fn status(&self) -> CaptureStatus {
        self.0.status()
    }

    fn recorded(&self, from: usize, max: usize) -> Vec<i16> {
        self.0.recorded(from, max)
    }

    fn stop(self: Box<Self>) -> Result<AudioClip, MediaError> {
        Box::new(self.0).stop()
    }
}

/// A runtime recording `seconds` of sound for the session of `hub`, its copies in `backup`.
fn recording(hub: &LiveHub, seconds: u64, backup: &Path) -> NarrationRuntime {
    let runtime = NarrationRuntime::new(
        Box::new(move |_, _| {
            let clip = simulated_narration(Duration::from_secs(seconds), 1);
            Ok(Box::new(FakeMicrophone(clip)) as Box<dyn Source>)
        }),
        backup.to_path_buf(),
    );
    start_in(
        &runtime,
        None,
        NarrationTarget::Live,
        || Err(CommandError::new("noLibrary", "unused")),
        hub,
        Arc::new(|| None),
    )
    .unwrap();
    runtime
}

#[test]
fn the_end_of_the_windows_session_writes_the_last_ink_and_the_recording_under_way() {
    let (dir, library) = library();
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    let path = notes_in(&library).remove(0);
    // Not written yet, for an hour; one stroke is still in progress.
    stroke(&mut sink, 4000, 5);
    send(&mut sink, &[pen(5000, 1000, 500)]);
    assert_eq!(stroke_count(&library, &path), Some(1));

    let backup = dir.path().join("backup");
    let copies = dir.path().join("copies");
    let runtime = recording(&hub, 1, &copies);
    let told = AtomicUsize::new(0);
    super::close_at_session_end(&hub, Some(&runtime), &backup, &|| {}, || {
        told.fetch_add(1, Ordering::SeqCst);
    });

    let written = library.read(&path).unwrap().file;
    assert_eq!(written.note.strokes.len(), 3, "the last ink");
    let narration = decode_narration(written.audio.as_ref().unwrap()).unwrap();
    let ms = narration.duration().as_millis();
    assert!((990..=1010).contains(&ms), "{ms}");
    assert!(!hub.page_position().unwrap().running);
    assert_eq!(
        told.load(Ordering::SeqCst),
        2,
        "after the ink, and at the end"
    );
    assert!(!runtime.is_recording_live());
    // Everything is in the note: no copy stays, of the sound or of the page.
    let wavs = |dir: &Path| {
        std::fs::read_dir(dir).map_or(0, |entries| {
            entries
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "wav"))
                .count()
        })
    };
    assert_eq!(wavs(&copies), 0);
    assert_eq!(hub.back_up_unsaved(&backup).len(), 0);
    // Again, for nothing: no harm (Windows may tell two windows).
    super::close_at_session_end(&hub, Some(&runtime), &backup, &|| {}, || {});
    assert_eq!(library.read(&path).unwrap().file.note.strokes.len(), 3);

    // Without a recording, or without the narration's state: the ink all the same.
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 2);
    stroke(&mut sink, 4000, 5);
    super::close_at_session_end(&hub, None, &backup, &|| {}, || {});
    let saved = hub.overview().unwrap().notes[0].2.clone();
    assert_eq!(stroke_count(&library, &saved), Some(2));
}

#[test]
fn at_the_end_of_the_session_a_sound_that_cannot_join_its_page_has_a_note_of_its_own() {
    let (dir, library) = library();
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    assert!(hub.set_page_audio(0, b"OggS damaged".to_vec()));
    let (backup, copies) = (dir.path().join("backup"), dir.path().join("copies"));
    let runtime = recording(&hub, 1, &copies);
    super::close_at_session_end(&hub, Some(&runtime), &backup, &|| {}, || {});

    // The sound is in the library: its file is not needed.
    let sounds = notes_in(&library)
        .iter()
        .filter_map(|path| audio_of(&library, path))
        .filter(|audio| decode_narration(audio).is_ok())
        .count();
    assert_eq!(sounds, 1);
    assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 0);
    // The log next to the page copies says it, a windowed app having no console.
    let log = std::fs::read_to_string(backup.join("live-backup.log")).unwrap();
    assert!(log.contains("narrationUnreadable"), "{log}");
    assert!(!log.contains("the recording stays in"), "{log}");
}

/// A network or USB drive that stalls: the last ink is on this PC's own disk while it is waited for.
#[test]
fn a_library_that_stalls_never_holds_the_last_ink() {
    let (dir, library) = library();
    let backup = dir.path().join("backup");
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    let path = notes_in(&library).remove(0);
    stroke(&mut sink, 4000, 5);
    let (tell, safe) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let stalled = hub.hold_saves();
        let closing = scope.spawn(|| {
            let ink_safe = || tell.send(()).unwrap();
            super::close_at_session_end(&hub, None, &backup, &ink_safe, || {});
        });
        safe.recv_timeout(Duration::from_secs(60)).unwrap();
        let copies = files_in(&backup, "ardoise");
        assert_eq!(copies.len(), 1);
        let copy = ardoise_core::format::read_note(&copies[0]).unwrap();
        assert_eq!(copy.note.strokes.len(), 2);
        assert_eq!(stroke_count(&library, &path), Some(1), "the drive stalls");
        drop(stalled);
        closing.join().unwrap();
    });
    // The drive took the page in the end: its copy is one too many.
    assert_eq!(stroke_count(&library, &path), Some(2));
    assert_eq!(files_in(&backup, "ardoise"), Vec::<PathBuf>::new());
}

#[test]
fn closing_waits_for_the_ink_past_its_budget_and_not_for_the_sound() {
    let (moment, long) = (Duration::from_millis(20), Duration::from_secs(60));
    let begun = Instant::now();
    let (sound, waiting) = std::sync::mpsc::channel::<()>();
    let safe = Arc::new(AtomicBool::new(false));
    let ended = {
        let safe = safe.clone();
        super::close_within(moment, long, move |ink_safe| {
            std::thread::sleep(10 * moment);
            safe.store(true, Ordering::SeqCst);
            ink_safe();
            let _ = waiting.recv();
        })
    };
    assert!(!ended);
    assert!(safe.load(Ordering::SeqCst));
    drop(sound);
    // Not for ever, and not at all once the work is over or has failed.
    let (ink, waiting) = std::sync::mpsc::channel::<()>();
    assert!(!super::close_within(moment, moment, move |_| {
        let _ = waiting.recv();
    }));
    drop(ink);
    assert!(super::close_within(long, long, |ink_safe| ink_safe()));
    assert!(!super::close_within(long, long, |_| panic!("in a test")));
    assert!(begun.elapsed() < long);
}

/// The files of `dir` with the extension `extension`.
fn files_in(dir: &Path, extension: &str) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map_or(Vec::new(), |entries| {
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|x| x == extension))
            .collect()
    })
}

#[test]
fn at_the_end_of_the_session_a_page_the_library_refuses_keeps_its_sound_in_one_place_at_least() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Notes");
    std::fs::create_dir(&root).unwrap();
    ardoise_core::library::init(&root).unwrap();
    let library = Library::open(&root).unwrap();

    // The library refuses the page: one backup copy of it, the one written once the sound joined it
    // (the copy made before, with the ink alone, goes). The sound's own copy stays too.
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    break_folder(&hub, &root, true);
    let (backup, copies) = (dir.path().join("backup"), dir.path().join("copies"));
    let runtime = recording(&hub, 1, &copies);
    super::close_at_session_end(&hub, Some(&runtime), &backup, &|| {}, || {});
    let kept = files_in(&backup, "ardoise");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(
        ardoise_core::format::read_note(&kept[0])
            .unwrap()
            .audio
            .is_some()
    );
    assert_eq!(files_in(&copies, "wav").len(), 1);
    break_folder(&hub, &root, false);

    // Neither the library nor the backup folder takes it: the sound's copy is the only one left.
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    break_folder(&hub, &root, true);
    let blocked = dir.path().join("blocked");
    std::fs::write(&blocked, b"not a folder").unwrap();
    let copies = dir.path().join("copies-2");
    let runtime = recording(&hub, 1, &copies);
    super::close_at_session_end(&hub, Some(&runtime), &blocked, &|| {}, || {});
    assert_eq!(files_in(&copies, "wav").len(), 1, "the sound is kept");
    break_folder(&hub, &root, false);
}

// --- A recording until it is in its notes -------------------------------------------------------

/// A microphone whose stop waits for a word: its recording stays on its way to its pages meanwhile,
/// as one that takes minutes to encode.
struct SlowMicrophone {
    clip: AudioClip,
    go_on: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Source for SlowMicrophone {
    fn device_name(&self) -> &str {
        "Slow microphone"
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

    fn recorded(&self, _: usize, _: usize) -> Vec<i16> {
        Vec::new()
    }

    fn stop(self: Box<Self>) -> Result<AudioClip, MediaError> {
        let _ = self.go_on.lock().unwrap().recv();
        Ok(self.clip)
    }
}

/// A runtime recording `seconds` for the session of `hub`, whose stop ends once told (or once the
/// sender is dropped).
fn slow_recording(
    hub: &LiveHub,
    seconds: u64,
    backup: &Path,
) -> (NarrationRuntime, std::sync::mpsc::Sender<()>) {
    let (tell, go_on) = std::sync::mpsc::channel();
    let go_on = std::sync::Mutex::new(Some(go_on));
    let runtime = NarrationRuntime::new(
        Box::new(move |_, _| {
            Ok(Box::new(SlowMicrophone {
                clip: simulated_narration(Duration::from_secs(seconds), 1),
                go_on: std::sync::Mutex::new(go_on.lock().unwrap().take().unwrap()),
            }) as Box<dyn Source>)
        }),
        backup.to_path_buf(),
    );
    start_live_recording(&runtime, hub);
    (runtime, tell)
}

fn start_live_recording(runtime: &NarrationRuntime, hub: &LiveHub) {
    start_in(
        runtime,
        None,
        NarrationTarget::Live,
        || Err(CommandError::new("noLibrary", "unused")),
        hub,
        Arc::new(|| None),
    )
    .unwrap();
}

fn save_recording(
    runtime: &NarrationRuntime,
    hub: &LiveHub,
) -> crate::commands::CommandResult<Option<crate::narration::NarrationSaved>> {
    let request = crate::narration::StopRequest {
        save: true,
        ..Default::default()
    };
    crate::narration::stop_in(runtime, &request, hub)
}

#[test]
fn a_recording_stays_on_the_disk_until_the_pages_that_hold_it_are_written() {
    let (dir, library) = library();
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    let copies = dir.path().join("copies");
    let runtime = recording(&hub, 1, &copies);
    std::thread::scope(|scope| {
        let held = hub.hold_saves();
        let stopping = scope.spawn(|| save_recording(&runtime, &hub));
        // Encoded, joined to its page in memory: the file is there, whole, and nobody announces it.
        wait_until("the sound on its page", || runtime.waits_for_pages());
        assert!(runtime.status().saving);
        assert!(runtime.activity().busy());
        let wav = files_in(&copies, "wav").remove(0);
        assert_eq!(std::fs::metadata(&wav).unwrap().len(), 44 + 2 * 48_000);
        assert_eq!(crate::narration::kept_recordings_in(&runtime), []);
        drop(held);
        assert_eq!(stopping.join().unwrap().unwrap().unwrap().pages, 1);
    });
    assert!(!runtime.status().saving);
    assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 0);
    let path = notes_in(&library).remove(0);
    assert!(audio_of(&library, &path).is_some(), "written at once");
}

#[test]
fn a_page_that_cannot_be_written_keeps_the_file_of_its_sound() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Notes");
    std::fs::create_dir(&root).unwrap();
    ardoise_core::library::init(&root).unwrap();
    let library = Library::open(&root).unwrap();
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    break_folder(&hub, &root, true);
    let copies = dir.path().join("copies");
    let runtime = recording(&hub, 1, &copies);
    assert_eq!(save_recording(&runtime, &hub).unwrap().unwrap().pages, 1);
    assert!(runtime.waits_for_pages());
    assert_eq!(files_in(&copies, "wav").len(), 1);
    // The library is back: what `live_stop` does.
    break_folder(&hub, &root, false);
    super::stopped(&hub, None).unwrap();
    runtime.pages_written();
    assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 0);
}

#[test]
fn a_sound_kept_in_a_note_of_its_own_needs_its_file_no_more() {
    let (dir, library) = library();
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    assert!(hub.set_page_audio(0, b"OggS damaged".to_vec()));
    let copies = dir.path().join("copies");
    let runtime = recording(&hub, 1, &copies);
    let error = save_recording(&runtime, &hub).unwrap_err();
    assert_eq!(error.code(), "narrationUnreadable");
    assert_eq!(notes_in(&library).len(), 2);
    super::stopped(&hub, None).unwrap();
    runtime.pages_written();
    assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 0);
}

#[test]
fn closing_waits_for_a_recording_stopped_a_moment_ago() {
    let (dir, library) = library();
    let (backup, copies) = (dir.path().join("backup"), dir.path().join("copies"));
    // As the window closes or Windows ends the session, and as live mode stops or starts again.
    for closing in [true, false] {
        let hub = patient_hub();
        let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
        stroke(&mut sink, 3000, 5);
        wait_until("the note", || {
            hub.overview()
                .is_some_and(|overview| overview.notes.len() == 1)
        });
        let path = hub.overview().unwrap().notes[0].2.clone();
        stroke(&mut sink, 4000, 5);
        let (runtime, tell) = slow_recording(&hub, 1, &copies);
        std::thread::scope(|scope| {
            let stopping = scope.spawn(|| save_recording(&runtime, &hub));
            wait_until("the stop", || runtime.status().saving);
            let waiting = scope.spawn(|| {
                if closing {
                    super::close_at_session_end(&hub, Some(&runtime), &backup, &|| {}, || {});
                } else {
                    assert!(super::finish_live_narration(&runtime, &hub, &backup).is_none());
                }
            });
            if closing {
                // The ink does not wait for the sound.
                wait_until("the last ink", || stroke_count(&library, &path) == Some(2));
            }
            std::thread::sleep(Duration::from_millis(50));
            assert!(!waiting.is_finished());
            tell.send(()).unwrap();
            waiting.join().unwrap();
            assert_eq!(stopping.join().unwrap().unwrap().unwrap().pages, 1);
        });
        assert!(audio_of(&library, &path).is_some());
        assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 0);
    }
}

#[test]
fn a_recording_whose_session_is_gone_or_has_no_ink_stays_in_its_file() {
    let (dir, library) = library();
    let (backup, copies) = (dir.path().join("backup"), dir.path().join("copies"));
    let hub = patient_hub();
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    let runtime = recording(&hub, 1, &copies);
    hub.stop().unwrap();
    let _sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    let error = save_recording(&runtime, &hub).unwrap_err();
    assert_eq!(error.code(), "narrationSessionGone");
    let left = crate::narration::kept_recordings_in(&runtime);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].duration_ms, Some(1_000));

    // Nothing was written during the recording: no note can take it, and it is said.
    start_live_recording(&runtime, &hub);
    let error = super::finish_live_narration(&runtime, &hub, &backup).unwrap();
    assert_eq!(error.code(), "narrationNoPage");
    let left = crate::narration::kept_recordings_in(&runtime);
    assert_eq!(left.len(), 2);
    let message = serde_json::to_value(&error).unwrap()["message"].clone();
    let kept = left.iter().find(|left| message == *left.path);
    let kept = kept.expect("the message says where");
    let log = std::fs::read_to_string(backup.join("live-backup.log")).unwrap();
    assert!(log.contains(&kept.path), "{log}");
    // Asked for from the Sound panel, which has the page count: the same, without an error.
    start_live_recording(&runtime, &hub);
    let saved = save_recording(&runtime, &hub).unwrap().unwrap();
    assert_eq!(saved.pages, 0);
    assert!(Path::new(&saved.kept.unwrap()).is_file());
}

/// A session with ink on its first page, and a recording of it: one second there, then `seconds` over
/// a new page left blank. The disk has the room that `free_space` says.
fn long_talk(
    hub: &LiveHub,
    library: &Library,
    seconds: u64,
    copies: &Path,
    free_space: crate::narration::kept::FreeSpace,
) -> NarrationRuntime {
    let mut sink = start(hub, options(library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || !notes_in(library).is_empty());
    let runtime = NarrationRuntime::new(
        Box::new(move |_, _| {
            let clip = simulated_narration(Duration::from_secs(1 + seconds), 1);
            Ok(Box::new(FirstSecond(FakeMicrophone(clip))) as Box<dyn Source>)
        }),
        copies.to_path_buf(),
    )
    .on_a_disk_with(free_space);
    let session = hub.page_position().unwrap().session;
    let (page, looks) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let position = {
        let (page, looks) = (page.clone(), looks.clone());
        Arc::new(move || {
            looks.fetch_add(1, Ordering::SeqCst);
            Some(crate::live::PagePosition {
                session,
                page: page.load(Ordering::SeqCst),
                running: true,
            })
        })
    };
    start_in(
        &runtime,
        None,
        NarrationTarget::Live,
        || Err(CommandError::new("noLibrary", "unused")),
        hub,
        position,
    )
    .unwrap();
    hub.command(LiveCommandKind::NextPage).unwrap();
    page.store(1, Ordering::SeqCst);
    let before = looks.load(Ordering::SeqCst);
    wait_until("the new page seen", || {
        looks.load(Ordering::SeqCst) > before + 1
    });
    runtime
}

/// The notes have a part of the recording, so its file stays for the rest. A page opened for a moment
/// is not worth a file.
#[test]
fn a_recording_with_a_long_talk_over_a_page_without_ink_stays_in_its_file() {
    for (seconds, stays) in [(8, true), (3, false)] {
        let (dir, library) = library();
        let copies = dir.path().join("copies");
        let hub = patient_hub();
        let runtime = long_talk(&hub, &library, seconds, &copies, |_| None);
        let saved = save_recording(&runtime, &hub).unwrap().unwrap();
        assert_eq!(saved.pages, 1);
        assert_eq!(saved.left_out_ms, stays.then_some(seconds * 1000));
        assert_eq!(saved.kept_ms, None);
        let left = crate::narration::kept_recordings_in(&runtime);
        if stays {
            assert_eq!(saved.kept.as_ref(), Some(&left[0].path));
            assert_eq!(left[0].duration_ms, Some((1 + seconds) * 1000), "all of it");
            // Told as well when live mode stops the recording itself.
            let error = super::narration_failure(Ok(saved)).unwrap();
            assert_eq!(error.code(), "narrationPartlyKept");
        } else {
            assert_eq!(saved.kept, None);
            assert_eq!(left, []);
        }
        super::stopped(&hub, None).unwrap();
        runtime.pages_written();
        // The page with ink has its sound either way.
        let written = audio_of(&library, &notes_in(&library)[0]).unwrap();
        let ms = decode_narration(&written).unwrap().duration().as_millis();
        assert!((900..=1100).contains(&ms), "{ms}");
        assert_eq!(files_in(&copies, "wav").len(), usize::from(stays));
    }
}

/// Too little room while the recording runs; at its end, for its first ten seconds only.
fn room_for_ten_seconds(copies: &Path) -> Option<u64> {
    let started = files_in(copies, "wav")
        .iter()
        .any(|wav| std::fs::metadata(wav).is_ok_and(|wav| wav.len() > 44));
    Some(if started {
        0
    } else {
        crate::narration::kept::FREE_SPACE_FLOOR - 1
    })
}

#[test]
fn a_recording_the_disk_did_not_take_whole_is_never_said_to_be_kept_whole() {
    let gone = |hub: &LiveHub, library: &Library| {
        hub.stop().unwrap();
        start(hub, options(library, fixed(LiveButton::NewPage)))
    };
    // Its beginning only.
    let (dir, library) = library();
    let copies = dir.path().join("copies");
    let hub = patient_hub();
    let runtime = long_talk(&hub, &library, 24, &copies, room_for_ten_seconds);
    let saved = save_recording(&runtime, &hub).unwrap().unwrap();
    assert_eq!((saved.pages, saved.left_out_ms), (1, Some(24_000)));
    assert_eq!(saved.kept_ms, Some(10_000));
    let left = crate::narration::kept_recordings_in(&runtime);
    assert_eq!(saved.kept.as_ref(), Some(&left[0].path));
    assert_eq!(left[0].duration_ms, Some(10_000));
    let error = super::narration_failure(Ok(saved)).unwrap();
    assert_eq!(error.code(), "narrationKeptInPart");
    std::fs::remove_dir_all(&copies).unwrap();
    hub.stop().unwrap();

    let runtime = long_talk(&hub, &library, 24, &copies, room_for_ten_seconds);
    let _sink = gone(&hub, &library);
    let error = save_recording(&runtime, &hub).unwrap_err();
    assert_eq!(error.code(), "narrationKeptInPart");
    hub.stop().unwrap();

    // Nothing of it.
    let runtime = long_talk(&hub, &library, 24, &copies, |_| Some(0));
    let saved = save_recording(&runtime, &hub).unwrap().unwrap();
    assert_eq!((saved.kept.as_ref(), saved.kept_ms), (None, None));
    assert_eq!(saved.left_out_ms, Some(24_000));
    let error = super::narration_failure(Ok(saved)).unwrap();
    assert_eq!(error.code(), "narrationNotKept");
    hub.stop().unwrap();

    let runtime = long_talk(&hub, &library, 24, &copies, |_| Some(0));
    let _sink = gone(&hub, &library);
    let error = save_recording(&runtime, &hub).unwrap_err();
    assert_eq!(error.code(), "narrationNotKept");
}

#[test]
fn a_new_session_says_what_became_of_the_sound_of_the_one_before() {
    let (_dir, library) = library();
    let hub = patient_hub();
    let Start::New { snapshot, .. } = hub
        .start(options(&library, fixed(LiveButton::NewPage)))
        .unwrap()
    else {
        panic!("already running");
    };
    let state = serde_json::to_value(&snapshot).unwrap();
    let started = super::LiveStarted {
        snapshot,
        previous_narration: Some(CommandError::new("narrationNoPage", "a.wav")),
    };
    let mut json = serde_json::to_value(&started).unwrap();
    let previous = json.as_object_mut().unwrap().remove("previousNarration");
    assert_eq!(
        previous.unwrap(),
        serde_json::json!({ "code": "narrationNoPage", "message": "a.wav" })
    );
    // The snapshot itself, as before.
    assert_eq!(json, state);
}

// --- How often a page is written -----------------------------------------------------------------

#[test]
fn a_slow_write_waits_longer_within_a_bound() {
    let five = Duration::from_secs(5);
    let wait = |ms| save_wait(five, Some(Duration::from_millis(ms)));
    assert_eq!(save_wait(five, None), five);
    assert_eq!(wait(1), five);
    assert_eq!(wait(500), five, "a tenth of the interval: as before");
    assert_eq!(wait(1_000), Duration::from_secs(10));
    assert_eq!(wait(2_500), Duration::from_secs(25));
    assert_eq!(wait(3_000), Duration::from_secs(30));
    assert_eq!(
        wait(60_000),
        Duration::from_secs(30),
        "the most a crash loses"
    );
}

#[test]
fn a_page_whose_write_was_slow_is_written_later_and_at_once_when_it_is_left() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 3000, 5);
    wait_until("the note", || notes_in(&library).len() == 1);
    let path = notes_in(&library).remove(0);
    hub.change_at_once(|session, _| {
        let page = session.page_mut(0).unwrap();
        assert!(page.last_write.is_some(), "the hub measures its writes");
        page.last_write = Some(Duration::from_secs(60));
    });

    // Six intervals, not one.
    let begun = Instant::now();
    stroke(&mut sink, 4000, 5);
    std::thread::sleep(config().save_interval * 2);
    if begun.elapsed() < config().save_interval * 4 {
        assert_eq!(stroke_count(&library, &path), Some(1));
    }
    wait_until("the slow page written", || {
        stroke_count(&library, &path) == Some(2)
    });

    // Leaving it does not wait.
    hub.change_at_once(|session, _| {
        session.page_mut(0).unwrap().last_write = Some(Duration::from_secs(60));
    });
    stroke(&mut sink, 5000, 5);
    let begun = Instant::now();
    hub.command(LiveCommandKind::NextPage).unwrap();
    wait_until("the page left written", || {
        stroke_count(&library, &path) == Some(3)
    });
    assert!(begun.elapsed() < config().save_interval * 6);
    hub.stop().unwrap();
}

// --- The computer's pen (M14) ------------------------------------------------------------------

/// A sample of the computer's pen at (`x`, 100), taken when the call leaves.
fn computer_sample(x: f64) -> ComputerSample {
    ComputerSample {
        x,
        y: 100.0,
        p: 0.5,
        ms: 0.0,
    }
}

fn computer_points(stroke: u32, xs: &[f64]) -> ComputerPenInput {
    ComputerPenInput::Points {
        stroke,
        samples: xs.iter().map(|&x| computer_sample(x)).collect(),
        now: 0.0,
    }
}

/// A tablet event's pen and points.
fn pen_points(event: &LiveEvent) -> Option<(LivePen, Option<u32>, Vec<f32>)> {
    match event {
        LiveEvent::StrokeStart {
            stroke, pen, id, ..
        } => Some((*pen, *id, stroke.points.iter().map(|p| p.x).collect())),
        LiveEvent::Points {
            points, pen, id, ..
        } => Some((*pen, *id, points.iter().map(|p| p.x).collect())),
        _ => None,
    }
}

#[test]
fn the_queue_never_merges_the_points_of_two_pens() {
    let point = |x: f32| LivePoint {
        x,
        y: 0.0,
        p: 1.0,
        t: 0,
        recv: 0.0,
    };
    let start = |pen: LivePen, id: Option<u32>, x: f32| LiveEvent::StrokeStart {
        page_index: 0,
        stroke: LiveStroke {
            tool: Tool::Ballpoint,
            color: Rgba::BLACK,
            width: 60.0,
            layer: 0,
            points: vec![point(x)],
        },
        pen,
        id,
        hidden: false,
    };
    let points = |pen: LivePen, id: Option<u32>, x: f32, hidden: bool| LiveEvent::Points {
        page_index: 0,
        points: vec![point(x)],
        pen,
        id,
        hidden,
    };
    let (tablet, computer) = (LivePen::Tablet, LivePen::Computer);
    let mut queue = Vec::new();
    for event in [
        start(tablet, None, 1.0),
        points(tablet, None, 2.0, false),
        start(computer, Some(1), 10.0),
        points(computer, Some(1), 11.0, false),
        points(tablet, None, 3.0, false),
        points(tablet, None, 4.0, false),
        points(computer, Some(1), 12.0, false),
        points(computer, Some(2), 20.0, false),
        points(computer, Some(2), 21.0, true),
        LiveEvent::History {
            page_index: 0,
            can_undo: true,
            can_redo: false,
        },
        LiveEvent::History {
            page_index: 0,
            can_undo: false,
            can_redo: false,
        },
        LiveEvent::StrokeCancel {
            page_index: 0,
            pen: computer,
            id: Some(2),
            hidden: false,
        },
        LiveEvent::StrokeCancel {
            page_index: 0,
            pen: computer,
            id: Some(2),
            hidden: false,
        },
    ] {
        super::hub::enqueue(&mut queue, event);
    }
    let merged: Vec<_> = queue.iter().filter_map(pen_points).collect();
    assert_eq!(
        merged,
        [
            (tablet, None, vec![1.0, 2.0]),
            (computer, Some(1), vec![10.0, 11.0]),
            (tablet, None, vec![3.0, 4.0]),
            (computer, Some(1), vec![12.0]),
            (computer, Some(2), vec![20.0]),
            (computer, Some(2), vec![21.0]),
        ]
    );
    assert_eq!(queue.len(), 10, "history and cancels are never merged");
}

#[test]
fn a_window_gets_both_strokes_in_order_and_a_late_one_both_strokes_so_far() {
    let (_dir, library) = library();
    let hub = LiveHub::new(HubConfig {
        // Everything falls in a few batches: what the queue merges is what is checked.
        flush_interval: Duration::from_millis(40),
        save_interval: Duration::from_secs(60),
    });
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    send(&mut sink, &[pen(5000, 100, 800), pen(5010, 100, 800)]);
    let begin = ComputerPenInput::Begin {
        stroke: 1,
        page_index: 0,
        style: LiveStyle::default(),
        samples: vec![computer_sample(100.0)],
        now: 0.0,
    };
    assert!(hub.computer_pen(begin).unwrap());
    send(&mut sink, &[pen(5020, 100, 800)]);
    assert!(
        hub.computer_pen(computer_points(1, &[110.0, 120.0]))
            .unwrap()
    );
    send(&mut sink, &[pen(5030, 100, 800)]);

    // A window opened now starts from both strokes so far.
    let late = Arc::new(Window::default());
    hub.subscribe("presentation", late.clone());
    assert!(hub.computer_pen(computer_points(1, &[130.0])).unwrap());
    send(&mut sink, &[pen(5040, 100, 0)]);
    let end = ComputerPenInput::End {
        stroke: 1,
        samples: Vec::new(),
        now: 0.0,
    };
    assert!(hub.computer_pen(end).unwrap());
    wait_until("both ends in both windows", || {
        [&window, &late].iter().all(|w| {
            w.events()
                .iter()
                .filter(|e| matches!(e, LiveEvent::StrokeEnd { .. }))
                .count()
                == 2
        })
    });
    let xs = |events: &[LiveEvent], wanted: LivePen| -> Vec<f32> {
        events
            .iter()
            .filter_map(pen_points)
            .filter(|(pen, ..)| *pen == wanted)
            .flat_map(|(_, _, xs)| xs)
            .collect()
    };
    for w in [&window, &late] {
        let events = w.events();
        assert_eq!(
            xs(&events, LivePen::Tablet),
            [5000.0, 5010.0, 5020.0, 5030.0]
        );
        assert_eq!(xs(&events, LivePen::Computer), [100.0, 110.0, 120.0, 130.0]);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, LiveEvent::History { .. }))
        );
    }
    let events = late.events();
    assert!(matches!(events[0], LiveEvent::Snapshot { .. }));
    assert!(matches!(
        events[1],
        LiveEvent::StrokeStart {
            pen: LivePen::Tablet,
            ..
        }
    ));
    assert!(matches!(
        events[2],
        LiveEvent::StrokeStart {
            pen: LivePen::Computer,
            id: Some(1),
            ..
        }
    ));
    // The tablet's stroke ended first: it is first in the page.
    let strokes = hub.snapshot().page.strokes;
    assert_eq!(strokes.len(), 2);
    assert_eq!(strokes[0].points[0].x, 5000.0);
    hub.stop().unwrap();
}

/// What a window gets, for the latency of each pen: `sentAt − recv` of every point.
#[derive(Default)]
struct PenLatency {
    tablet: Mutex<Vec<f64>>,
    computer: Mutex<Vec<f64>>,
}

impl BatchSink for PenLatency {
    fn send(&self, batch: LiveBatch) -> Result<(), String> {
        for event in &batch.events {
            let (pen, points) = match event {
                LiveEvent::StrokeStart { stroke, pen, .. } => (*pen, &stroke.points),
                LiveEvent::Points { points, pen, .. } => (*pen, points),
                _ => continue,
            };
            let samples = match pen {
                LivePen::Tablet => &self.tablet,
                LivePen::Computer => &self.computer,
            };
            let mut samples = samples.lock().unwrap();
            samples.extend(points.iter().map(|point| batch.sent_at - point.recv));
        }
        Ok(())
    }
}

/// Median and 99th percentile of `samples` (sorted here).
fn median_p99(samples: &mut [f64]) -> (f64, f64) {
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    assert!(n > 0, "no samples");
    (samples[n / 2], samples[(n * 99 / 100).min(n - 1)])
}

/// The tablet bound to under p99 = [`NEVER_SLOWED_P99_MS`] while the computer writes
/// (docs/design/tablet-live-classroom.md, "The tablet is never slowed"): 3 s of simulated
/// handwriting streamed in real time on one thread while another sends the computer's strokes,
/// a call every 4 ms of 8 samples each (strokes of 1.5 s, 0.3 s apart). `cargo test -p ardoise
/// never_slowed -- --nocapture` prints the figures.
#[test]
fn the_tablet_is_never_slowed_by_the_computer_s_pen() {
    let (_dir, library) = library();
    let hub = Arc::new(LiveHub::new(HubConfig::default()));
    let latency = Arc::new(PenLatency::default());
    hub.subscribe("main", latency.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));

    let done = Arc::new(AtomicBool::new(false));
    let computer = {
        let (hub, done) = (hub.clone(), done.clone());
        std::thread::spawn(move || {
            let clock = Instant::now();
            let ms = || clock.elapsed().as_secs_f64() * 1000.0;
            let mut calls = 0u32;
            let mut stroke = 0u32;
            while !done.load(Ordering::SeqCst) {
                stroke += 1;
                let started = Instant::now();
                let mut first = true;
                while started.elapsed() < Duration::from_millis(1500)
                    && !done.load(Ordering::SeqCst)
                {
                    let now = ms();
                    let samples: Vec<ComputerSample> = (0..8)
                        .map(|i| ComputerSample {
                            x: 1000.0 + f64::from(calls % 2000) * 5.0 + f64::from(i),
                            y: 14_000.0,
                            p: 0.5,
                            ms: now - 4.0 + f64::from(i) * 0.5,
                        })
                        .collect();
                    let input = if first {
                        ComputerPenInput::Begin {
                            stroke,
                            page_index: 0,
                            style: RED_PEN,
                            samples,
                            now,
                        }
                    } else {
                        ComputerPenInput::Points {
                            stroke,
                            samples,
                            now,
                        }
                    };
                    first = false;
                    assert!(hub.computer_pen(input).unwrap());
                    calls += 1;
                    std::thread::sleep(Duration::from_millis(4));
                }
                let end = ComputerPenInput::End {
                    stroke,
                    samples: Vec::new(),
                    now: ms(),
                };
                assert!(hub.computer_pen(end).unwrap());
                std::thread::sleep(Duration::from_millis(300));
            }
            (calls, stroke)
        })
    };

    stream_handwriting(&mut sink, 3);
    done.store(true, Ordering::SeqCst);
    let (calls, strokes) = computer.join().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let mut tablet = latency.tablet.lock().unwrap().clone();
    let mut computer = latency.computer.lock().unwrap().clone();
    let snapshot = hub.snapshot();
    hub.stop().unwrap();

    let (median, p99) = median_p99(&mut tablet);
    let (computer_median, computer_p99) = median_p99(&mut computer);
    println!(
        "tablet with the computer's pen ({calls} calls, {strokes} strokes): {} tablet points, \
         median {median:.3} ms, p99 {p99:.3} ms, max {:.3} ms; computer points {}, median \
         {computer_median:.3} ms, p99 {computer_p99:.3} ms",
        tablet.len(),
        tablet[tablet.len() - 1],
        computer.len(),
    );
    assert!(
        tablet.len() > 200 && calls > 300,
        "{} points, {calls} calls",
        tablet.len()
    );
    // Both pens wrote on the page.
    let pens: Vec<Tool> = snapshot.page.strokes.iter().map(|s| s.tool).collect();
    assert!(pens.contains(&Tool::Ballpoint) && pens.contains(&Tool::FeltTip));
    assert!(tablet[0] >= 0.0);
    assert!(median < 10.0, "median {median} ms");
    assert!(p99 < NEVER_SLOWED_P99_MS, "99th percentile {p99} ms");
}

/// The bound of [`the_tablet_is_never_slowed_by_the_computer_s_pen`], in the unoptimised test
/// build, set from the first runs (2026-11-11, Windows 11, other builds running meanwhile): p99 4.5
/// to 4.9 ms, max 5.3 ms, median 2.0 to 2.2 ms, against a median of 0.06 ms for the tablet alone
/// (`hub_latency`). The difference is the batching (SPEC §6.2: at most a batch every 4 ms, which
/// the computer's calls now keep busy), not the lock: a point waits at most one flush interval. Twice
/// the p99 measured: above it, something waited under the lock.
const NEVER_SLOWED_P99_MS: f64 = 10.0;

/// What a window gets of the tablet's points, for their latency (`sentAt − recv`), each point once:
/// the stroke in progress that follows a snapshot repeats the points already sent.
#[derive(Default)]
struct FreshLatency {
    /// The points seen, by time and place.
    seen: Mutex<std::collections::HashSet<(u32, u32, u32)>>,
    tablet: Mutex<Vec<f64>>,
}

impl BatchSink for FreshLatency {
    fn send(&self, batch: LiveBatch) -> Result<(), String> {
        let mut seen = self.seen.lock().unwrap();
        let mut tablet = self.tablet.lock().unwrap();
        for event in &batch.events {
            let points = match event {
                LiveEvent::StrokeStart {
                    stroke,
                    pen: LivePen::Tablet,
                    ..
                } => &stroke.points,
                LiveEvent::Points {
                    points,
                    pen: LivePen::Tablet,
                    ..
                } => points,
                _ => continue,
            };
            for point in points {
                if seen.insert((point.t, point.x.to_bits(), point.y.to_bits())) {
                    tablet.push(batch.sent_at - point.recv);
                }
            }
        }
        Ok(())
    }
}

/// `seconds` of the simulator's handwriting streamed to `sink` in real time, in notifications of
/// three records 5 ms apart.
fn stream_handwriting(sink: &mut HubSink, seconds: u32) {
    let script = ardoise_sim::drawings::live_script(seconds, A5.width, A5.height);
    let begin = Instant::now();
    let mut due = Duration::ZERO;
    let sample = Duration::from_millis(5);
    for segment in script.segments() {
        match segment {
            ardoise_sim::PenSegment::Near(points) => {
                let records: Vec<LiveRecord> = points
                    .iter()
                    .map(|p| LiveRecord::Pen(*p))
                    .chain([LiveRecord::ProximityOut])
                    .collect();
                for chunk in records.chunks(3) {
                    due += sample * u32::try_from(chunk.len()).unwrap();
                    std::thread::sleep((begin + due).saturating_duration_since(Instant::now()));
                    send(sink, chunk);
                }
            }
            ardoise_sim::PenSegment::Away(pause) => due += *pause,
        }
    }
}

/// The tablet bound to under p99 = [`NEVER_SLOWED_P99_MS`] while the live window's Page and Fond
/// tabs change the page being written (M17, docs/design/paper-projection-narration.md §1.8): 3 s of
/// simulated handwriting streamed in real time on one thread while another changes the paper and
/// sets, places or removes a 4096 px image every 50 ms, staging its megabytes before each `set` as
/// the window does. Under the lock only an `Arc` changes hands: nothing is decoded, read or copied
/// there. `cargo test -p ardoise never_slowed -- --nocapture` prints the figures. Each point counts
/// once, when it first reaches the window: a snapshot is followed by the stroke in progress so far
/// (M12), whose earlier points went out before.
#[test]
fn the_tablet_is_never_slowed_by_the_paper_and_the_image_of_the_page() {
    use ardoise_core::format::BackgroundFile;
    use ardoise_core::note::{Background, BackgroundImage, ImageFit, ImageRect, Template};

    use super::LivePageImageOp;
    use crate::background::{Staged, Staging};

    let (_dir, library) = library();
    let hub = Arc::new(LiveHub::new(HubConfig::default()));
    let latency = Arc::new(FreshLatency::default());
    hub.subscribe("main", latency.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));

    let done = Arc::new(AtomicBool::new(false));
    let window = {
        let (hub, done) = (hub.clone(), done.clone());
        std::thread::spawn(move || {
            let staging = Staging::default();
            // Two files of 4 MB standing for 4096 px worksheets (never decoded in this test: the
            // hub does not decode them, and the thumbnails find no picture in them).
            let files: Vec<Vec<u8>> = (0..2u8)
                .map(|n| (0..4u32 << 20).map(|i| (i as u8) ^ n).collect())
                .collect();
            let image = BackgroundImage {
                name: "fiche.pdf".to_owned(),
                pdf_page: Some(1),
                rect: ImageRect::fit(A5, (4096, 2896), ImageFit::Contain),
                quarter_turns: 0,
                opacity: 1.0,
            };
            let papers = [
                Background {
                    paper: Paper::Cream,
                    template: Template::Seyes,
                    texture: true,
                },
                Background::default(),
            ];
            let mut ops = 0usize;
            while !done.load(Ordering::SeqCst) {
                hub.set_page_paper(0, papers[ops % 2]).unwrap();
                let op = match ops % 3 {
                    0 => LivePageImageOp::Set {
                        key: staging.put(Staged {
                            file: BackgroundFile {
                                extension: "png".to_owned(),
                                bytes: files[(ops / 3) % 2].clone(),
                            },
                            width: 4096,
                            height: 2896,
                        }),
                        image: image.clone(),
                    },
                    1 => LivePageImageOp::Place {
                        image: BackgroundImage {
                            opacity: 0.5,
                            ..image.clone()
                        },
                    },
                    _ => LivePageImageOp::Remove,
                };
                hub.change_page_image(0, op, &staging).unwrap();
                ops += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            ops
        })
    };

    stream_handwriting(&mut sink, 3);
    done.store(true, Ordering::SeqCst);
    let ops = window.join().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let mut tablet = latency.tablet.lock().unwrap().clone();
    let snapshot = hub.snapshot();
    hub.stop().unwrap();

    let (median, p99) = median_p99(&mut tablet);
    println!(
        "tablet with the paper and the image changed ({ops} times each): {} tablet points, \
         median {median:.3} ms, p99 {p99:.3} ms, max {:.3} ms",
        tablet.len(),
        tablet[tablet.len() - 1],
    );
    assert!(
        tablet.len() > 200 && ops > 20,
        "{} points, {ops} ops",
        tablet.len()
    );
    assert!(!snapshot.page.strokes.is_empty());
    assert!(tablet[0] >= 0.0);
    assert!(median < 10.0, "median {median} ms");
    assert!(p99 < NEVER_SLOWED_P99_MS, "99th percentile {p99} ms");
}

#[test]
fn a_resume_is_refused_at_once_when_the_tablet_connected_cannot_write_on_the_sheet() {
    use ardoise_core::note::A4_PORTRAIT;
    use ardoise_core::settings::BoardPosition;
    use ardoise_device::pages::{BLACKBOARD_PAGE, board_page};
    let refused = |active, sheet| {
        super::refused_now(active, BoardPosition::ButtonsBottom, sheet)
            .err()
            .map(|e| e.code())
    };
    assert_eq!(
        refused(Some(TabletKind::Blackboard), A4_PORTRAIT),
        Some("sheetOtherTablet")
    );
    assert_eq!(
        refused(Some(TabletKind::Slate), BLACKBOARD_PAGE),
        Some("sheetOtherTablet")
    );
    assert_eq!(refused(Some(TabletKind::Blackboard), BLACKBOARD_PAGE), None);
    assert_eq!(refused(Some(TabletKind::Slate), A5), None);
    // Nothing connected yet: the tablet that connects decides.
    assert_eq!(refused(None, BLACKBOARD_PAGE), None);
    assert_eq!(refused(None, A4_PORTRAIT), None);

    // A landscape page of the blackboard (held on a side when it was made) is the blackboard's
    // too, never the Slate's; the blackboard writes on a page of its own held the same way round
    // only.
    let landscape = board_page(BoardPosition::ButtonsLeft);
    assert_eq!(
        refused(Some(TabletKind::Slate), landscape),
        Some("sheetOtherTablet")
    );
    for (position, sheet, code) in [
        (
            BoardPosition::ButtonsBottom,
            landscape,
            Some("sheetBoardPosition"),
        ),
        (
            BoardPosition::ButtonsTop,
            landscape,
            Some("sheetBoardPosition"),
        ),
        (BoardPosition::ButtonsLeft, landscape, None),
        (BoardPosition::ButtonsRight, landscape, None),
        (
            BoardPosition::ButtonsLeft,
            BLACKBOARD_PAGE,
            Some("sheetBoardPosition"),
        ),
        (
            BoardPosition::ButtonsRight,
            BLACKBOARD_PAGE,
            Some("sheetBoardPosition"),
        ),
        (BoardPosition::ButtonsTop, BLACKBOARD_PAGE, None),
        (
            BoardPosition::ButtonsLeft,
            A4_PORTRAIT,
            Some("sheetOtherTablet"),
        ),
    ] {
        assert_eq!(
            super::refused_now(Some(TabletKind::Blackboard), position, sheet)
                .err()
                .map(|e| e.code()),
            code,
            "{position:?} on {sheet:?}"
        );
        // The Slate's sheets do not depend on the blackboard's position.
        assert_eq!(
            super::refused_now(Some(TabletKind::Slate), position, A4_PORTRAIT)
                .err()
                .map(|e| e.code()),
            None
        );
    }
}
