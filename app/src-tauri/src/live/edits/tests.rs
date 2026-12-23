//! Tests of touching up a page during live mode: the session's rules, then the hub (order of the
//! events, what is written, the simulated pen writing meanwhile). The resumed sheet has its own in
//! `resume/tests.rs`, the viewers in `share/tests.rs`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ardoise_core::note::{A4_LANDSCAPE, Layer};
use ardoise_core::settings::{LiveButton, Orientation};
use ardoise_ink::{Point, Rgba, Stroke, Tool};
use serde_json::{Value, json};

use super::{
    EditAction, History, LiveEditError, MAX_EDIT_STROKES, MAX_TRANSFORM_SCALE, MAX_TRANSFORM_SHIFT,
    MAX_UNDO_BYTES, MAX_UNDO_STEPS, MIN_TRANSFORM_SCALE, Prepared, StrokeTransform, StrokesEdit,
    UndoStep, grouped, insert_at, remove_at,
};
use crate::library::tests::library;
use crate::live::hub::{BatchSink, HubConfig, LiveError, LiveHub};
use crate::live::layers::CheckedLayerOp;
use crate::live::model::PlacedStroke;
use crate::live::model::{
    LiveBatch, LiveCommandKind, LiveEvent, LivePen, LiveSessionState, LiveStyle, LiveViewState,
    ViewerIndices,
};
use crate::live::pen::ComputerPenInput;
use crate::live::pen::tests::{at_once, begin, end};
use crate::live::session::LiveSession;
use crate::live::tests::{
    A5, Window, config, fixed, notes_in, options, pen, send, start, stream_simulated_live, stroke,
    wait_until,
};

const T0: f64 = 1_792_843_200_000.0;
const RED: Rgba = Rgba::rgb(200, 0, 0);
const BLUE: Rgba = Rgba::rgb(0, 0, 200);

fn edit_json(value: Value) -> StrokesEdit {
    serde_json::from_value(value).unwrap()
}

pub(crate) fn delete(indices: &[u32]) -> StrokesEdit {
    edit_json(json!({ "kind": "delete", "indices": indices }))
}

pub(crate) fn recolour(indices: &[u32], color: Rgba) -> StrokesEdit {
    edit_json(json!({
        "kind": "recolour",
        "indices": indices,
        "color": { "r": color.r, "g": color.g, "b": color.b, "a": color.a },
    }))
}

fn running() -> LiveSession {
    let mut session = LiveSession::new(
        1,
        A4_LANDSCAPE,
        LiveStyle::default(),
        LiveViewState::whole(A4_LANDSCAPE),
        true,
        T0 as i64 - 60_000,
    );
    let mut out = Vec::new();
    session.set_state(LiveSessionState::Waiting, &mut out);
    session.started(29_700, 21_600, Orientation::Landscape, &mut out);
    session
}

/// The tablet writes a finished stroke of two points, which starts at `x`.
fn write_to(session: &mut LiveSession, x: u16, out: &mut Vec<LiveEvent>) {
    session.records(&[pen(x, 100, 500), pen(x + 10, 100, 500)], T0, out);
    session.records(&[pen(x + 20, 100, 0)], T0 + 5.0, out);
}

fn write(session: &mut LiveSession, x: u16) {
    write_to(session, x, &mut Vec::new());
}

/// A session with `count` finished strokes, starting at 1000, 2000...
fn with_strokes(count: u16) -> LiveSession {
    let mut session = running();
    for i in 1..=count {
        write(&mut session, 1000 * i);
    }
    session
}

/// Where each stroke of the page starts: says which strokes it holds, in which order.
fn starts(session: &LiveSession) -> Vec<f32> {
    let page = &session.pages()[session.current()];
    page.note.strokes.iter().map(|s| s.points[0].x).collect()
}

fn colours(session: &LiveSession) -> Vec<Rgba> {
    let page = &session.pages()[session.current()];
    page.note.strokes.iter().map(|s| s.color).collect()
}

fn revision(session: &LiveSession) -> u64 {
    session.snapshot().revision
}

impl LiveSession {
    fn edit(&mut self, edit: StrokesEdit, out: &mut Vec<LiveEvent>) -> Result<u64, LiveEditError> {
        let (page, revision) = (self.current(), self.snapshot().revision);
        self.edit_strokes(page, revision, edit.checked()?, out)
    }

    pub(crate) fn undo(&mut self, out: &mut Vec<LiveEvent>) -> bool {
        self.undo_edit(self.current(), None, out).unwrap()
    }

    pub(crate) fn redo(&mut self, out: &mut Vec<LiveEvent>) -> bool {
        self.redo_edit(self.current(), None, out).unwrap()
    }
}

/// What a window keeps, updated from the events as `LiveState` does: the finished strokes and the
/// strokes in progress, one per pen. `viewer`: reads the viewer's numbering and gets no hidden
/// stroke, as a viewer's `LiveState` does behind the share's allow list.
#[derive(Default)]
pub(crate) struct Follower {
    page: usize,
    pub(crate) strokes: Vec<Stroke>,
    current: Option<Stroke>,
    computer: Option<Stroke>,
    pub(crate) viewer: bool,
}

impl Follower {
    fn apply(&mut self, event: &LiveEvent) {
        match event {
            LiveEvent::Snapshot { snapshot } => {
                self.page = snapshot.page_index;
                self.strokes = snapshot.page.strokes.clone();
                if self.viewer {
                    let layers = &snapshot.page.layers;
                    self.strokes
                        .retain(|stroke| crate::share::page::is_drawn(layers, stroke));
                }
                self.current = None;
                self.computer = None;
            }
            LiveEvent::StrokeStart { hidden: true, .. }
            | LiveEvent::Points { hidden: true, .. }
            | LiveEvent::StrokeEnd { hidden: true, .. }
            | LiveEvent::StrokeCancel { hidden: true, .. }
                if self.viewer => {}
            LiveEvent::StrokeStart { stroke, pen, .. } => {
                *self.in_progress(*pen) = Some(Stroke {
                    tool: stroke.tool,
                    color: stroke.color,
                    width: stroke.width,
                    layer: stroke.layer,
                    points: stroke.points.iter().map(point_of).collect(),
                });
            }
            LiveEvent::Points { points, pen, .. } => {
                let current = self
                    .in_progress(*pen)
                    .as_mut()
                    .expect("points without a stroke");
                current.points.extend(points.iter().map(point_of));
            }
            LiveEvent::StrokeEnd { pen, .. } => {
                let ended = self
                    .in_progress(*pen)
                    .take()
                    .expect("an end without a stroke");
                self.strokes.push(ended);
            }
            LiveEvent::StrokeCancel { pen, .. } => {
                assert!(
                    self.in_progress(*pen).take().is_some(),
                    "a cancel without a stroke"
                );
            }
            LiveEvent::StrokesEdited {
                page_index,
                removed,
                inserted,
                recoloured,
                viewers,
                ..
            } => {
                assert_eq!(*page_index, self.page);
                let shared = viewers.as_deref().filter(|_| self.viewer);
                let removed = shared.map_or(removed, |viewers| &viewers.removed);
                for &index in removed.iter().rev() {
                    self.strokes.remove(index as usize);
                }
                for (i, placed) in inserted.iter().enumerate() {
                    // A viewer never gets a hidden stroke back.
                    let Some(index) =
                        shared.map_or(Some(placed.index), |viewers| viewers.inserted[i])
                    else {
                        continue;
                    };
                    self.strokes.insert(index as usize, placed.stroke.clone());
                }
                let recoloured = shared.map_or(recoloured, |viewers| &viewers.recoloured);
                for group in recoloured {
                    for &index in &group.indices {
                        self.strokes[index as usize].color = group.color;
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn follow(&mut self, events: &[LiveEvent]) {
        for event in events {
            self.apply(event);
        }
    }

    fn in_progress(&mut self, pen: LivePen) -> &mut Option<Stroke> {
        match pen {
            LivePen::Tablet => &mut self.current,
            LivePen::Computer => &mut self.computer,
        }
    }
}

fn point_of(p: &crate::live::model::LivePoint) -> Point {
    Point {
        x: p.x,
        y: p.y,
        pressure: p.p,
        t: p.t,
    }
}

// --- The session -----------------------------------------------------------------------------------

#[test]
fn deleting_takes_the_strokes_out_and_says_which() {
    let mut session = with_strokes(4);
    let before = revision(&session);
    let version = session.pages()[0].version;
    let mut out = Vec::new();
    // In any order: the event gives them ascending.
    let after = session.edit(delete(&[2, 0]), &mut out).unwrap();
    assert_eq!(starts(&session), [2000.0, 4000.0]);
    assert_ne!(after, before);
    assert_eq!(after, revision(&session));
    assert!(session.pages()[0].version > version);
    assert!(session.pages()[0].needs_write());
    let [
        LiveEvent::StrokesEdited {
            page_index,
            revision: told,
            removed,
            inserted,
            recoloured,
            can_undo,
            can_redo,
            viewers,
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert_eq!((*page_index, *told), (0, after));
    assert_eq!(removed, &[0, 2]);
    assert!(inserted.is_empty() && recoloured.is_empty());
    assert!(*can_undo && !*can_redo);
    assert!(
        viewers.is_none(),
        "no hidden layer: the viewers are numbered alike"
    );
    assert!(session.snapshot().can_undo);
}

#[test]
fn recolouring_keeps_the_places_and_the_revision() {
    let mut session = with_strokes(3);
    let before = revision(&session);
    let mut out = Vec::new();
    assert_eq!(session.edit(recolour(&[2, 0], RED), &mut out), Ok(before));
    assert_eq!(colours(&session), [RED, Rgba::BLACK, RED]);
    let [
        LiveEvent::StrokesEdited {
            removed,
            inserted,
            recoloured,
            revision: told,
            ..
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert_eq!(*told, before);
    assert!(removed.is_empty() && inserted.is_empty());
    assert_eq!(recoloured.len(), 1);
    assert_eq!(
        (recoloured[0].color, &recoloured[0].indices[..]),
        (RED, &[0, 2][..])
    );
    // Two clicks in a row on the swatches: the second one is not stale.
    out.clear();
    assert_eq!(session.edit(recolour(&[0], BLUE), &mut out), Ok(before));
    assert_eq!(colours(&session)[0], BLUE);
}

#[test]
fn undo_and_redo_give_back_exactly_what_was_there() {
    let mut session = with_strokes(4);
    let original = session.pages()[0].note.strokes.clone();
    let start = revision(&session);
    let mut out = Vec::new();

    // Strokes of different colours take one colour; the undo gives each its own back.
    session.edit(recolour(&[0], RED), &mut out).unwrap();
    session.edit(recolour(&[1], BLUE), &mut out).unwrap();
    let coloured = session.pages()[0].note.strokes.clone();
    session
        .edit(recolour(&[0, 1, 2], Rgba::WHITE), &mut out)
        .unwrap();
    assert_eq!(colours(&session)[..3], [Rgba::WHITE; 3]);
    assert_eq!(revision(&session), start, "colours move no index");
    out.clear();
    assert!(session.undo(&mut out));
    assert_eq!(session.pages()[0].note.strokes, coloured);
    let [LiveEvent::StrokesEdited { recoloured, .. }] = &out[..] else {
        panic!("{out:?}");
    };
    assert_eq!(recoloured.len(), 3, "one entry per colour given back");
    out.clear();
    assert!(session.redo(&mut out));
    assert_eq!(colours(&session)[..3], [Rgba::WHITE; 3]);
    assert!(session.undo(&mut out));

    // A delete, undone and redone: each step moves the indices, so each changes the revision.
    let mut seen = vec![revision(&session)];
    session.edit(delete(&[1, 3]), &mut out).unwrap();
    seen.push(revision(&session));
    let deleted = session.pages()[0].note.strokes.clone();
    out.clear();
    assert!(session.undo(&mut out));
    seen.push(revision(&session));
    assert_eq!(session.pages()[0].note.strokes, coloured);
    let [
        LiveEvent::StrokesEdited {
            inserted, removed, ..
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert!(removed.is_empty());
    let places: Vec<u32> = inserted.iter().map(|placed| placed.index).collect();
    assert_eq!(places, [1, 3]);
    assert_eq!(inserted[0].stroke, coloured[1]);
    assert!(session.redo(&mut out));
    seen.push(revision(&session));
    assert_eq!(session.pages()[0].note.strokes, deleted);
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 4, "a revision is never given twice");

    // All the way back, and nothing more.
    while session.undo(&mut out) {}
    assert_eq!(session.pages()[0].note.strokes, original);
    assert!(!session.snapshot().can_undo);
    assert!(session.snapshot().can_redo);
    out.clear();
    assert!(!session.undo(&mut out));
    assert!(out.is_empty(), "nothing to undo: no event");
    while session.redo(&mut out) {}
    assert_eq!(session.pages()[0].note.strokes, deleted);
    assert!(!session.snapshot().can_redo);
    out.clear();
    assert!(!session.redo(&mut out));
    assert!(out.is_empty());
}

#[test]
fn a_window_that_follows_the_events_has_the_list_of_the_page() {
    let mut session = with_strokes(5);
    let mut window = Follower::default();
    window.follow(&[LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }]);
    let mut out = Vec::new();
    session.edit(delete(&[0, 2, 4]), &mut out).unwrap();
    write_to(&mut session, 7000, &mut out);
    session.edit(recolour(&[0, 2], RED), &mut out).unwrap();
    session.undo(&mut out);
    session.undo(&mut out);
    write_to(&mut session, 8000, &mut out);
    session.redo(&mut out);
    window.follow(&out);
    assert_eq!(window.strokes, session.pages()[0].note.strokes);
    assert_eq!(starts(&session), [2000.0, 4000.0, 7000.0, 8000.0]);
}

#[test]
fn a_stale_page_or_revision_is_refused_and_changes_nothing() {
    let mut session = with_strokes(3);
    let revision_at_start = revision(&session);
    let mut out = Vec::new();
    session.edit(delete(&[0]), &mut out).unwrap();
    let kept = session.pages()[0].note.strokes.clone();
    let version = session.pages()[0].version;
    out.clear();
    // Chosen before the delete: index 1 is another stroke now.
    let stale = delete(&[1]).checked().unwrap();
    assert_eq!(
        session.edit_strokes(0, revision_at_start, stale.clone(), &mut out),
        Err(LiveEditError::Stale)
    );
    // Chosen on another page.
    let now = revision(&session);
    assert_eq!(
        session.edit_strokes(1, now, stale.clone(), &mut out),
        Err(LiveEditError::Stale)
    );
    assert_eq!(session.pages()[0].note.strokes, kept);
    assert_eq!(session.pages()[0].version, version);
    assert!(out.is_empty());
    assert_eq!(LiveEditError::Stale.code(), "liveEditStale");

    // A page that was left: its selection is stale, whatever its number was.
    session.command(LiveCommandKind::NewPage, LiveButton::NewPage, 0, &mut out);
    assert_eq!(
        session.edit_strokes(0, now, stale, &mut out),
        Err(LiveEditError::Stale)
    );
    assert_eq!(
        session.undo_edit(0, None, &mut out).unwrap_err(),
        LiveEditError::Stale
    );
    assert_eq!(
        session.redo_edit(0, None, &mut out).unwrap_err(),
        LiveEditError::Stale
    );
}

#[test]
fn bad_lists_and_colours_are_refused_before_anything_changes() {
    let refused = |value: Value| edit_json(value).checked().unwrap_err();
    let color = json!({ "r": 1, "g": 2, "b": 3, "a": 255 });
    assert_eq!(
        refused(json!({ "kind": "delete", "indices": [] })),
        LiveEditError::Empty
    );
    assert_eq!(
        refused(json!({ "kind": "recolour", "indices": [], "color": color })),
        LiveEditError::Empty
    );
    for index in [json!(-1), json!(1.5), json!(5e9)] {
        assert_eq!(
            refused(json!({ "kind": "delete", "indices": [0, index] })),
            LiveEditError::NotAnIndex
        );
    }
    assert_eq!(
        refused(json!({ "kind": "delete", "indices": [3, 1, 3] })),
        LiveEditError::Duplicate { index: 3 }
    );
    let huge: Vec<u32> = (0..=MAX_EDIT_STROKES as u32).collect();
    assert_eq!(
        delete(&huge).checked().unwrap_err(),
        LiveEditError::TooMany {
            count: MAX_EDIT_STROKES + 1
        }
    );
    for bad in [
        json!({ "r": 300, "g": 2, "b": 3, "a": 255 }),
        json!({ "r": 1, "g": -2, "b": 3, "a": 255 }),
        json!({ "r": 1, "g": 2, "b": 3.5, "a": 255 }),
        // Fully transparent: the ink would be gone without having been deleted.
        json!({ "r": 1, "g": 2, "b": 3, "a": 0 }),
    ] {
        assert_eq!(
            refused(json!({ "kind": "recolour", "indices": [0], "color": bad })),
            LiveEditError::BadColor
        );
    }
    // Other shapes do not even reach the session.
    for value in [
        json!({ "kind": "move", "indices": [0] }),
        json!({ "kind": "delete" }),
        json!({ "kind": "recolour", "indices": [0] }),
        json!({ "kind": "delete", "indices": [null] }),
    ] {
        assert!(serde_json::from_value::<StrokesEdit>(value).is_err());
    }
    // A valid colour keeps its alpha; a highlighter's can be translucent.
    let checked = edit_json(json!({
        "kind": "recolour", "indices": [4, 2], "color": { "r": 9, "g": 8, "b": 7, "a": 128 }
    }))
    .checked()
    .unwrap();
    assert_eq!(checked.indices, [2, 4]);

    // What depends on the page: out of range, and refused as a whole.
    let mut session = with_strokes(2);
    let mut out = Vec::new();
    let error = session.edit(delete(&[0, 2]), &mut out).unwrap_err();
    assert_eq!(
        error,
        LiveEditError::OutOfRange {
            index: 2,
            strokes: 2
        }
    );
    assert_eq!(error.code(), "liveEditInvalid");
    assert_eq!(starts(&session), [1000.0, 2000.0]);
    assert!(out.is_empty());
    assert!(!session.snapshot().can_undo);
}

#[test]
fn the_tablets_writing_keeps_the_revision_so_a_selection_stays_valid() {
    let mut session = with_strokes(3);
    let chosen_at = revision(&session);
    // The window chose stroke 1. The tablet goes on writing; a new layer changes no index either.
    // (A page that turns its ink does change the revision: see the next test.)
    write(&mut session, 7000);
    write(&mut session, 8000);
    let mut out = Vec::new();
    session.command(LiveCommandKind::NewLayer, LiveButton::NewPage, 0, &mut out);
    assert_eq!(revision(&session), chosen_at);
    let edit = delete(&[1]).checked().unwrap();
    session.edit_strokes(0, chosen_at, edit, &mut out).unwrap();
    assert_eq!(starts(&session), [1000.0, 3000.0, 7000.0, 8000.0]);
}

#[test]
fn a_page_that_turns_its_ink_makes_every_edit_chosen_before_stale() {
    let mut session = with_strokes(3);
    let chosen_at = revision(&session);
    let mut out = Vec::new();
    // Held the other way round (the quick switch of the orientation): the ink turns half a turn.
    // No index moves, but a move worked out on the strokes as they stood would apply to strokes
    // that are elsewhere now.
    session.reorient(29_700, 21_600, Orientation::LandscapeFlipped, &mut out);
    let Some(LiveEvent::Snapshot { snapshot }) = out.last() else {
        panic!("{out:?}");
    };
    assert_eq!(snapshot.revision, chosen_at + 1, "the windows hear of it");
    let turned = page_strokes(&session);
    out.clear();
    let move_by_hand = transform(&[1], 2.0, -2000.0, 0.0);
    for edit in [move_by_hand, delete(&[1]), recolour(&[1], RED)] {
        let edit = edit.checked().unwrap();
        assert_eq!(
            session.edit_strokes(0, chosen_at, edit, &mut out),
            Err(LiveEditError::Stale)
        );
    }
    assert!(out.is_empty());
    assert_eq!(page_strokes(&session), turned);
    assert!(!session.snapshot().can_undo);
    // Chosen again on the turned page: it moves.
    let now = revision(&session);
    let edit = transform(&[1], 1.0, 100.0, 0.0).checked().unwrap();
    assert_eq!(session.edit_strokes(0, now, edit, &mut out), Ok(now + 1));
    // A quarter turn too.
    let now = revision(&session);
    session.reorient(29_700, 21_600, Orientation::PortraitLeft, &mut out);
    assert_eq!(revision(&session), now + 1);
    // Held as it already is: nothing turns, nothing is stale.
    let now = revision(&session);
    session.reorient(29_700, 21_600, Orientation::PortraitLeft, &mut out);
    assert_eq!(revision(&session), now);
    let edit = delete(&[0]).checked().unwrap();
    assert!(session.edit_strokes(0, now, edit, &mut out).is_ok());

    // A page left and shown again after the tablet turned turns then, and is a new revision too.
    let mut session = with_strokes(2);
    session.command(LiveCommandKind::NewPage, LiveButton::NewPage, 0, &mut out);
    session.reorient(29_700, 21_600, Orientation::PortraitRight, &mut out);
    session.command(
        LiveCommandKind::PreviousPage,
        LiveButton::NewPage,
        0,
        &mut out,
    );
    assert_eq!(session.current(), 0);
    assert_eq!(revision(&session), chosen_at + 1);
}

#[test]
fn an_edit_that_changes_nothing_is_no_step() {
    let mut session = with_strokes(2);
    let version = session.pages()[0].version;
    let before = revision(&session);
    let mut out = Vec::new();
    assert_eq!(
        session.edit(recolour(&[0, 1], Rgba::BLACK), &mut out),
        Ok(before)
    );
    assert!(out.is_empty());
    assert_eq!(session.pages()[0].version, version);
    assert!(!session.snapshot().can_undo);
}

#[test]
fn a_stroke_written_after_a_delete_survives_its_undo_and_stays_after() {
    let mut session = with_strokes(3);
    let mut out = Vec::new();
    session.edit(delete(&[0, 1]), &mut out).unwrap();
    write(&mut session, 7000);
    assert_eq!(starts(&session), [3000.0, 7000.0]);
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0]);
    // Written between the undo and the redo: the redo takes the same strokes, and only them.
    write(&mut session, 8000);
    assert!(session.redo(&mut out));
    assert_eq!(starts(&session), [3000.0, 7000.0, 8000.0]);
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0, 8000.0]);

    // Several edits, written in between: undone in reverse order, each at its own places.
    session.edit(delete(&[2]), &mut out).unwrap();
    write(&mut session, 9000);
    session.edit(recolour(&[0, 4], RED), &mut out).unwrap();
    session.edit(delete(&[0, 1]), &mut out).unwrap();
    write(&mut session, 9500);
    assert_eq!(starts(&session), [7000.0, 8000.0, 9000.0, 9500.0]);
    assert!(session.undo(&mut out));
    assert_eq!(
        starts(&session),
        [1000.0, 2000.0, 7000.0, 8000.0, 9000.0, 9500.0]
    );
    assert_eq!(colours(&session)[0], RED);
    assert_eq!(colours(&session)[4], RED, "the stroke written in between");
    assert!(session.undo(&mut out));
    assert_eq!(colours(&session), [Rgba::BLACK; 6]);
    assert!(session.undo(&mut out));
    assert_eq!(
        starts(&session),
        [1000.0, 2000.0, 3000.0, 7000.0, 8000.0, 9000.0, 9500.0]
    );
}

#[test]
fn the_tablets_writing_empties_no_redo_step_but_a_new_edit_does() {
    let mut session = with_strokes(3);
    let mut out = Vec::new();
    session.edit(delete(&[0]), &mut out).unwrap();
    session.undo(&mut out);
    write(&mut session, 7000);
    assert!(session.snapshot().can_redo);
    session.edit(recolour(&[1], RED), &mut out).unwrap();
    assert!(!session.snapshot().can_redo);
    out.clear();
    assert!(!session.redo(&mut out));
}

#[test]
fn the_stroke_in_progress_is_untouched_and_joins_at_the_tail() {
    let mut session = with_strokes(2);
    let mut out = Vec::new();
    session.records(&[pen(5000, 100, 500)], T0 + 50.0, &mut out);
    let before = revision(&session);
    // Not in the list: an index for it does not exist yet.
    assert_eq!(
        session.edit(delete(&[2]), &mut out).unwrap_err(),
        LiveEditError::OutOfRange {
            index: 2,
            strokes: 2
        }
    );
    out.clear();
    session.edit(delete(&[0]), &mut out).unwrap();
    session.edit(recolour(&[0], RED), &mut out).unwrap();
    session.undo(&mut out);
    session.redo(&mut out);
    session.undo(&mut out);
    session.undo(&mut out);
    assert_ne!(revision(&session), before);
    assert!(
        out.iter().all(|e| !matches!(e, LiveEvent::Snapshot { .. })),
        "an edit is no snapshot"
    );
    assert!(session.in_progress().len() == 1, "still in progress");
    out.clear();
    session.records(&[pen(5010, 100, 500)], T0 + 55.0, &mut out);
    assert!(matches!(&out[0], LiveEvent::Points { points, .. } if points.len() == 1));
    session.records(&[pen(5020, 100, 0)], T0 + 60.0, &mut out);
    assert_eq!(starts(&session), [1000.0, 2000.0, 5000.0]);
    assert_eq!(session.pages()[0].note.strokes[2].points.len(), 2);
    assert_eq!(
        colours(&session)[2],
        Rgba::BLACK,
        "written with its own ink"
    );
}

#[test]
fn clearing_the_page_and_its_restoration_are_steps_of_the_history() {
    let mut session = with_strokes(2);
    let before = revision(&session);
    let mut out = Vec::new();
    // Still a snapshot: it takes the stroke in progress too.
    session.records(&[pen(5000, 100, 500)], T0 + 50.0, &mut out);
    out.clear();
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    let [LiveEvent::Snapshot { snapshot }] = &out[..] else {
        panic!("{out:?}");
    };
    assert!(snapshot.page.strokes.is_empty());
    assert!(snapshot.can_undo);
    assert_ne!(snapshot.revision, before);
    assert!(session.in_progress().is_empty());

    // Clearing a page that is empty: no step, the same revision.
    let cleared = revision(&session);
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    assert_eq!(revision(&session), cleared);

    // Ctrl+Z gives the ink back under what was written since, as « Undo the clearing » does.
    write(&mut session, 7000);
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 7000.0]);
    // A redo clears only what the clearing took: what was written since stays.
    assert!(session.redo(&mut out));
    assert_eq!(starts(&session), [7000.0]);
    out.clear();
    assert!(session.restore_cleared_with(None, &mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 7000.0]);
    assert!(!session.restore_cleared_with(None, &mut out), "only once");

    // What was done after a clearing stays done (M14), and stays in the history; two clearings,
    // one at a time.
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    write(&mut session, 7500);
    session.edit(recolour(&[0], RED), &mut out).unwrap();
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    write(&mut session, 8000);
    session.edit(delete(&[0]), &mut out).unwrap();
    assert!(session.restore_cleared_with(None, &mut out));
    assert_eq!(starts(&session), [7500.0]);
    assert_eq!(colours(&session), [RED]);
    // Ctrl+Z undoes the delete done after it, at its place moved for the stroke back.
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [7500.0, 8000.0]);
    assert!(session.restore_cleared_with(None, &mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 7000.0, 7500.0, 8000.0]);
    assert_eq!(colours(&session)[3], RED);
    // The restore is a new action: no redo; the recolour done since is still to undo.
    assert!(!session.snapshot().can_redo);
    assert!(session.undo(&mut out));
    assert_eq!(colours(&session), [Rgba::BLACK; 5]);
    assert!(!session.undo(&mut out), "the clearings left the history");
    assert_eq!(starts(&session), [1000.0, 2000.0, 7000.0, 7500.0, 8000.0]);
}

#[test]
fn clearing_leaves_the_ink_of_a_hidden_layer() {
    let mut session = hidden_layer_page();
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 4000.0]);
    let mut out = Vec::new();
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    assert_eq!(
        starts(&session),
        [1000.0, 3000.0],
        "the hidden strokes stay"
    );
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 4000.0]);
}

/// A page with a hidden layer: strokes 0 and 2 are on it.
fn hidden_layer_page() -> LiveSession {
    let mut session = with_strokes(4);
    let page = session.page_mut(0).unwrap();
    page.note.layers = vec![
        Layer {
            name: "Réponses".into(),
            visible: false,
        },
        Layer {
            name: "Calque 2".into(),
            visible: true,
        },
    ];
    for (i, stroke) in page.note.strokes.iter_mut().enumerate() {
        stroke.layer = u32::from(i % 2 == 1);
    }
    session
}

#[test]
fn the_ink_of_a_hidden_layer_cannot_be_edited() {
    let mut session = hidden_layer_page();
    let mut out = Vec::new();
    for edit in [delete(&[1, 2]), recolour(&[0], RED)] {
        let index = u32::from(matches!(edit, StrokesEdit::Delete { .. })) * 2;
        let error = session.edit(edit, &mut out).unwrap_err();
        assert_eq!(error, LiveEditError::Hidden { index });
        assert_eq!(error.code(), "liveEditInvalid");
    }
    assert!(out.is_empty());
    assert_eq!(starts(&session).len(), 4);
}

#[test]
fn on_a_page_with_a_hidden_layer_a_viewer_is_told_in_its_own_numbering() {
    let mut session = hidden_layer_page();
    let snapshot = session.snapshot();
    let mut viewer = Follower {
        viewer: true,
        ..Follower::default()
    };
    viewer.follow(&[LiveEvent::Snapshot {
        snapshot: Arc::new(snapshot),
    }]);
    let mut out = Vec::new();
    let drawn = |session: &LiveSession| -> Vec<Stroke> {
        let page = &session.pages()[0];
        let drawn = |s: &&Stroke| crate::share::page::is_drawn(&page.note.layers, s);
        page.note.strokes.iter().filter(drawn).cloned().collect()
    };
    assert_eq!(viewer.strokes, drawn(&session));
    // [h a h b] for the page, [a b] for the viewer: b is 3 here, 1 there.
    session.edit(delete(&[3]), &mut out).unwrap();
    let [
        LiveEvent::StrokesEdited {
            removed, viewers, ..
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert_eq!(removed, &[3]);
    assert_eq!(
        viewers.as_deref(),
        Some(&ViewerIndices {
            removed: vec![1],
            inserted: Vec::new(),
            recoloured: Vec::new(),
        })
    );
    viewer.follow(&out);
    assert_eq!(viewer.strokes, drawn(&session));

    // Whatever comes next stays right: the tablet, colours, undo, redo.
    type Step<'a> = &'a dyn Fn(&mut LiveSession, &mut Vec<LiveEvent>);
    let steps: [Step; 7] = [
        &|s, out| {
            s.undo(out);
        },
        &|s, out| {
            s.edit(recolour(&[1, 3], RED), out).unwrap();
        },
        &|s, out| {
            s.edit(delete(&[1]), out).unwrap();
        },
        &|s, out| {
            s.undo(out);
            s.undo(out);
        },
        &|s, out| {
            s.redo(out);
            s.redo(out);
        },
        &|s, out| {
            s.undo(out);
        },
        &|s, out| {
            s.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, out);
        },
    ];
    for step in steps {
        out.clear();
        step(&mut session, &mut out);
        viewer.follow(&out);
        assert_eq!(viewer.strokes, drawn(&session));
    }
    out.clear();
    assert!(session.undo(&mut out));
    let [LiveEvent::StrokesEdited { inserted, .. }] = &out[..] else {
        panic!("{out:?}");
    };
    // What came back is what shows: never a hidden stroke.
    assert!(inserted.iter().all(|placed| placed.stroke.layer == 1));
    viewer.follow(&out);
    assert_eq!(viewer.strokes, drawn(&session));
}

#[test]
fn a_turned_page_turns_what_can_come_back() {
    // The same page with and without the delete: once undone, the same strokes.
    let mut session = with_strokes(3);
    let mut twin = with_strokes(3);
    let mut out = Vec::new();
    session.edit(delete(&[0, 2]), &mut out).unwrap();
    for orientation in [Orientation::PortraitLeft, Orientation::LandscapeFlipped] {
        session.reorient(29_700, 21_600, orientation, &mut out);
        twin.reorient(29_700, 21_600, orientation, &mut out);
    }
    assert!(session.snapshot().can_undo, "the history stays");
    assert!(session.undo(&mut out));
    assert_eq!(
        session.pages()[0].note.strokes,
        twin.pages()[0].note.strokes
    );
    // And the redo takes the same strokes, however the page is held by then.
    session.reorient(29_700, 21_600, Orientation::PortraitRight, &mut out);
    twin.reorient(29_700, 21_600, Orientation::PortraitRight, &mut out);
    assert!(session.redo(&mut out));
    assert_eq!(
        session.pages()[0].note.strokes[0],
        twin.pages()[0].note.strokes[1]
    );
    assert!(session.undo(&mut out));
    assert_eq!(
        session.pages()[0].note.strokes,
        twin.pages()[0].note.strokes
    );

    // « Undo the clearing » no longer goes away with a quarter turn: the ink turns with the page.
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    session.reorient(29_700, 21_600, Orientation::Landscape, &mut out);
    twin.reorient(29_700, 21_600, Orientation::Landscape, &mut out);
    assert!(session.restore_cleared_with(None, &mut out));
    assert_eq!(
        session.pages()[0].note.strokes,
        twin.pages()[0].note.strokes
    );
}

#[test]
fn a_page_whose_strokes_can_come_back_is_not_a_blank_page() {
    // Not written yet: without the history it would just take the new size, ink left behind.
    let mut session = with_strokes(1);
    let mut twin = with_strokes(1);
    let mut out = Vec::new();
    session.edit(delete(&[0]), &mut out).unwrap();
    assert!(session.pages()[0].file.is_none());
    session.reorient(29_700, 21_600, Orientation::PortraitLeft, &mut out);
    twin.reorient(29_700, 21_600, Orientation::PortraitLeft, &mut out);
    assert_eq!(session.pages()[0].note.page, twin.pages()[0].note.page);
    assert!(session.undo(&mut out));
    assert_eq!(
        session.pages()[0].note.strokes,
        twin.pages()[0].note.strokes
    );

    // Left, then the tablet turned, then shown again: it follows, what can come back too.
    let mut session = with_strokes(2);
    let mut twin = with_strokes(2);
    session.edit(delete(&[0]), &mut out).unwrap();
    for session in [&mut session, &mut twin] {
        session.command(LiveCommandKind::NewPage, LiveButton::NewPage, 0, &mut out);
        session.reorient(29_700, 21_600, Orientation::PortraitRight, &mut out);
        session.command(
            LiveCommandKind::PreviousPage,
            LiveButton::NewPage,
            0,
            &mut out,
        );
    }
    assert_eq!(session.current(), 0);
    assert!(session.undo(&mut out));
    assert_eq!(
        session.pages()[0].note.strokes,
        twin.pages()[0].note.strokes
    );
}

#[test]
fn each_page_keeps_its_history_when_it_is_left() {
    let mut session = with_strokes(3);
    let mut out = Vec::new();
    session.edit(delete(&[0]), &mut out).unwrap();
    session.undo(&mut out);
    session.edit(recolour(&[1], RED), &mut out).unwrap();
    let on_first = revision(&session);

    // Another page: nothing to undo there, and its own revision.
    session.command(LiveCommandKind::NextPage, LiveButton::NewPage, 0, &mut out);
    assert_eq!(session.current(), 1);
    assert!(!session.snapshot().can_undo);
    out.clear();
    assert!(!session.undo(&mut out));
    write(&mut session, 7000);
    session.edit(delete(&[0]), &mut out).unwrap();
    assert!(session.snapshot().can_undo);
    assert_eq!(session.pages()[0].note.strokes.len(), 3);

    // Back on the first page: it is as it was left, and undoes what was done on it.
    session.command(
        LiveCommandKind::PreviousPage,
        LiveButton::NewPage,
        0,
        &mut out,
    );
    let snapshot = session.snapshot();
    assert_eq!(snapshot.revision, on_first);
    assert!(snapshot.can_undo && !snapshot.can_redo);
    assert!(session.undo(&mut out));
    assert_eq!(colours(&session), [Rgba::BLACK; 3]);
    assert!(
        session.undo_edit(1, None, &mut out).is_err(),
        "not that page"
    );
    assert_eq!(session.pages()[1].note.strokes.len(), 0);
}

#[test]
fn stopping_drops_the_histories() {
    let mut session = with_strokes(2);
    let mut out = Vec::new();
    session.edit(delete(&[0]), &mut out).unwrap();
    session.command(LiveCommandKind::NewPage, LiveButton::NewPage, 0, &mut out);
    write(&mut session, 7000);
    session.edit(delete(&[0]), &mut out).unwrap();
    session.undo(&mut out);
    assert!(session.snapshot().can_redo);
    out.clear();
    session.set_state(LiveSessionState::Idle, &mut out);
    let Some(LiveEvent::Snapshot { snapshot }) = out.last() else {
        panic!("{out:?}");
    };
    assert!(!snapshot.can_undo && !snapshot.can_redo);
    assert!(!session.undo(&mut out));
    // The other page too.
    session.command(
        LiveCommandKind::PreviousPage,
        LiveButton::NewPage,
        0,
        &mut out,
    );
    assert!(!session.snapshot().can_undo);
}

#[test]
fn two_sessions_never_share_a_revision() {
    let first = LiveSession::new(
        1,
        A5,
        LiveStyle::default(),
        LiveViewState::whole(A5),
        true,
        0,
    );
    let second = LiveSession::new(
        2,
        A5,
        LiveStyle::default(),
        LiveViewState::whole(A5),
        true,
        0,
    );
    assert_ne!(first.snapshot().revision, second.snapshot().revision);
    // A number the interface holds exactly, even after millions of sessions.
    assert!(second.snapshot().revision < 1 << 53);
}

#[test]
fn a_narration_still_goes_on_a_page_whose_strokes_have_all_left() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    let session = hub.page_position().unwrap().session;
    assert_eq!(hub.page_origins(session), Some(vec![None]));
    stroke(&mut sink, 1000, 3);
    let origin = hub.page_origins(session).unwrap()[0];
    assert!(origin.is_some());
    wait_until("the note", || !notes_in(&library).is_empty());
    let (page, revision) = at(&hub);
    hub.edit_strokes(page, revision, delete(&[0])).unwrap();
    assert_eq!(hub.page_origins(session).unwrap()[0], origin);
    assert!(hub.set_page_audio(0, b"OggS narration".to_vec()));
    let saved = hub.stop().unwrap();
    let written = library.read(std::path::Path::new(&saved[0])).unwrap().file;
    assert!(written.note.strokes.is_empty());
    assert_eq!(written.audio.as_deref(), Some(&b"OggS narration"[..]));
}

// --- The history -----------------------------------------------------------------------------------

#[test]
fn the_history_keeps_the_last_steps_and_a_bounded_memory() {
    let mut session = with_strokes(2);
    let mut out = Vec::new();
    // More steps than kept: the oldest go, the others still undo right.
    let color = |i: usize| Rgba::rgb(i as u8, 0, 1);
    for i in 0..MAX_UNDO_STEPS + 20 {
        session.edit(recolour(&[0], color(i)), &mut out).unwrap();
    }
    let mut undone = 0;
    while session.undo(&mut out) {
        undone += 1;
    }
    assert_eq!(undone, MAX_UNDO_STEPS);
    assert_eq!(
        colours(&session)[0],
        color(19),
        "as the first step kept left it"
    );

    // More memory than kept: steps go, the last one always stays.
    let points = |n: usize| -> Vec<Point> {
        vec![
            Point {
                x: 1.0,
                y: 2.0,
                pressure: 0.5,
                t: 0,
            };
            n
        ]
    };
    let heavy = |n: usize| Stroke {
        tool: Tool::Ballpoint,
        color: Rgba::BLACK,
        width: 60.0,
        layer: 0,
        points: points(n),
    };
    let quarter = MAX_UNDO_BYTES / 4 / size_of::<Point>();
    let mut session = with_strokes(0);
    for _ in 0..6 {
        let page = session.page_mut(0).unwrap();
        page.note.strokes.push(heavy(quarter));
        session.edit(delete(&[0]), &mut out).unwrap();
    }
    let mut undone = 0;
    while session.undo(&mut out) {
        undone += 1;
    }
    assert!((3..=4).contains(&undone), "{undone} steps kept");
    assert_eq!(session.pages()[0].note.strokes.len(), undone);
    while session.redo(&mut out) {}

    // Alone, a step larger than the limit stays: it holds no more than the page held, and
    // « Clear the page » of a very long lesson must still be undone.
    let mut session = with_strokes(0);
    let page = session.page_mut(0).unwrap();
    page.note
        .strokes
        .push(heavy(MAX_UNDO_BYTES / size_of::<Point>() + 1));
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    assert!(session.snapshot().can_undo);
    assert!(session.undo(&mut out));
    assert_eq!(session.pages()[0].note.strokes.len(), 1);
}

#[test]
fn the_copy_prepared_is_used_only_for_the_strokes_it_was_made_from() {
    let mut session = with_strokes(3);
    let mut out = Vec::new();
    session.edit(delete(&[1]), &mut out).unwrap();
    let prepared = Prepared::of_all(session.next_restored());
    assert_eq!(prepared.copied().len(), 1);
    // Made from them: moved in.
    let source = prepared.copied()[0].points.as_ptr();
    assert_eq!(session.undo_edit(0, Some(prepared), &mut out), Ok(true));
    assert_eq!(session.pages()[0].note.strokes[1].points.as_ptr(), source);
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0]);

    // Another command got in between: the strokes that come back are the right ones all the same.
    session.edit(delete(&[0]), &mut out).unwrap();
    let old = Prepared::of_all(session.next_restored());
    session.edit(delete(&[0]), &mut out).unwrap();
    assert_eq!(session.undo_edit(0, Some(old), &mut out), Ok(true));
    assert_eq!(starts(&session), [2000.0, 3000.0]);
}

#[test]
fn places_move_as_little_as_possible_and_come_back_exact() {
    let stroke_at = |x: f32| Stroke {
        tool: Tool::Pencil,
        color: Rgba::BLACK,
        width: 1.0,
        layer: 0,
        points: vec![Point {
            x,
            y: 0.0,
            pressure: 1.0,
            t: 0,
        }],
    };
    let start: Vec<Stroke> = (0..6).map(|i| stroke_at(i as f32)).collect();
    let mut list = start.clone();
    let taken = remove_at(&mut list, &[0, 3, 5]);
    let xs = |list: &[Stroke]| list.iter().map(|s| s.points[0].x).collect::<Vec<_>>();
    assert_eq!(xs(&list), [1.0, 2.0, 4.0]);
    assert_eq!(taken.iter().map(|p| p.index).collect::<Vec<_>>(), [0, 3, 5]);
    assert_eq!(taken[1].stroke, start[3]);
    // With two strokes written at the tail meanwhile.
    list.push(stroke_at(6.0));
    list.push(stroke_at(7.0));
    insert_at(&mut list, taken.into_iter().map(|p| (p.index, p.stroke)));
    assert_eq!(xs(&list), [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
    // Nothing named: nothing moves.
    assert!(remove_at(&mut list, &[]).is_empty());
    insert_at(&mut list, Vec::<(u32, Stroke)>::new().into_iter());
    assert_eq!(list.len(), 8);

    let groups = grouped([(1, RED), (2, BLUE), (3, RED)].into_iter());
    assert_eq!(groups.len(), 2);
    assert_eq!(
        (groups[0].color, &groups[0].indices[..]),
        (RED, &[1, 3][..])
    );
    assert_eq!((groups[1].color, &groups[1].indices[..]), (BLUE, &[2][..]));
}

// --- The hub ---------------------------------------------------------------------------------------

/// The hub's page and revision, as a window knows them from its snapshot and events.
fn at(hub: &LiveHub) -> (usize, u64) {
    let snapshot = hub.snapshot();
    (snapshot.page_index, snapshot.revision)
}

fn stroke_starts(hub: &LiveHub) -> Vec<f32> {
    hub.snapshot()
        .page
        .strokes
        .iter()
        .map(|s| s.points[0].x)
        .collect()
}

#[test]
fn edits_need_a_running_session_and_their_errors_have_codes() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    assert!(matches!(
        hub.edit_strokes(0, 0, delete(&[0])),
        Err(LiveError::NotRunning)
    ));
    assert!(matches!(hub.undo_edit(0), Err(LiveError::NotRunning)));
    assert!(matches!(hub.redo_edit(0), Err(LiveError::NotRunning)));

    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 1000, 3);
    stroke(&mut sink, 2000, 3);
    let (page, revision) = at(&hub);
    // Nothing to do with the state of the page: refused before the lock.
    let code = |error: LiveError| error.command_error().parts().0;
    assert_eq!(
        code(hub.edit_strokes(page, revision, delete(&[])).unwrap_err()),
        "liveEditInvalid"
    );
    let after = hub.edit_strokes(page, revision, delete(&[0])).unwrap();
    assert_ne!(after, revision);
    assert_eq!(
        code(hub.edit_strokes(page, revision, delete(&[0])).unwrap_err()),
        "liveEditStale"
    );
    assert_eq!(code(hub.undo_edit(page + 1).unwrap_err()), "liveEditStale");
    assert_eq!(code(hub.redo_edit(page + 1).unwrap_err()), "liveEditStale");
    assert!(hub.undo_edit(page).unwrap());
    assert!(hub.redo_edit(page).unwrap());
    assert!(!hub.redo_edit(page).unwrap());
    assert_eq!(stroke_starts(&hub), [2000.0]);

    // Once stopped its notes are in the library: as for the other changes, refused.
    let (page, revision) = at(&hub);
    hub.stop().unwrap();
    assert!(matches!(
        hub.edit_strokes(page, revision, delete(&[0])),
        Err(LiveError::Stopped)
    ));
    assert_eq!(code(hub.undo_edit(page).unwrap_err()), "liveNotRunning");
    assert!(matches!(hub.redo_edit(page), Err(LiveError::Stopped)));
    assert!(!hub.snapshot().can_undo);
}

#[test]
fn the_event_keeps_its_order_among_the_points_and_is_never_merged() {
    let (_dir, library) = library();
    let hub = LiveHub::new(HubConfig {
        // Everything of this test falls in the same few batches: nothing goes missing in them.
        flush_interval: Duration::from_millis(40),
        save_interval: Duration::from_secs(60),
    });
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 1000, 3);
    stroke(&mut sink, 2000, 3);
    let (page, mut revision) = at(&hub);
    send(&mut sink, &[pen(5000, 100, 500)]);
    revision = hub.edit_strokes(page, revision, delete(&[0])).unwrap();
    send(&mut sink, &[pen(5010, 100, 500)]);
    hub.edit_strokes(page, revision, recolour(&[0], RED))
        .unwrap();
    hub.edit_strokes(page, revision, recolour(&[0], BLUE))
        .unwrap();
    send(&mut sink, &[pen(5020, 100, 500)]);
    assert!(hub.undo_edit(page).unwrap());
    send(&mut sink, &[pen(5030, 100, 0)]);
    wait_until("every event", || {
        window
            .events()
            .iter()
            .filter(|e| matches!(e, LiveEvent::StrokeEnd { .. }))
            .count()
            == 3
    });
    let events = window.events();
    let from = events
        .iter()
        .position(
            |e| matches!(e, LiveEvent::StrokeStart { stroke, .. } if stroke.points[0].x == 5000.0),
        )
        .unwrap();
    let kinds: Vec<&str> = events[from..]
        .iter()
        .filter_map(|e| match e {
            LiveEvent::StrokeStart { .. } => Some("start"),
            LiveEvent::Points { .. } => Some("points"),
            LiveEvent::StrokeEnd { .. } => Some("end"),
            LiveEvent::StrokesEdited { .. } => Some("edited"),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "start", "edited", "points", "edited", "edited", "points", "edited", "end"
        ]
    );
    // A window that applies them in order has the list of the page.
    let mut follower = Follower::default();
    follower.follow(&events);
    assert_eq!(follower.strokes, hub.snapshot().page.strokes);
}

#[test]
fn the_json_is_what_live_ts_reads() {
    let mut session = with_strokes(2);
    let mut out = Vec::new();
    session.edit(delete(&[1]), &mut out).unwrap();
    session.undo(&mut out);
    session.edit(recolour(&[0], RED), &mut out).unwrap();
    let revision = session.snapshot().revision;
    let json: Vec<Value> = out
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .collect();
    assert_eq!(
        json[0],
        json!({
            "type": "strokesEdited",
            "pageIndex": 0,
            "revision": revision - 1,
            "removed": [1],
            "inserted": [],
            "recoloured": [],
            "canUndo": true,
            "canRedo": false,
        })
    );
    assert_eq!(json[1]["removed"], json!([]));
    assert_eq!(json[1]["canRedo"], true);
    assert_eq!(json[1]["canUndo"], false);
    let placed = &json[1]["inserted"][0];
    assert_eq!(placed["index"], 1);
    assert_eq!(placed["stroke"]["layer"], 0);
    assert_eq!(
        placed["stroke"]["color"],
        json!({ "r": 0, "g": 0, "b": 0, "a": 255 })
    );
    assert_eq!(placed["stroke"]["points"][0]["x"], 2000.0);
    assert!(placed["stroke"]["points"][0].get("pressure").is_some());
    assert_eq!(
        json[2]["recoloured"],
        json!([{ "color": { "r": 200, "g": 0, "b": 0, "a": 255 }, "indices": [0] }])
    );
    let snapshot = serde_json::to_value(session.snapshot()).unwrap();
    assert_eq!(snapshot["revision"], revision);
    assert_eq!(snapshot["canUndo"], true);
    assert_eq!(snapshot["canRedo"], false);
}

#[test]
fn an_edit_reaches_the_file_within_the_usual_delay_and_at_stop() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 1000, 3);
    stroke(&mut sink, 2000, 3);
    wait_until("the note", || !notes_in(&library).is_empty());
    let path = notes_in(&library)[0].clone();
    let strokes_on_disk = || {
        library
            .read(&path)
            .map(|loaded| loaded.file.note.strokes)
            .unwrap_or_default()
    };
    wait_until("the second stroke on disk", || strokes_on_disk().len() == 2);
    // Let the saver go to sleep: nothing is due any more.
    std::thread::sleep(config().save_interval * 2);

    let (page, revision) = at(&hub);
    let wrote = Instant::now();
    hub.edit_strokes(page, revision, delete(&[0])).unwrap();
    wait_until("the delete on disk", || strokes_on_disk().len() == 1);
    println!("the edit reached the file after {:?}", wrote.elapsed());
    assert!(wrote.elapsed() < config().save_interval * 20);
    assert_eq!(strokes_on_disk()[0].points[0].x, 2000.0);

    // Asleep again: an undo alone wakes the saver as well.
    std::thread::sleep(config().save_interval * 2);
    assert!(hub.undo_edit(page).unwrap());
    wait_until("the undo on disk", || strokes_on_disk().len() == 2);

    // A change of colour too, however short the time before the stop.
    std::thread::sleep(config().save_interval * 2);
    let revision = at(&hub).1;
    hub.edit_strokes(page, revision, recolour(&[0, 1], RED))
        .unwrap();
    wait_until("the colour on disk", || {
        strokes_on_disk().get(1).is_some_and(|s| s.color == RED)
    });
    hub.edit_strokes(page, revision, recolour(&[0], BLUE))
        .unwrap();
    hub.stop().unwrap();
    let on_disk = strokes_on_disk();
    assert_eq!((on_disk[0].color, on_disk[1].color), (BLUE, RED));
    assert_eq!(notes_in(&library).len(), 1);
}

#[test]
fn a_late_window_starts_from_the_edited_page_and_its_revision() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 1000, 3);
    stroke(&mut sink, 2000, 3);
    let (page, revision) = at(&hub);
    let revision = hub.edit_strokes(page, revision, delete(&[0])).unwrap();
    hub.edit_strokes(page, revision, recolour(&[0], RED))
        .unwrap();

    let late = Arc::new(Window::default());
    let snapshot = hub.subscribe("late", late.clone());
    assert_eq!(snapshot.revision, revision);
    assert!(snapshot.can_undo);
    assert_eq!(snapshot.page.strokes.len(), 1);
    assert_eq!(snapshot.page.strokes[0].color, RED);
    wait_until("its first batch", || !late.events().is_empty());
    assert!(matches!(&late.events()[0],
        LiveEvent::Snapshot { snapshot } if snapshot.revision == revision));
    // What it gets from then on is enough.
    assert!(hub.undo_edit(page).unwrap());
    assert!(hub.undo_edit(page).unwrap());
    wait_until("the edits", || {
        late.events()
            .iter()
            .filter(|e| matches!(e, LiveEvent::StrokesEdited { .. }))
            .count()
            == 2
    });
    let mut follower = Follower::default();
    follower.follow(&late.events());
    assert_eq!(follower.strokes, hub.snapshot().page.strokes);
    assert_eq!(follower.strokes.len(), 2);
}

/// The simulated tablet writes in real time, through the tablet service, while edits keep arriving:
/// no ink is lost or reordered, what the tablet wrote stays, a window keeps the page's list, and the
/// tablet's points are not delayed.
#[test]
fn the_simulated_pen_writes_while_edits_arrive() {
    let (_dir, library) = library();
    let hub = LiveHub::new(HubConfig::default());
    let window = Arc::new(Window::default());
    hub.subscribe("edits", window.clone());
    let mut edits = 0;
    let samples = stream_simulated_live(&hub, &library, 4, || {
        let until = Instant::now() + Duration::from_millis(3500);
        let mut cycle = 0u32;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(25));
            let (page, revision) = at(&hub);
            let strokes = hub.snapshot().page.strokes.len() as u32;
            if strokes == 0 {
                continue;
            }
            cycle += 1;
            let chosen: Vec<u32> = (0..strokes).step_by(2).collect();
            let done = match cycle % 4 {
                0 => hub.undo_edit(page).map(|_| ()),
                1 => hub
                    .edit_strokes(page, revision, delete(&chosen))
                    .map(|_| ()),
                2 => hub
                    .edit_strokes(page, revision, recolour(&[0], Rgba::rgb(cycle as u8, 0, 0)))
                    .map(|_| ()),
                _ => hub.undo_edit(page).map(|_| ()),
            };
            // Out of range or stale only if the tablet's page changed: a one-page session here.
            done.unwrap();
            edits += 1;
        }
        // Everything undone: all that the tablet wrote is there, as it wrote it.
        let (page, _) = at(&hub);
        while hub.undo_edit(page).unwrap() {}
    });
    assert!(edits > 20, "{edits} edits");
    wait_until("the end of the session", || {
        window.has(|e| matches!(e, LiveEvent::Snapshot { snapshot } if snapshot.state == LiveSessionState::Idle && !snapshot.page.strokes.is_empty()))
    });
    let events = window.events();
    let edited = |e: &&LiveEvent| matches!(e, LiveEvent::StrokesEdited { .. });
    assert!(events.iter().filter(edited).count() > 20);

    // The list a window built from the events is what the session has, in the same order...
    let mut follower = Follower::default();
    follower.follow(&events);
    let written = hub.snapshot().page.strokes;
    assert_eq!(follower.strokes, written);
    // ... which is every stroke the tablet wrote, each with all its points, in writing order.
    let ended = events
        .iter()
        .filter(|e| matches!(e, LiveEvent::StrokeEnd { .. }))
        .count();
    assert!(ended > 5, "{ended} strokes");
    assert_eq!(written.len(), ended);
    let mut last = 0;
    for stroke in &written {
        for point in &stroke.points {
            assert!(point.t >= last, "the writing order");
            last = point.t;
        }
    }
    // The note written at the stop holds the same.
    let notes = notes_in(&library);
    assert_eq!(notes.len(), 1);
    let on_disk = library.read(&notes[0]).unwrap().file.note;
    assert_eq!(on_disk.strokes.len(), written.len());

    let n = samples.len();
    assert!(n > 200, "{n} points");
    let (median, p95, max) = crate::live::tests::figures(&samples);
    println!(
        "simulator -> hub latency with {edits} edits meanwhile: {n} points, median {median:.3} ms, \
         p95 {p95:.3} ms, max {max:.3} ms"
    );
    assert!(median < 10.0, "median {median} ms");
}

/// What an edit costs under the hub's lock on a page of many strokes, next to what a snapshot would
/// cost per window. `cargo test -p ardoise large_page -- --nocapture` prints the figures. The test
/// build is 10 to 30 times slower than the app: it only fails on a cost out of all proportion.
#[test]
fn an_edit_on_a_large_page_costs_a_pass_over_its_list() {
    const STROKES: usize = 50_000;
    const POINTS: usize = 100;
    let mut session = running();
    {
        let page = session.page_mut(0).unwrap();
        page.note.strokes = (0..STROKES)
            .map(|i| Stroke {
                tool: Tool::Ballpoint,
                color: Rgba::BLACK,
                width: 60.0,
                layer: 0,
                points: (0..POINTS)
                    .map(|n| Point {
                        x: i as f32,
                        y: n as f32,
                        pressure: 0.5,
                        t: n as u32,
                    })
                    .collect(),
            })
            .collect();
    }
    let timed = |what: &str, work: &mut dyn FnMut()| {
        let begin = Instant::now();
        work();
        let took = begin.elapsed();
        println!("{what}: {took:?}");
        took
    };
    let mut out = Vec::new();
    let some: Vec<u32> = (0..1000).map(|i| i * 50).collect();
    let snapshot = timed("what one window's snapshot clones", &mut || {
        out.push(LiveEvent::Snapshot {
            snapshot: Arc::new(session.snapshot()),
        });
    });
    out.clear();
    let edit = delete(&some).checked().unwrap();
    let delete_time = timed("delete 1 000 strokes", &mut || {
        let revision = session.revision_for_test();
        session
            .edit_strokes(0, revision, edit.clone(), &mut out)
            .unwrap();
    });
    // Undo the way the hub does it: the copy is made before the lock is taken.
    let mut prepared = Some(Prepared::of_all(session.next_restored()));
    let undo_time = timed("undo them, the copy already made", &mut || {
        session.undo_edit(0, prepared.take(), &mut out).unwrap();
    });
    let recolour_all: Vec<u32> = (0..STROKES as u32).collect();
    let edit = recolour(&recolour_all, RED).checked().unwrap();
    let recolour_time = timed("recolour all of them", &mut || {
        let revision = session.revision_for_test();
        session
            .edit_strokes(0, revision, edit.clone(), &mut out)
            .unwrap();
    });
    let mut cleared = Vec::new();
    let clear_time = timed("clear the page", &mut || {
        session.command(
            LiveCommandKind::ClearPage,
            LiveButton::NewPage,
            0,
            &mut cleared,
        );
    });
    assert_eq!(session.snapshot().page.strokes.len(), 0);
    println!(
        "{STROKES} strokes of {POINTS} points: snapshot {snapshot:?}, delete {delete_time:?}, \
         undo {undo_time:?}, recolour {recolour_time:?}, clear {clear_time:?}"
    );
    // Far less than a snapshot for one window, itself one per window.
    assert!(
        delete_time < snapshot,
        "{delete_time:?} against {snapshot:?}"
    );
}

/// What a change of style costs under the hub's lock with 32 windows and viewers on a page of
/// 50 000 strokes, against what it cost when each had its own copy of the snapshot (one clone per
/// subscriber, two more per subscription). `cargo test -p ardoise large_page -- --nocapture`
/// prints the figures; what the test fails on is that the windows do not share one snapshot.
#[test]
fn a_snapshot_on_a_large_page_is_copied_once_however_many_windows_there_are() {
    const STROKES: usize = 50_000;
    const POINTS: usize = 100;
    const WINDOWS: usize = 32;

    /// Keeps which snapshots it was sent, by address.
    #[derive(Default)]
    struct Seen(Mutex<Vec<usize>>);

    impl BatchSink for Seen {
        fn send(&self, batch: LiveBatch) -> Result<(), String> {
            let mut seen = self.0.lock().unwrap();
            for event in &batch.events {
                if let LiveEvent::Snapshot { snapshot } = event {
                    seen.push(Arc::as_ptr(snapshot) as usize);
                }
            }
            Ok(())
        }
    }

    let (_dir, library) = library();
    let hub = LiveHub::new(HubConfig {
        flush_interval: Duration::from_millis(4),
        save_interval: Duration::from_secs(3600),
    });
    let _sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    hub.change_at_once(|session, _| {
        session.page_mut(0).unwrap().note.strokes = (0..STROKES)
            .map(|i| Stroke {
                tool: Tool::Ballpoint,
                color: Rgba::BLACK,
                width: 60.0,
                layer: 0,
                points: (0..POINTS)
                    .map(|n| Point {
                        x: i as f32,
                        y: n as f32,
                        pressure: 0.5,
                        t: n as u32,
                    })
                    .collect(),
            })
            .collect();
    });
    let windows: Vec<Arc<Seen>> = (0..WINDOWS).map(|_| Arc::default()).collect();
    for (n, window) in windows.iter().enumerate() {
        hub.subscribe(&format!("window{n}"), window.clone());
    }

    let snapshot = hub.snapshot();
    let begin = Instant::now();
    for _ in 0..WINDOWS {
        drop(snapshot.clone());
    }
    let before = begin.elapsed();
    let begin = Instant::now();
    hub.set_style(LiveStyle {
        color: RED,
        ..snapshot.style
    })
    .unwrap();
    let after = begin.elapsed();
    println!(
        "{STROKES} strokes of {POINTS} points, {WINDOWS} windows: a change of style held the lock \
         for {after:?}; one copy per window was {before:?}, not counting the snapshot taken"
    );

    wait_until("every window told", || {
        windows.iter().all(|w| w.0.lock().unwrap().len() == 2)
    });
    let last: Vec<usize> = windows
        .iter()
        .map(|w| *w.0.lock().unwrap().last().unwrap())
        .collect();
    assert!(last.iter().all(|address| *address == last[0]), "{last:?}");
    hub.stop().unwrap();
}

impl LiveSession {
    /// The revision, without cloning the page as `snapshot` does.
    fn revision_for_test(&self) -> u64 {
        self.pages()[self.current()].revision()
    }
}

// --- The computer's ink in the history (M14) -------------------------------------------------------

/// A delete of `indices` in the eraser's gesture `group`.
pub(crate) fn erase(indices: &[u32], group: u32) -> StrokesEdit {
    edit_json(json!({ "kind": "delete", "indices": indices, "group": group }))
}

/// The `strokesEdited` events of `out`.
fn edits_of(out: &[LiveEvent]) -> usize {
    out.iter()
        .filter(|e| matches!(e, LiveEvent::StrokesEdited { .. }))
        .count()
}

#[test]
fn a_computer_stroke_is_undone_and_redone_at_its_place_while_the_tablet_writes() {
    let mut session = with_strokes(2);
    let mut window = Follower::default();
    window.follow(&[LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }]);
    let mut out = Vec::new();
    session.computer_stroke(1, 5000.0, &mut out);
    write_to(&mut session, 7000, &mut out);
    assert_eq!(starts(&session), [1000.0, 2000.0, 5000.0, 7000.0]);
    let written = revision(&session);

    // Ctrl+Z: the computer's stroke goes, the tablet's stay, the one written after it included.
    window.follow(&out);
    out.clear();
    assert!(session.undo(&mut out));
    let [
        LiveEvent::StrokesEdited {
            removed,
            inserted,
            can_undo,
            can_redo,
            ..
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert_eq!(removed, &[2]);
    assert!(inserted.is_empty() && !*can_undo && *can_redo);
    assert_eq!(starts(&session), [1000.0, 2000.0, 7000.0]);
    assert_ne!(revision(&session), written, "a stroke left the list");

    // The tablet writes meanwhile: the redo stays. Ctrl+Y gives the stroke back at its place,
    // under what the tablet wrote since.
    write_to(&mut session, 8000, &mut out);
    assert!(session.snapshot().can_redo);
    assert!(session.redo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 5000.0, 7000.0, 8000.0]);
    let stroke = &session.pages()[0].note.strokes[2];
    assert_eq!((stroke.tool, stroke.points.len()), (Tool::FeltTip, 2));
    // The tablet's ink is never a step: undoing everything takes the computer's stroke only.
    while session.undo(&mut out) {}
    assert_eq!(starts(&session), [1000.0, 2000.0, 7000.0, 8000.0]);
    window.follow(&out);
    assert_eq!(window.strokes, session.pages()[0].note.strokes);
}

#[test]
fn a_computer_stroke_empties_the_redo_steps_the_tablet_does_not() {
    let mut session = with_strokes(3);
    let mut out = Vec::new();
    session.edit(delete(&[0]), &mut out).unwrap();
    session.undo(&mut out);
    write(&mut session, 7000);
    assert!(session.snapshot().can_redo);
    session.computer_stroke(1, 5000.0, &mut out);
    let Some(LiveEvent::History {
        can_undo, can_redo, ..
    }) = out.last()
    else {
        panic!("{out:?}");
    };
    assert!(*can_undo && !*can_redo);
    assert!(!session.snapshot().can_redo);
    assert!(!session.redo(&mut out));
    // A cancelled one is no step.
    session
        .computer_call(begin(2, 0, at_once(&[1.0])), T0, &mut out)
        .unwrap();
    session
        .computer_call(ComputerPenInput::Cancel { stroke: 2 }, T0, &mut out)
        .unwrap();
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0]);
}

#[test]
fn a_gesture_of_the_eraser_is_undone_and_redone_as_one() {
    let mut session = with_strokes(6);
    let mut out = Vec::new();
    // One gesture (group 7): three deletes as the eraser touches the strokes; then another
    // gesture (8), then a delete of the selection (no group).
    session.edit(erase(&[1], 7), &mut out).unwrap();
    session.edit(erase(&[2], 7), &mut out).unwrap();
    session.edit(erase(&[0, 1], 7), &mut out).unwrap();
    assert_eq!(starts(&session), [5000.0, 6000.0]);
    session.edit(erase(&[0], 8), &mut out).unwrap();
    session.edit(delete(&[0]), &mut out).unwrap();
    assert!(starts(&session).is_empty());
    let mut window = Follower::default();
    window.follow(&[LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }]);

    // Each undo takes one group, top down, one event per step.
    out.clear();
    assert!(session.undo(&mut out));
    assert_eq!((edits_of(&out), starts(&session)), (1, vec![6000.0]));
    window.follow(&out);
    out.clear();
    assert!(session.undo(&mut out));
    assert_eq!(
        (edits_of(&out), starts(&session)),
        (1, vec![5000.0, 6000.0])
    );
    window.follow(&out);
    out.clear();
    assert!(session.undo(&mut out));
    assert_eq!(edits_of(&out), 3);
    assert_eq!(
        starts(&session),
        [1000.0, 2000.0, 3000.0, 4000.0, 5000.0, 6000.0]
    );
    let Some(LiveEvent::StrokesEdited {
        can_undo, can_redo, ..
    }) = out.last()
    else {
        panic!("{out:?}");
    };
    assert!(!*can_undo && *can_redo);
    window.follow(&out);
    out.clear();
    assert!(!session.undo(&mut out));

    // The redo does the whole gesture again, in its order.
    assert!(session.redo(&mut out));
    assert_eq!(edits_of(&out), 3);
    assert_eq!(starts(&session), [5000.0, 6000.0]);
    assert!(session.redo(&mut out));
    assert!(session.redo(&mut out));
    assert!(!session.redo(&mut out));
    assert!(starts(&session).is_empty());
    window.follow(&out);
    assert_eq!(window.strokes, session.pages()[0].note.strokes);

    // A group that is no whole number is refused before anything changes.
    let refused = edit_json(json!({ "kind": "delete", "indices": [0], "group": 1.5 }))
        .checked()
        .unwrap_err();
    assert_eq!(
        (refused.clone(), refused.code()),
        (LiveEditError::BadGroup, "liveEditInvalid")
    );
    assert_eq!(erase(&[3, 1], 9).checked().unwrap().group, Some(9));
    assert_eq!(delete(&[3]).checked().unwrap().group, None);
}

#[test]
fn the_limits_count_groups_and_drop_whole_ones() {
    // One group more than kept, each of two deletes: the oldest goes whole.
    let groups = MAX_UNDO_STEPS as u32 + 1;
    let mut session = with_strokes(0);
    let mut out = Vec::new();
    {
        let page = session.page_mut(0).unwrap();
        page.note.strokes = (1..=2 * groups)
            .map(|i| Stroke {
                tool: Tool::Ballpoint,
                color: Rgba::BLACK,
                width: 60.0,
                layer: 0,
                points: vec![Point {
                    x: 1000.0 * i as f32,
                    y: 100.0,
                    pressure: 0.5,
                    t: i,
                }],
            })
            .collect();
    }
    for group in 0..groups {
        session.edit(erase(&[0], group), &mut out).unwrap();
        session.edit(erase(&[0], group), &mut out).unwrap();
    }
    assert!(starts(&session).is_empty());
    let mut undone = 0;
    while session.undo(&mut out) {
        undone += 1;
    }
    assert_eq!(undone, MAX_UNDO_STEPS);
    // The two strokes of the first gesture stay gone: never half a gesture back.
    assert_eq!(starts(&session).len(), 2 * MAX_UNDO_STEPS);
    assert_eq!(starts(&session)[0], 3000.0);

    // Memory: whole groups go, the last one stays whatever its size.
    let heavy = |n: usize| PlacedStroke {
        index: 0,
        stroke: Stroke {
            tool: Tool::Ballpoint,
            color: Rgba::BLACK,
            width: 60.0,
            layer: 0,
            points: vec![
                Point {
                    x: 1.0,
                    y: 2.0,
                    pressure: 0.5,
                    t: 0,
                };
                n
            ],
        },
    };
    let third = MAX_UNDO_BYTES / 3 / size_of::<Point>();
    let mut history = History::default();
    for group in 0..3 {
        history.record(UndoStep::removed(vec![heavy(third)], false, 0), Some(group));
        history.push_undo(UndoStep::removed(vec![heavy(third)], false, 0), Some(group));
        assert_eq!(history.undo_groups(), 1, "group {group}");
        assert!(history.stored_bytes() > MAX_UNDO_BYTES / 2);
    }
    let mut left = Vec::new();
    while let Some((_, group)) = history.pop_undo() {
        left.push(group);
    }
    assert_eq!(left, [Some(2), Some(2)]);
    assert_eq!((history.undo_groups(), history.stored_bytes()), (0, 0));
    // Alone, a group larger than the limit stays.
    for _ in 0..4 {
        history.push_undo(UndoStep::removed(vec![heavy(third)], false, 0), Some(5));
    }
    assert!(history.stored_bytes() > MAX_UNDO_BYTES);
    assert_eq!(history.undo_groups(), 1);
    // Steps without a group are each their own; the same number apart is two groups.
    history.clear();
    history.record(UndoStep::Added { indices: vec![0] }, None);
    history.record(UndoStep::Added { indices: vec![1] }, None);
    history.record(UndoStep::removed(Vec::new(), false, 0), Some(3));
    history.record(UndoStep::Added { indices: vec![2] }, None);
    history.record(UndoStep::removed(Vec::new(), false, 0), Some(3));
    assert_eq!(history.undo_groups(), 5);
}

/// A page of three strokes, the middle one on a hidden layer: a clearing takes the other two.
fn page_with_a_hidden_stroke() -> LiveSession {
    let mut session = with_strokes(3);
    let page = session.page_mut(0).unwrap();
    page.note.layers = vec![
        Layer {
            name: "Calque 1".into(),
            visible: true,
        },
        Layer {
            name: "Réponses".into(),
            visible: false,
        },
    ];
    page.note.strokes[1].layer = 1;
    session
}

#[test]
fn undoing_the_clearing_keeps_the_computer_s_strokes_written_since_and_their_steps() {
    let drawn = |session: &LiveSession| -> Vec<Stroke> {
        let page = &session.pages()[0];
        let drawn = |s: &&Stroke| crate::share::page::is_drawn(&page.note.layers, s);
        page.note.strokes.iter().filter(drawn).cloned().collect()
    };
    let mut session = page_with_a_hidden_stroke();
    let mut window = Follower::default();
    let mut viewer = Follower {
        viewer: true,
        ..Follower::default()
    };
    let mut out = vec![LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }];
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    assert_eq!(starts(&session), [2000.0], "the hidden stroke stays");
    // Within the offer: the tablet writes, the teacher corrects in red, the tablet again, red again.
    write_to(&mut session, 7000, &mut out);
    session.computer_stroke(1, 7100.0, &mut out);
    write_to(&mut session, 8000, &mut out);
    session.computer_stroke(2, 8100.0, &mut out);
    let written = revision(&session);

    let at = out.len();
    let prepared = Prepared::of_all(session.cleared_strokes());
    let source = prepared.copied()[0].points.as_ptr();
    assert!(session.restore_cleared_with(Some(prepared), &mut out));
    // One event: the cleared ink back under all of it, in its order; nothing else moved.
    assert_eq!(edits_of(&out[at..]), 1);
    let LiveEvent::StrokesEdited {
        removed,
        inserted,
        viewers,
        can_undo,
        can_redo,
        ..
    } = &out[at]
    else {
        panic!("{out:?}");
    };
    assert!(removed.is_empty());
    let places: Vec<u32> = inserted.iter().map(|placed| placed.index).collect();
    assert_eq!(places, [0, 2]);
    // A viewer has no hidden stroke: for it they go at 0 and 1.
    assert_eq!(
        viewers.as_deref().map(|v| v.inserted.clone()),
        Some(vec![Some(0), Some(1)])
    );
    assert!(*can_undo && !*can_redo);
    assert_eq!(
        starts(&session),
        [1000.0, 2000.0, 3000.0, 7000.0, 7100.0, 8000.0, 8100.0]
    );
    assert_ne!(revision(&session), written);
    // The copy made before the lock went in.
    assert_eq!(session.pages()[0].note.strokes[0].points.as_ptr(), source);

    // Ctrl+Z undoes the teacher's last stroke, Ctrl+Y gives it back at its place.
    assert!(session.undo(&mut out));
    assert_eq!(
        starts(&session),
        [1000.0, 2000.0, 3000.0, 7000.0, 7100.0, 8000.0]
    );
    assert!(session.redo(&mut out));
    assert_eq!(
        starts(&session),
        [1000.0, 2000.0, 3000.0, 7000.0, 7100.0, 8000.0, 8100.0]
    );
    // Then the first one; what the tablet wrote never goes.
    assert!(session.undo(&mut out));
    assert!(session.undo(&mut out));
    assert!(!session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0, 8000.0]);
    let tools: Vec<Tool> = session.pages()[0]
        .note
        .strokes
        .iter()
        .map(|s| s.tool)
        .collect();
    assert_eq!(tools, [Tool::Ballpoint; 5]);
    // Only once.
    assert!(!session.restore_cleared_with(None, &mut out));
    window.follow(&out);
    viewer.follow(&out);
    assert_eq!(window.strokes, session.pages()[0].note.strokes);
    assert_eq!(viewer.strokes, drawn(&session));
}

#[test]
fn undoing_the_clearing_keeps_an_eraser_s_gesture_done_since_undone_as_one() {
    let mut session = with_strokes(3);
    let mut out = Vec::new();
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    write(&mut session, 7000);
    write(&mut session, 7500);
    session.computer_stroke(1, 8000.0, &mut out);
    // One gesture of the eraser across the tablet's two strokes.
    session.edit(erase(&[0], 4), &mut out).unwrap();
    session.edit(erase(&[0], 4), &mut out).unwrap();
    assert_eq!(starts(&session), [8000.0]);
    out.clear();
    assert!(session.restore_cleared_with(None, &mut out));
    assert_eq!(edits_of(&out), 1);
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 8000.0]);
    // Ctrl+Z: the whole gesture comes back at its places, then the computer's stroke goes.
    out.clear();
    assert!(session.undo(&mut out));
    assert_eq!(edits_of(&out), 2);
    assert_eq!(
        starts(&session),
        [1000.0, 2000.0, 3000.0, 7000.0, 7500.0, 8000.0]
    );
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0, 7500.0]);
    assert!(!session.undo(&mut out));
    // And all of it again, in its order.
    while session.redo(&mut out) {}
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 8000.0]);
}

#[test]
fn undoing_the_clearing_finds_the_places_when_kept_ink_was_taken_out_since() {
    // [A H B]: the clearing takes A and B and keeps H (its layer hidden). Then H's layer is shown
    // and H deleted, the tablet and the computer write.
    let mut session = page_with_a_hidden_stroke();
    let mut out = Vec::new();
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    write(&mut session, 7000);
    session
        .layer_op(
            CheckedLayerOp::Visible {
                layer: 1,
                visible: true,
            },
            &mut out,
        )
        .unwrap();
    session.edit(delete(&[0]), &mut out).unwrap();
    session.computer_stroke(1, 8000.0, &mut out);
    assert_eq!(starts(&session), [7000.0, 8000.0]);
    let mut window = Follower::default();
    window.follow(&[LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }]);
    out.clear();
    assert!(session.restore_cleared_with(None, &mut out));
    assert_eq!(starts(&session), [1000.0, 3000.0, 7000.0, 8000.0]);
    // Undone step by step, back to the page before the clearing and what the tablet wrote since.
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 3000.0, 7000.0]);
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0]);
    assert_eq!(session.pages()[0].note.strokes[1].layer, 1);
    window.follow(&out);
    assert_eq!(window.strokes, session.pages()[0].note.strokes);
}

#[test]
fn after_a_merge_there_is_no_clearing_to_undo() {
    let mut session = with_strokes(2);
    let mut out = Vec::new();
    session.layer_op(CheckedLayerOp::Add, &mut out).unwrap();
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    session.computer_stroke(1, 5000.0, &mut out);
    session
        .layer_op(CheckedLayerOp::Merge { layer: 1 }, &mut out)
        .unwrap();
    let before = session.snapshot();
    out.clear();
    // Refused as any restore with nothing to give back: `false`, nothing changed.
    assert!(!session.restore_cleared_with(None, &mut out));
    assert!(out.is_empty());
    assert_eq!(session.snapshot(), before);
    assert_eq!(starts(&session), [5000.0]);
}

#[test]
fn a_redo_of_a_computer_stroke_uses_the_copy_made_before_the_lock() {
    let mut session = with_strokes(1);
    let mut out = Vec::new();
    session.computer_stroke(1, 5000.0, &mut out);
    assert!(session.undo(&mut out));
    // The undo of a stroke gives nothing back: nothing to copy.
    assert!(session.next_restored().is_empty());
    let prepared = Prepared::of_all(session.next_redone());
    let source = prepared.copied()[0].points.as_ptr();
    assert!(session.redo_edit(0, Some(prepared), &mut out).unwrap());
    assert_eq!(session.pages()[0].note.strokes[1].points.as_ptr(), source);
    assert_eq!(starts(&session), [1000.0, 5000.0]);
    assert!(session.next_redone().is_empty());
}

/// A page with two layers: the tablet's ink on layer 0, the computer's on layer 1.
fn two_layer_page() -> LiveSession {
    let mut session = with_strokes(2);
    let mut out = Vec::new();
    session.layer_op(CheckedLayerOp::Add, &mut out).unwrap();
    session.computer_stroke(1, 5000.0, &mut out);
    write(&mut session, 7000);
    session
}

#[test]
fn an_undo_may_give_back_or_take_a_stroke_of_a_layer_hidden_since_unseen_by_the_viewers() {
    let drawn = |session: &LiveSession| -> Vec<Stroke> {
        let page = &session.pages()[0];
        let drawn = |s: &&Stroke| crate::share::page::is_drawn(&page.note.layers, s);
        page.note.strokes.iter().filter(drawn).cloned().collect()
    };
    let hide = |session: &mut LiveSession, out: &mut Vec<LiveEvent>, visible: bool| {
        session
            .layer_op(CheckedLayerOp::Visible { layer: 1, visible }, out)
            .unwrap();
    };

    // The computer's stroke deleted, its layer hidden, then Ctrl+Z: it comes back hidden.
    let mut session = two_layer_page();
    let mut window = Follower::default();
    let mut viewer = Follower {
        viewer: true,
        ..Follower::default()
    };
    let mut out = vec![LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }];
    session.edit(delete(&[2]), &mut out).unwrap();
    hide(&mut session, &mut out, false);
    let at = out.len();
    assert!(session.undo(&mut out));
    let LiveEvent::StrokesEdited {
        inserted, viewers, ..
    } = &out[at]
    else {
        panic!("{out:?}");
    };
    assert_eq!(inserted[0].index, 2);
    assert_eq!(
        viewers.as_deref().map(|v| v.inserted.clone()),
        Some(vec![None]),
        "a viewer never gets it"
    );
    // Ctrl+Y takes it again: the viewers are told nothing of it.
    assert!(session.redo(&mut out));
    let LiveEvent::StrokesEdited {
        removed, viewers, ..
    } = &out[at + 1]
    else {
        panic!("{out:?}");
    };
    assert_eq!(removed, &[2]);
    assert_eq!(viewers.as_deref().map(|v| v.removed.len()), Some(0));
    window.follow(&out);
    viewer.follow(&out);
    assert_eq!(window.strokes, session.pages()[0].note.strokes);
    assert_eq!(viewer.strokes, drawn(&session));

    // The computer's stroke written, its layer hidden, then Ctrl+Z: it goes unseen; shown again,
    // the snapshot gives the viewers what shows.
    let mut session = two_layer_page();
    let mut viewer = Follower {
        viewer: true,
        ..Follower::default()
    };
    let mut out = vec![LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }];
    hide(&mut session, &mut out, false);
    // A recolour of the tablet's ink while it is hidden, then undone: numbered for the viewers.
    session.edit(recolour(&[0, 3], RED), &mut out).unwrap();
    assert!(session.undo(&mut out));
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 7000.0]);
    viewer.follow(&out);
    assert_eq!(viewer.strokes, drawn(&session));
    assert!(session.redo(&mut out));
    hide(&mut session, &mut out, true);
    viewer.follow(&out);
    assert_eq!(viewer.strokes, drawn(&session));
    assert_eq!(viewer.strokes.len(), 4);
}

#[test]
fn the_computer_s_ink_is_undone_through_the_hub_and_written() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 1000, 3);
    assert!(
        hub.computer_pen(begin(1, 0, at_once(&[5000.0, 5100.0])))
            .unwrap()
    );
    stroke(&mut sink, 2000, 3);
    assert!(hub.computer_pen(end(1, at_once(&[5200.0]))).unwrap());
    wait_until("the computer's stroke in the file", || {
        notes_in(&library)
            .first()
            .and_then(|path| crate::live::tests::stroke_count(&library, path))
            == Some(3)
    });
    // Begun before the tablet's second stroke, ended after it: it joins the list when it ends.
    assert_eq!(stroke_starts(&hub), [1000.0, 2000.0, 5000.0]);
    assert!(hub.snapshot().can_undo);
    assert!(hub.undo_edit(0).unwrap());
    assert_eq!(stroke_starts(&hub), [1000.0, 2000.0]);
    assert!(hub.redo_edit(0).unwrap());
    assert_eq!(stroke_starts(&hub), [1000.0, 2000.0, 5000.0]);

    // « Clear the page », the tablet and the computer write, « Undo the clearing »: both inks.
    hub.command(LiveCommandKind::ClearPage).unwrap();
    stroke(&mut sink, 7000, 3);
    assert!(hub.computer_pen(begin(2, 0, at_once(&[8000.0]))).unwrap());
    assert!(hub.computer_pen(end(2, Vec::new())).unwrap());
    assert!(hub.restore_cleared().unwrap());
    assert_eq!(
        stroke_starts(&hub),
        [1000.0, 2000.0, 5000.0, 7000.0, 8000.0]
    );
    let path = notes_in(&library)[0].clone();
    wait_until("both inks in the file", || {
        crate::live::tests::stroke_count(&library, &path) == Some(5)
    });
    // Ctrl+Z undoes the stroke written after the clearing; the clearing is gone from the history.
    assert!(hub.undo_edit(0).unwrap());
    assert_eq!(stroke_starts(&hub), [1000.0, 2000.0, 5000.0, 7000.0]);
    assert!(hub.redo_edit(0).unwrap());
    assert_eq!(
        stroke_starts(&hub),
        [1000.0, 2000.0, 5000.0, 7000.0, 8000.0]
    );
    assert!(!hub.restore_cleared().unwrap());
    let saved = hub.stop().unwrap();
    let written = library
        .read(std::path::Path::new(&saved[0]))
        .unwrap()
        .file
        .note;
    let starts: Vec<f32> = written.strokes.iter().map(|s| s.points[0].x).collect();
    assert_eq!(starts, [1000.0, 2000.0, 5000.0, 7000.0, 8000.0]);
    let tools: Vec<Tool> = written.strokes.iter().map(|s| s.tool).collect();
    assert_eq!(
        tools,
        [
            Tool::Ballpoint,
            Tool::Ballpoint,
            Tool::FeltTip,
            Tool::Ballpoint,
            Tool::FeltTip
        ]
    );
    wait_until("the events", || {
        window.has(|e| matches!(e, LiveEvent::History { .. }))
    });
    // A window that follows the events has the list of the page.
    let mut follower = Follower::default();
    follower.follow(&window.events());
    assert_eq!(follower.strokes, hub.snapshot().page.strokes);
}

// --- Moving and resizing the selection --------------------------------------------------------------

/// A move and resize of the strokes at `indices`: each point (x, y) becomes
/// (x·`scale` + `dx`, y·`scale` + `dy`).
pub(crate) fn transform(indices: &[u32], scale: f64, dx: f64, dy: f64) -> StrokesEdit {
    edit_json(json!({ "kind": "transform", "indices": indices, "scale": scale, "x": dx, "y": dy }))
}

/// What a move and resize makes of `stroke`, worked out apart: in `f64`, then stored in `f32`.
fn moved(stroke: &Stroke, scale: f64, dx: f64, dy: f64) -> Stroke {
    Stroke {
        width: (f64::from(stroke.width) * scale) as f32,
        points: stroke
            .points
            .iter()
            .map(|point| Point {
                x: (f64::from(point.x) * scale + dx) as f32,
                y: (f64::from(point.y) * scale + dy) as f32,
                ..*point
            })
            .collect(),
        ..stroke.clone()
    }
}

/// Every number of a stroke, bit for bit (`==` takes -0 for 0).
type StrokeBits = (u32, Vec<[u32; 4]>);

fn bits(strokes: &[Stroke]) -> Vec<StrokeBits> {
    strokes
        .iter()
        .map(|stroke| {
            let points = stroke
                .points
                .iter()
                .map(|p| [p.x.to_bits(), p.y.to_bits(), p.pressure.to_bits(), p.t])
                .collect();
            (stroke.width.to_bits(), points)
        })
        .collect()
}

fn page_strokes(session: &LiveSession) -> Vec<Stroke> {
    session.pages()[session.current()].note.strokes.clone()
}

#[test]
fn a_move_is_read_from_its_json_and_refused_as_a_whole_when_it_makes_no_sense() {
    let checked = transform(&[3, 1], 1.5, -20.0, 30.25).checked().unwrap();
    assert_eq!(checked.indices, [1, 3]);
    assert_eq!(checked.group, None);
    assert_eq!(
        checked.action,
        EditAction::Transform(StrokeTransform::checked(1.5, -20.0, 30.25).unwrap())
    );
    // Whole numbers, as JSON may have them; and the bounds themselves.
    let whole = json!({ "kind": "transform", "indices": [0], "scale": 2, "x": 0, "y": -5 });
    assert!(edit_json(whole).checked().is_ok());
    for (scale, dx, dy) in [
        (MIN_TRANSFORM_SCALE, 0.0, 0.0),
        (MAX_TRANSFORM_SCALE, 0.0, 0.0),
        (1.0, MAX_TRANSFORM_SHIFT, -MAX_TRANSFORM_SHIFT),
        (1.0, -MAX_TRANSFORM_SHIFT, MAX_TRANSFORM_SHIFT),
    ] {
        assert!(
            transform(&[0], scale, dx, dy).checked().is_ok(),
            "{scale} {dx} {dy}"
        );
    }

    let refused = |edit: StrokesEdit| edit.checked().unwrap_err();
    // A scale beyond either end: a frame dragged onto its opposite corner, or flipped.
    for scale in [0.0, -1.0, -0.5, 0.049_999, 20.000_01, 1e9] {
        assert_eq!(
            refused(transform(&[0], scale, 0.0, 0.0)),
            LiveEditError::BadTransform,
            "{scale}"
        );
    }
    // A shift beyond what a note holds, along either axis.
    assert_eq!(MAX_TRANSFORM_SHIFT, 1e9);
    for (dx, dy) in [
        (1e9 + 1.0, 0.0),
        (-1e9 - 1.0, 0.0),
        (0.0, 1e9 + 1.0),
        (0.0, -1e300),
    ] {
        assert_eq!(
            refused(transform(&[0], 1.0, dx, dy)),
            LiveEditError::BadTransform,
            "{dx} {dy}"
        );
    }
    // Not finite, as Rust has it...
    for (scale, x, y) in [
        (f64::NAN, 0.0, 0.0),
        (f64::INFINITY, 0.0, 0.0),
        (1.0, f64::NAN, 0.0),
        (1.0, 0.0, f64::NEG_INFINITY),
    ] {
        let edit = StrokesEdit::Transform {
            indices: vec![0.0],
            scale,
            x,
            y,
        };
        assert_eq!(refused(edit), LiveEditError::BadTransform);
    }
    // ... and as JSON brings it: `null`, what `JSON.stringify` makes of NaN and Infinity, gets the
    // coded refusal. A missing number is no edit at all.
    for field in ["scale", "x", "y"] {
        let mut value =
            json!({ "kind": "transform", "indices": [0], "scale": 1.5, "x": 1, "y": 2 });
        value[field] = Value::Null;
        let error = refused(edit_json(value.clone()));
        assert_eq!(
            (error.clone(), error.code()),
            (LiveEditError::BadTransform, "liveEditInvalid")
        );
        value.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<StrokesEdit>(value).is_err(),
            "{field}"
        );
    }
    assert!(serde_json::from_value::<StrokesEdit>(json!({ "kind": "transform" })).is_err());

    // The checks of every list.
    assert_eq!(refused(transform(&[], 2.0, 0.0, 0.0)), LiveEditError::Empty);
    let not_an_index =
        json!({ "kind": "transform", "indices": [0, 1.5], "scale": 2, "x": 0, "y": 0 });
    assert_eq!(refused(edit_json(not_an_index)), LiveEditError::NotAnIndex);
    assert_eq!(
        refused(transform(&[2, 0, 2], 2.0, 0.0, 0.0)),
        LiveEditError::Duplicate { index: 2 }
    );
    let too_many = StrokesEdit::Transform {
        indices: vec![0.0; MAX_EDIT_STROKES + 1],
        scale: 2.0,
        x: 0.0,
        y: 0.0,
    };
    assert_eq!(
        refused(too_many),
        LiveEditError::TooMany {
            count: MAX_EDIT_STROKES + 1
        }
    );

    // What depends on the page, refused as a whole: out of range, a stroke of a hidden layer, a
    // stale page or revision, a point taken beyond what a note holds.
    let mut session = hidden_layer_page();
    // [h a h b]: b reaches far to the right, as far as a note goes but for 64 units.
    session.page_mut(0).unwrap().note.strokes[3].points[1].x = 999_999_936.0;
    let strokes = page_strokes(&session);
    let version = session.pages()[0].version;
    let mut out = Vec::new();
    assert_eq!(
        session.edit(transform(&[1, 4], 2.0, 0.0, 0.0), &mut out),
        Err(LiveEditError::OutOfRange {
            index: 4,
            strokes: 4
        })
    );
    assert_eq!(
        session.edit(transform(&[1, 2], 2.0, 0.0, 0.0), &mut out),
        Err(LiveEditError::Hidden { index: 2 })
    );
    let now = revision(&session);
    let edit = transform(&[1], 2.0, 0.0, 0.0).checked().unwrap();
    assert_eq!(
        session.edit_strokes(0, now + 1, edit.clone(), &mut out),
        Err(LiveEditError::Stale)
    );
    assert_eq!(
        session.edit_strokes(1, now, edit, &mut out),
        Err(LiveEditError::Stale)
    );
    // Its numbers were fine, its result is not: the note's file could not store it. Stroke 1 would
    // have moved: nothing does.
    for (scale, dx) in [(1.0, 65.0), (2.0, 0.0)] {
        assert_eq!(
            session.edit(transform(&[1, 3], scale, dx, 0.0), &mut out),
            Err(LiveEditError::BadTransform)
        );
    }
    assert!(out.is_empty());
    assert_eq!(page_strokes(&session), strokes);
    assert_eq!(session.pages()[0].version, version);
    assert!(!session.snapshot().can_undo);
    // Up to the edge, it moves.
    assert!(
        session
            .edit(transform(&[1, 3], 1.0, 64.0, 0.0), &mut out)
            .is_ok()
    );

    // A width that would no longer be a number, likewise.
    let wide = Stroke {
        width: f32::MAX,
        ..strokes[1].clone()
    };
    let double = StrokeTransform::checked(2.0, 0.0, 0.0).unwrap();
    assert_eq!(double.apply(&wide), None);
    let half = StrokeTransform::checked(0.5, 0.0, 0.0).unwrap();
    assert_eq!(half.apply(&wide).map(|s| s.width), Some(f32::MAX / 2.0));
}

#[test]
fn a_resize_about_a_far_corner_of_a_long_page_is_not_refused() {
    // A stroke far down a long page (pages put end to end), made twenty times bigger about the
    // corner of its frame: the shift is that corner times (1 − 20), far more than any page, and
    // the points end up near where they were. Where they end up is what is checked.
    let mut session = with_strokes(1);
    for (i, point) in session.page_mut(0).unwrap().note.strokes[0]
        .points
        .iter_mut()
        .enumerate()
    {
        (point.x, point.y) = (59_990.0 + i as f32, 399_990.0);
    }
    let before = page_strokes(&session);
    let (scale, corner): (f64, (f64, f64)) = (20.0, (60_000.0, 400_000.0));
    let (dx, dy) = (corner.0 * (1.0 - scale), corner.1 * (1.0 - scale));
    assert!(dx.abs() > 1e6 && dy.abs() > 7e6);
    let mut out = Vec::new();
    session
        .edit(transform(&[0], scale, dx, dy), &mut out)
        .unwrap();
    let after = page_strokes(&session);
    assert_eq!(after[0], moved(&before[0], scale, dx, dy));
    assert_eq!(
        (after[0].points[0].x, after[0].points[0].y),
        (59_800.0, 399_800.0)
    );
    assert_eq!(after[0].width, before[0].width * 20.0);
}

#[test]
fn a_move_and_a_resize_change_the_points_and_the_width_and_nothing_else() {
    let mut session = with_strokes(3);
    let mut out = Vec::new();
    session.layer_op(CheckedLayerOp::Add, &mut out).unwrap();
    {
        // A stroke unlike the tablet's: another tool, colour, width and layer, varied pressures
        // and times, coordinates f32 holds only roughly.
        let stroke = &mut session.page_mut(0).unwrap().note.strokes[2];
        stroke.tool = Tool::Highlighter;
        stroke.color = BLUE;
        stroke.width = 123.5;
        stroke.layer = 1;
        stroke.points = (0..5)
            .map(|i| Point {
                x: 3000.0 + 0.1 * i as f32,
                y: 100.0 - 7.3 * i as f32,
                pressure: 0.2 * i as f32,
                t: 40 + 7 * i,
            })
            .collect();
    }
    let before = page_strokes(&session);
    let (revision_before, version) = (revision(&session), session.pages()[0].version);
    let mut window = Follower::default();
    window.follow(&[LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }]);
    out.clear();

    // One and a half times the size about the page's corner, then 10.25 right and 20.5 up; the
    // strokes in any order, the event gives them ascending.
    let (scale, dx, dy) = (1.5, 10.25, -20.5);
    let after = session
        .edit(transform(&[2, 0], scale, dx, dy), &mut out)
        .unwrap();
    let strokes = page_strokes(&session);
    for i in [0, 2] {
        let expected = moved(&before[i], scale, dx, dy);
        assert_eq!(
            bits(&strokes[i..=i]),
            bits(std::slice::from_ref(&expected)),
            "stroke {i}"
        );
        assert_eq!(strokes[i], expected);
        let kept = |s: &Stroke| (s.tool, s.color, s.layer, s.points.len());
        assert_eq!(kept(&strokes[i]), kept(&before[i]));
        for (point, was) in strokes[i].points.iter().zip(&before[i].points) {
            assert_eq!(
                (point.pressure.to_bits(), point.t),
                (was.pressure.to_bits(), was.t)
            );
        }
    }
    // By hand: the tablet's first stroke starts at (1000, 100), the other has width 123.5.
    assert_eq!(
        (strokes[0].points[0].x, strokes[0].points[0].y),
        (1510.25, 129.5)
    );
    assert_eq!(strokes[2].width, 185.25);
    assert_eq!(
        bits(&strokes[1..2]),
        bits(&before[1..2]),
        "a stroke not chosen"
    );
    assert_eq!(strokes[1], before[1]);

    // The event: those strokes leave and come back at the same places (the windows replace those
    // objects), so the revision moves on.
    let [
        LiveEvent::StrokesEdited {
            page_index,
            revision: told,
            removed,
            inserted,
            recoloured,
            can_undo,
            can_redo,
            viewers,
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert_eq!(
        (*page_index, *told, after),
        (0, revision_before + 1, revision_before + 1)
    );
    assert_eq!(after, revision(&session));
    assert_eq!(removed, &[0, 2]);
    let places: Vec<u32> = inserted.iter().map(|placed| placed.index).collect();
    assert_eq!(places, [0, 2]);
    assert_eq!(inserted[0].stroke, strokes[0]);
    assert_eq!(inserted[1].stroke, strokes[2]);
    assert!(recoloured.is_empty());
    assert!(*can_undo && !*can_redo);
    assert!(
        viewers.is_none(),
        "no hidden layer: the viewers are numbered alike"
    );
    assert!(session.pages()[0].version > version);
    assert!(session.pages()[0].needs_write());
    window.follow(&out);
    assert_eq!(window.strokes, page_strokes(&session));

    // A move alone keeps the width bit for bit.
    out.clear();
    let width = strokes[1].width;
    session
        .edit(transform(&[1], 1.0, -500.0, 250.0), &mut out)
        .unwrap();
    let strokes = page_strokes(&session);
    assert_eq!(strokes[1].width.to_bits(), width.to_bits());
    assert_eq!(
        (strokes[1].points[0].x, strokes[1].points[0].y),
        (1500.0, 350.0)
    );
    window.follow(&out);
    assert_eq!(window.strokes, strokes);
}

#[test]
fn a_move_that_moves_nothing_is_no_step() {
    let mut session = with_strokes(2);
    let (version, before) = (session.pages()[0].version, revision(&session));
    let mut out = Vec::new();
    for (scale, dx, dy) in [(1.0, 0.0, 0.0), (1.0, -0.0, -0.0)] {
        assert_eq!(
            session.edit(transform(&[0, 1], scale, dx, dy), &mut out),
            Ok(before)
        );
    }
    assert!(out.is_empty());
    assert_eq!(session.pages()[0].version, version);
    assert!(!session.snapshot().can_undo);
    // Still checked against the page.
    assert_eq!(
        session.edit(transform(&[2], 1.0, 0.0, 0.0), &mut out),
        Err(LiveEditError::OutOfRange {
            index: 2,
            strokes: 2
        })
    );
    // And the redo steps stay, as for any edit that changes nothing.
    session.edit(delete(&[0]), &mut out).unwrap();
    assert!(session.undo(&mut out));
    let now = revision(&session);
    assert_eq!(
        session.edit(transform(&[0], 1.0, 0.0, 0.0), &mut out),
        Ok(now)
    );
    assert!(session.snapshot().can_redo);
}

#[test]
fn undoing_and_redoing_a_move_give_back_the_strokes_bit_for_bit() {
    let mut session = with_strokes(4);
    let original = page_strokes(&session);
    let mut window = Follower::default();
    window.follow(&[LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }]);
    let mut out = Vec::new();
    // A third of the size and a shift f32 cannot hold: moving back would not give the points back,
    // only the strokes kept do.
    let mut seen = vec![revision(&session)];
    session
        .edit(transform(&[3, 1], 1.0 / 3.0, 0.1, 0.7), &mut out)
        .unwrap();
    seen.push(revision(&session));
    let moved_strokes = page_strokes(&session);
    assert_ne!(bits(&moved_strokes), bits(&original));
    window.follow(&out);

    out.clear();
    assert!(session.undo(&mut out));
    seen.push(revision(&session));
    assert_eq!(bits(&page_strokes(&session)), bits(&original));
    assert_eq!(page_strokes(&session), original);
    let [
        LiveEvent::StrokesEdited {
            revision: told,
            removed,
            inserted,
            recoloured,
            can_undo,
            can_redo,
            viewers,
            ..
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert_eq!(*told, revision(&session));
    assert_eq!(removed, &[1, 3]);
    let places: Vec<u32> = inserted.iter().map(|placed| placed.index).collect();
    assert_eq!(places, [1, 3]);
    let back: Vec<Stroke> = inserted
        .iter()
        .map(|placed| placed.stroke.clone())
        .collect();
    assert_eq!(
        bits(&back),
        bits(&[original[1].clone(), original[3].clone()])
    );
    assert!(recoloured.is_empty() && viewers.is_none());
    assert!(!*can_undo && *can_redo);
    window.follow(&out);

    out.clear();
    assert!(session.redo(&mut out));
    seen.push(revision(&session));
    assert_eq!(bits(&page_strokes(&session)), bits(&moved_strokes));
    let [
        LiveEvent::StrokesEdited {
            revision: told,
            removed,
            inserted,
            can_undo,
            can_redo,
            ..
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert_eq!(*told, revision(&session));
    assert_eq!(removed, &[1, 3]);
    assert_eq!(inserted[0].index, 1);
    assert_eq!(inserted[1].stroke, moved_strokes[3]);
    assert!(*can_undo && !*can_redo);
    window.follow(&out);
    assert_eq!(window.strokes, page_strokes(&session));
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 4, "a revision is never given twice");

    // Moves of the same stroke one after the other come off one at a time.
    out.clear();
    session
        .edit(transform(&[0], 2.0, 0.0, 0.0), &mut out)
        .unwrap();
    session
        .edit(transform(&[0], 1.0, 5.0, 0.0), &mut out)
        .unwrap();
    assert_eq!(starts(&session)[0], 2005.0);
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session)[0], 2000.0);
    assert!(session.undo(&mut out));
    assert!(session.undo(&mut out));
    assert_eq!(bits(&page_strokes(&session)), bits(&original));
    assert!(!session.undo(&mut out));
    while session.redo(&mut out) {}
    assert_eq!(starts(&session)[0], 2005.0);
    window.follow(&out);
    assert_eq!(window.strokes, page_strokes(&session));
}

#[test]
fn a_stroke_written_between_a_move_and_its_undo_stays_after_it_untouched() {
    let mut session = with_strokes(3);
    let original = page_strokes(&session);
    let mut out = Vec::new();
    session
        .edit(transform(&[0, 1], 0.5, 100.0, 0.0), &mut out)
        .unwrap();
    write(&mut session, 7000);
    let written = page_strokes(&session)[3].clone();
    assert_eq!(starts(&session), [600.0, 1100.0, 3000.0, 7000.0]);
    assert!(session.undo(&mut out));
    assert_eq!(page_strokes(&session)[..3], original[..]);
    assert_eq!(
        bits(&page_strokes(&session)[3..]),
        bits(std::slice::from_ref(&written))
    );
    // Written between the undo and the redo: the redo moves the same strokes, and only them.
    write(&mut session, 8000);
    assert!(session.redo(&mut out));
    assert_eq!(starts(&session), [600.0, 1100.0, 3000.0, 7000.0, 8000.0]);
    assert_eq!(page_strokes(&session)[3], written);

    // Among deletes, the tablet writing in between: each step comes off at its own places.
    session.edit(delete(&[0]), &mut out).unwrap();
    write(&mut session, 9000);
    session
        .edit(transform(&[1, 4], 1.0, 1.0, 0.0), &mut out)
        .unwrap();
    session.edit(delete(&[0]), &mut out).unwrap();
    write(&mut session, 9500);
    assert_eq!(starts(&session), [3001.0, 7000.0, 8000.0, 9001.0, 9500.0]);
    assert!(session.undo(&mut out));
    assert_eq!(
        starts(&session),
        [1100.0, 3001.0, 7000.0, 8000.0, 9001.0, 9500.0]
    );
    assert!(session.undo(&mut out));
    assert_eq!(
        starts(&session),
        [1100.0, 3000.0, 7000.0, 8000.0, 9000.0, 9500.0]
    );
    assert!(session.undo(&mut out));
    assert!(session.undo(&mut out));
    assert_eq!(
        starts(&session),
        [1000.0, 2000.0, 3000.0, 7000.0, 8000.0, 9000.0, 9500.0]
    );
    assert_eq!(page_strokes(&session)[..3], original[..]);
    assert!(!session.undo(&mut out));
}

#[test]
fn on_a_page_with_a_hidden_layer_a_move_is_told_to_a_viewer_in_its_own_numbering() {
    let drawn = |session: &LiveSession| -> Vec<Stroke> {
        let page = &session.pages()[0];
        let drawn = |s: &&Stroke| crate::share::page::is_drawn(&page.note.layers, s);
        page.note.strokes.iter().filter(drawn).cloned().collect()
    };
    let followers = |session: &LiveSession| {
        let snapshot = [LiveEvent::Snapshot {
            snapshot: Arc::new(session.snapshot()),
        }];
        let mut window = Follower::default();
        let mut viewer = Follower {
            viewer: true,
            ..Follower::default()
        };
        window.follow(&snapshot);
        viewer.follow(&snapshot);
        (window, viewer)
    };

    // [h a h b] for the page, [a b] for the viewer.
    let mut session = hidden_layer_page();
    let (mut window, mut viewer) = followers(&session);
    let mut out = Vec::new();
    session
        .edit(transform(&[3, 1], 2.0, -100.0, 0.0), &mut out)
        .unwrap();
    let [
        LiveEvent::StrokesEdited {
            removed,
            inserted,
            viewers,
            ..
        },
    ] = &out[..]
    else {
        panic!("{out:?}");
    };
    assert_eq!(removed, &[1, 3]);
    let places: Vec<u32> = inserted.iter().map(|placed| placed.index).collect();
    assert_eq!(places, [1, 3]);
    assert_eq!(
        viewers.as_deref(),
        Some(&ViewerIndices {
            removed: vec![0, 1],
            inserted: vec![Some(0), Some(1)],
            recoloured: Vec::new(),
        })
    );
    window.follow(&out);
    viewer.follow(&out);
    assert_eq!(window.strokes, page_strokes(&session));
    assert_eq!(viewer.strokes, drawn(&session));
    assert_eq!(
        session.edit(transform(&[0], 2.0, 0.0, 0.0), &mut out),
        Err(LiveEditError::Hidden { index: 0 }),
        "a hidden stroke is never moved"
    );

    // Whatever comes next stays right: undo, the tablet (on the hidden layer here), a delete,
    // another move, redo.
    type Step<'a> = &'a dyn Fn(&mut LiveSession, &mut Vec<LiveEvent>);
    let steps: [Step; 5] = [
        &|s, out| assert!(s.undo(out)),
        &|s, out| {
            write_to(s, 9000, out);
            assert!(s.redo(out));
        },
        &|s, out| {
            s.edit(delete(&[1]), out).unwrap();
            s.edit(transform(&[2], 0.5, 0.0, 0.0), out).unwrap();
        },
        &|s, out| {
            assert!(s.undo(out));
            assert!(s.undo(out));
        },
        &|s, out| {
            assert!(s.redo(out));
            assert!(s.redo(out));
        },
    ];
    for step in steps {
        out.clear();
        step(&mut session, &mut out);
        window.follow(&out);
        viewer.follow(&out);
        assert_eq!(window.strokes, page_strokes(&session));
        assert_eq!(viewer.strokes, drawn(&session));
    }

    // A move of the computer's stroke undone and redone after its layer was hidden: the viewers
    // are told of nothing (it is not in their list), and get it as it is once the layer shows.
    let hide = |session: &mut LiveSession, out: &mut Vec<LiveEvent>, visible: bool| {
        session
            .layer_op(CheckedLayerOp::Visible { layer: 1, visible }, out)
            .unwrap();
    };
    let mut session = two_layer_page();
    let (mut window, mut viewer) = followers(&session);
    let mut out = Vec::new();
    session
        .edit(transform(&[2], 1.0, 50.0, 0.0), &mut out)
        .unwrap();
    hide(&mut session, &mut out, false);
    let at = out.len();
    assert!(session.undo(&mut out));
    assert!(session.redo(&mut out));
    assert_eq!(out.len(), at + 2);
    for event in &out[at..] {
        let LiveEvent::StrokesEdited {
            removed,
            inserted,
            viewers,
            ..
        } = event
        else {
            panic!("{out:?}");
        };
        assert_eq!(removed, &[2]);
        assert_eq!(inserted[0].index, 2);
        assert_eq!(
            viewers.as_deref(),
            Some(&ViewerIndices {
                removed: Vec::new(),
                inserted: vec![None],
                recoloured: Vec::new(),
            })
        );
    }
    window.follow(&out);
    viewer.follow(&out);
    assert_eq!(window.strokes, page_strokes(&session));
    assert_eq!(viewer.strokes, drawn(&session));
    out.clear();
    hide(&mut session, &mut out, true);
    viewer.follow(&out);
    assert_eq!(viewer.strokes, drawn(&session));
    assert_eq!(viewer.strokes.len(), 4);
    assert_eq!(starts(&session)[2], 5050.0);
}

#[test]
fn undoing_the_clearing_after_a_move_keeps_the_move_and_its_step() {
    let mut session = with_strokes(3);
    let mut out = Vec::new();
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    write(&mut session, 7000);
    write(&mut session, 7500);
    session
        .edit(transform(&[1], 1.0, 100.0, 0.0), &mut out)
        .unwrap();
    assert_eq!(starts(&session), [7000.0, 7600.0]);
    let mut window = Follower::default();
    window.follow(&[LiveEvent::Snapshot {
        snapshot: Arc::new(session.snapshot()),
    }]);
    out.clear();
    assert!(session.restore_cleared_with(None, &mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0, 7600.0]);
    // Ctrl+Z undoes the move at its place, moved for the strokes back; Ctrl+Y does it again.
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0, 7500.0]);
    assert!(session.redo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0, 7600.0]);
    assert!(session.undo(&mut out));
    assert!(!session.undo(&mut out), "the clearing left the history");
    window.follow(&out);
    assert_eq!(window.strokes, page_strokes(&session));

    // [A H B]: the clearing keeps H (its layer hidden); H's layer shown since and H moved, then the
    // clearing undone. The move's place is H's among the strokes back.
    let mut session = page_with_a_hidden_stroke();
    let h = page_strokes(&session)[1].clone();
    session.command(LiveCommandKind::ClearPage, LiveButton::NewPage, 0, &mut out);
    write(&mut session, 7000);
    session
        .layer_op(
            CheckedLayerOp::Visible {
                layer: 1,
                visible: true,
            },
            &mut out,
        )
        .unwrap();
    session
        .edit(transform(&[0], 2.0, 0.0, 0.0), &mut out)
        .unwrap();
    assert_eq!(starts(&session), [4000.0, 7000.0]);
    assert!(session.restore_cleared_with(None, &mut out));
    assert_eq!(starts(&session), [1000.0, 4000.0, 3000.0, 7000.0]);
    assert!(session.undo(&mut out));
    assert_eq!(starts(&session), [1000.0, 2000.0, 3000.0, 7000.0]);
    assert_eq!(page_strokes(&session)[1], h);
}

#[test]
fn a_turned_page_turns_what_a_move_keeps_to_give_back() {
    let edit = || transform(&[0, 2], 0.5, 300.0, -40.0);
    // The same page never moved, and moved and never undone.
    let mut session = with_strokes(3);
    let mut twin = with_strokes(3);
    let mut moved_twin = with_strokes(3);
    let mut out = Vec::new();
    session.edit(edit(), &mut out).unwrap();
    moved_twin.edit(edit(), &mut out).unwrap();
    let turn = |sessions: [&mut LiveSession; 3], orientation: Orientation| {
        for session in sessions {
            session.reorient(29_700, 21_600, orientation, &mut Vec::new());
        }
    };
    for orientation in [Orientation::PortraitLeft, Orientation::LandscapeFlipped] {
        turn([&mut session, &mut twin, &mut moved_twin], orientation);
    }
    // On the undo stack: its undo gives the strokes back where they would be had they not moved.
    assert!(session.undo(&mut out));
    assert_eq!(bits(&page_strokes(&session)), bits(&page_strokes(&twin)));
    assert_eq!(page_strokes(&session), page_strokes(&twin));
    // On the redo stack: its redo puts them where the move put them, however the page is held.
    turn(
        [&mut session, &mut twin, &mut moved_twin],
        Orientation::PortraitRight,
    );
    assert!(session.redo(&mut out));
    assert_eq!(
        bits(&page_strokes(&session)),
        bits(&page_strokes(&moved_twin))
    );
    assert!(session.undo(&mut out));
    assert_eq!(bits(&page_strokes(&session)), bits(&page_strokes(&twin)));
}

#[test]
fn a_move_is_counted_in_the_memory_of_the_history_and_dropped_by_its_limits() {
    // More moves than steps kept: the oldest go, the others still undo right.
    let mut session = with_strokes(1);
    let mut out = Vec::new();
    for _ in 0..MAX_UNDO_STEPS + 20 {
        session
            .edit(transform(&[0], 1.0, 1.0, 0.0), &mut out)
            .unwrap();
    }
    assert_eq!(starts(&session), [1000.0 + (MAX_UNDO_STEPS + 20) as f32]);
    let mut undone = 0;
    while session.undo(&mut out) {
        undone += 1;
    }
    assert_eq!(undone, MAX_UNDO_STEPS);
    assert_eq!(starts(&session), [1020.0], "as the first step kept left it");

    // The memory a move keeps: the strokes as they were.
    let heavy = |n: usize| PlacedStroke {
        index: 0,
        stroke: Stroke {
            tool: Tool::Ballpoint,
            color: Rgba::BLACK,
            width: 60.0,
            layer: 0,
            points: vec![
                Point {
                    x: 1.0,
                    y: 2.0,
                    pressure: 0.5,
                    t: 0,
                };
                n
            ],
        },
    };
    let size = |n: usize| size_of::<PlacedStroke>() + n * size_of::<Point>();
    let mut history = History::default();
    history.record(UndoStep::replaced(vec![heavy(1000), heavy(10)]), None);
    assert_eq!(history.stored_bytes(), size(1000) + size(10));
    // Four quarters of the limit, and a little more: the oldest go, the small one first.
    let quarter = MAX_UNDO_BYTES / 4 / size_of::<Point>();
    for _ in 0..4 {
        history.record(UndoStep::replaced(vec![heavy(quarter)]), None);
    }
    assert_eq!(history.undo_groups(), 3);
    assert_eq!(history.stored_bytes(), 3 * size(quarter));
    // An undone move leaves the count; its redo step is not counted, as no redo step is.
    let Some((UndoStep::Replaced { strokes, .. }, None)) = history.pop_undo() else {
        panic!("a move");
    };
    assert_eq!(strokes.len(), 1);
    assert_eq!(history.stored_bytes(), 2 * size(quarter));
    history.push_redo(super::RedoStep::Replace { strokes }, None);
    assert_eq!(history.stored_bytes(), 2 * size(quarter));
    // Alone, a move larger than the limit stays: it holds no more than the page held.
    history.clear();
    history.record(
        UndoStep::replaced(vec![heavy(MAX_UNDO_BYTES / size_of::<Point>() + 1)]),
        None,
    );
    assert_eq!(history.undo_groups(), 1);
    assert!(history.stored_bytes() > MAX_UNDO_BYTES);

    // In a session: moves of a heavy stroke, more than the memory kept.
    let mut session = with_strokes(0);
    session
        .page_mut(0)
        .unwrap()
        .note
        .strokes
        .push(heavy(quarter).stroke);
    for _ in 0..6 {
        session
            .edit(transform(&[0], 1.0, 1.0, 0.0), &mut out)
            .unwrap();
    }
    assert_eq!(starts(&session), [7.0]);
    let mut undone = 0;
    while session.undo(&mut out) {
        undone += 1;
    }
    assert_eq!(undone, 3);
    assert_eq!(starts(&session), [4.0]);
}

#[test]
fn the_undo_and_redo_of_a_move_use_the_copy_made_before_the_lock() {
    let mut session = with_strokes(3);
    let original = page_strokes(&session);
    let mut out = Vec::new();
    session
        .edit(transform(&[1], 2.0, 0.0, 0.0), &mut out)
        .unwrap();
    let moved_stroke = page_strokes(&session)[1].clone();
    let prepared = Prepared::of_all(session.next_restored());
    assert_eq!(prepared.copied(), [&original[1]]);
    let source = prepared.copied()[0].points.as_ptr();
    assert_eq!(session.undo_edit(0, Some(prepared), &mut out), Ok(true));
    assert_eq!(session.pages()[0].note.strokes[1].points.as_ptr(), source);
    assert_eq!(page_strokes(&session), original);
    // Its redo, likewise.
    assert!(session.next_restored().is_empty());
    let prepared = Prepared::of_all(session.next_redone());
    assert_eq!(prepared.copied(), [&moved_stroke]);
    let source = prepared.copied()[0].points.as_ptr();
    assert_eq!(session.redo_edit(0, Some(prepared), &mut out), Ok(true));
    assert_eq!(session.pages()[0].note.strokes[1].points.as_ptr(), source);
    assert_eq!(page_strokes(&session)[1], moved_stroke);
    assert!(session.next_redone().is_empty());

    // Another command got in between: the strokes that come back are the right ones all the same.
    let old = Prepared::of_all(session.next_restored());
    session
        .edit(transform(&[1], 1.0, 3.0, 0.0), &mut out)
        .unwrap();
    assert_eq!(session.undo_edit(0, Some(old), &mut out), Ok(true));
    assert_eq!(page_strokes(&session)[1], moved_stroke);
}

#[test]
fn the_json_of_a_move_is_what_live_ts_reads() {
    let mut session = with_strokes(2);
    let before = page_strokes(&session);
    let mut out = Vec::new();
    session
        .edit(transform(&[1], 2.0, 10.0, -10.0), &mut out)
        .unwrap();
    let moved_stroke = page_strokes(&session)[1].clone();
    session.undo(&mut out);
    let revision = session.snapshot().revision;
    let json: Vec<Value> = out
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .collect();
    assert_eq!(
        json[0],
        json!({
            "type": "strokesEdited",
            "pageIndex": 0,
            "revision": revision - 1,
            "removed": [1],
            "inserted": [{ "index": 1, "stroke": serde_json::to_value(&moved_stroke).unwrap() }],
            "recoloured": [],
            "canUndo": true,
            "canRedo": false,
        })
    );
    assert_eq!(json[0]["inserted"][0]["stroke"]["points"][0]["x"], 4010.0);
    assert_eq!(
        json[0]["inserted"][0]["stroke"]["width"],
        json!(f64::from(before[1].width) * 2.0)
    );
    assert_eq!(
        json[1],
        json!({
            "type": "strokesEdited",
            "pageIndex": 0,
            "revision": revision,
            "removed": [1],
            "inserted": [{ "index": 1, "stroke": serde_json::to_value(&before[1]).unwrap() }],
            "recoloured": [],
            "canUndo": false,
            "canRedo": true,
        })
    );
}

#[test]
fn a_move_through_the_hub_reaches_the_windows_and_the_file() {
    let (_dir, library) = library();
    let hub = LiveHub::new(config());
    let window = Arc::new(Window::default());
    hub.subscribe("main", window.clone());
    let mut sink = start(&hub, options(&library, fixed(LiveButton::NewPage)));
    stroke(&mut sink, 1000, 3);
    stroke(&mut sink, 2000, 3);
    wait_until("the note", || !notes_in(&library).is_empty());
    let path = notes_in(&library)[0].clone();
    wait_until("both strokes on disk", || {
        crate::live::tests::stroke_count(&library, &path) == Some(2)
    });
    let first_y_on_disk = || {
        library
            .read(&path)
            .ok()
            .and_then(|loaded| Some(loaded.file.note.strokes.first()?.points[0].y))
    };
    let near = |a: Option<f32>, b: f32| a.is_some_and(|a| (a - b).abs() < 0.01);
    let y = hub.snapshot().page.strokes[0].points[0].y;

    let (page, revision) = at(&hub);
    let code = |error: LiveError| error.command_error().parts().0;
    // Nothing to do with the page: refused before the lock.
    assert_eq!(
        code(
            hub.edit_strokes(page, revision, transform(&[0], 0.0, 0.0, 0.0))
                .unwrap_err()
        ),
        "liveEditInvalid"
    );
    let after = hub
        .edit_strokes(page, revision, transform(&[0], 1.0, 0.0, 500.0))
        .unwrap();
    assert_eq!(after, revision + 1);
    assert_eq!(at(&hub).1, after);
    // The selection's revision is gone: what was chosen before has to be chosen again.
    assert_eq!(
        code(hub.edit_strokes(page, revision, delete(&[0])).unwrap_err()),
        "liveEditStale"
    );
    assert_eq!(hub.snapshot().page.strokes[0].points[0].y, y + 500.0);
    wait_until("the move on disk", || near(first_y_on_disk(), y + 500.0));
    assert!(hub.undo_edit(page).unwrap());
    wait_until("the undo on disk", || near(first_y_on_disk(), y));
    assert!(hub.redo_edit(page).unwrap());
    assert!(!hub.redo_edit(page).unwrap());
    wait_until("the events", || {
        window
            .events()
            .iter()
            .filter(|e| matches!(e, LiveEvent::StrokesEdited { .. }))
            .count()
            == 3
    });
    let mut follower = Follower::default();
    follower.follow(&window.events());
    assert_eq!(follower.strokes, hub.snapshot().page.strokes);
    hub.stop().unwrap();
    assert!(near(first_y_on_disk(), y + 500.0));
    assert_eq!(notes_in(&library).len(), 1);
}
