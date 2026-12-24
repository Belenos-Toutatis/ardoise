<script lang="ts" module>
  /** The id of the next stroke in progress (`oninprogress`): unique for the app's life, whatever canvas draws it. */
  let nextStrokeId = 1;
</script>

<script lang="ts">
  /**
   * The page: an SVG whose `viewBox` is the visible part of the page in device units, the
   * rendered background as an `<image>`, then one non-zero filled path per visible stroke in
   * drawing order (outlines cached per stroke object). Handles drawing, erasing, selecting (a rectangle or a lasso, by
   * the selection tool's way, `selectPrefs.way`; the pen's barrel button always draws a lasso), moving
   * and resizing the selection, manual crop, zoom (wheel at the cursor) and pan (middle button,
   * Space + drag, or the pan tool). A drag shows transient state and reports one change at the end.
   *
   * Pen and touch (docs/design/interface.md, "M8: pen and touch"): the back of the pen erases
   * whatever the tool, the pen's barrel button draws a lasso, a finger pans (two fingers pinch,
   * a double tap fits the page) unless "Draw with a finger" is on, and a finger is ignored while
   * a pen is in contact or hovering.
   *
   * Shape tools (docs/design/shape-tools.md): with the line, rectangle or ellipse tool a drag shows the shape between its
   * two ends, as it will be drawn (`lib/editor/shape-tools.ts`, the toggles in `shapePrefs`, Shift and Alt inverting two
   * of them while held), and one ordinary stroke is added when the pointer is let go; Escape drops it
   * (`cancelGesture`).
   *
   * M17 (docs/design/paper-projection-narration.md §2.6, §3.2): while a writing recording runs, a stroke takes its
   * times from `strokeClock` (the sound's clock); otherwise it goes after the note's ink and the end of a note-time
   * narration (`nextStrokeBase`). The stroke in progress is told to `oninprogress` (the projection streams it), what
   * the canvas shows of the page to `onvisible`, and the projected area is drawn as a dashed frame (`projected`).
   *
   * Page objects (docs/design/page-objects.md): text frames are drawn with their layer, after its strokes
   * (`drawItems`), from the glyphs of `ardoise-text` (`ink.text`), placed by their transform. The lasso and a click
   * take them with the strokes (a frame whose centre is in the lasso; a click on its box, above the strokes of its
   * layer), and a move or a resize carries them. With the text tool, a tap on the page (a pen, the mouse or a finger)
   * asks for a new frame there, or to type in the frame under it (`ontext`); a double click on a frame with the
   * selection tool asks the same. The frame being typed (`editing`) gets its field (`TextField`) over it.
   *
   * Equations (docs/design/equations.md) are drawn the same way, from the drawing they store. With the equation tool,
   * a tap asks for a new equation there or to rewrite the one under it (`onequation`), a double click on one with the
   * selection tool too; the editor's panel for it (`equationPanel`) is put next to `equationAnchor`.
   * Bookmarks (SPEC §4.4 « Signets ») are drawn like frames, from the glyphs of `ink.text` (a flag, a chip and the label
   * in Andika, `bookmarkLook`), in their layer's place but whatever that layer shows; they are the editor's only (the
   * exports, the replay and the projection never see them). A tap with the bookmark tool asks for a new one there or to
   * edit the one under it (`onbookmark`), a double click with the selection tool edits the one under it; the one being
   * typed (`bookmarkEditing`) gets its field (`BookmarkField`).
   */
  import { untrack, type Snippet } from 'svelte';
  import { api } from '../../lib/api';
  import { isTextField } from '../../lib/browser-guard';
  import { menuOrigin, type Point } from '../../lib/context-menu';
  import {
    applyAffine,
    boundsOfPoints,
    intersection,
    rectFromCorners,
    svgMatrix,
    type Affine,
    type Rect,
    type Vec,
  } from '../../lib/editor/geometry';
  import { drawingOrder, hitStroke, onLayer, selectInLasso } from '../../lib/editor/hit';
  import {
    bookmarkAt,
    bookmarkLabelPath,
    bookmarkLook,
    contentPoint,
    drawItems,
    equationAt,
    hitObject,
    objectBounds,
    objectCentre,
    objectTransform,
    objectsInLasso,
    objectsOf,
    replaceObject,
    rewrapped,
    textAt,
    textStyle,
    wrapHandles,
    type BookmarkLook,
  } from '../../lib/editor/objects';
  import { offsetAt } from '../../lib/text';
  import BookmarkField from './BookmarkField.svelte';
  import TextField from './TextField.svelte';
  import {
    PenPresence,
    TouchGestures,
    barrelHeld,
    inkPressure,
    pinchView,
    pointerKind,
    type TouchAction,
  } from '../../lib/gestures';
  import {
    CLICK_PX,
    GRAB_TOLERANCE,
    MAX_SCALE as MAX_RESIZE,
    corners,
    grabAt as grabOnFrame,
    isNoTransform,
    moveTransform,
    resizeFactor,
    scaleTransform,
    toAffine,
    type PageTransform,
  } from '../../lib/selection-grab';
  import { touchPrefs } from '../../lib/touch-prefs.svelte';
  import { selectPrefs } from '../../lib/select-prefs.svelte';
  import { placedImage } from '../../lib/editor/image';
  import { MIN_CROP } from '../../lib/editor/ops';
  import type { SplitPreview } from '../../lib/editor/split';
  import {
    addStroke,
    canDraw,
    crop,
    erase,
    hasSelection,
    inksNewStrokes,
    objectSelection,
    select,
    selectionBounds,
    transformSelection,
    type Doc,
    type ToolSettings,
  } from '../../lib/editor/state';
  import {
    backgroundWidth,
    fitView,
    fitWidthView,
    MAX_SCALE,
    panBy,
    pageToScreen,
    screenToPage,
    visibleRect,
    zoomAt,
    type View,
    type Viewport,
  } from '../../lib/editor/view';
  import { shapePrefs } from '../../lib/editor/shape-prefs.svelte';
  import {
    MIN_SHAPE_MS,
    buildShapeStroke,
    effectiveToggles,
    shapeDuration,
    type ShapeKind,
    type SnapGrid,
  } from '../../lib/editor/shape-tools';
  import { nextStrokeBase, type StrokeClock } from '../../lib/editor/writing-clock';
  import { t } from '../../lib/i18n.svelte';
  import type { Ink, InkPoint } from '../../lib/ink';
  import { groundOf, inkColor, pictureTone, strokeInk, zoneAt, type InkGround, type Rgb } from '../../lib/ink-ground';
  import { toolOpacity } from '../../lib/live-render';
  import {
    MAX_NOTE_TIME,
    cssColor,
    equationPathData,
    isBookmarkObject,
    isEquationObject,
    isTextObject,
    type BookmarkObject,
    type Stroke,
    type TextObject,
  } from '../../lib/note';
  import type { InProgress } from '../../lib/projection-feed';
  import type { NarrationInfo } from '../../lib/video';

  let {
    doc,
    tools,
    ink,
    spacePan = false,
    readonly = false,
    onchange,
    onselect,
    oncropped,
    onblocked,
    split = null,
    onzone,
    straighten = null,
    snapGrid = null,
    strokeClock = null,
    narration = null,
    oninprogress,
    onvisible,
    projected = null,
    editing = null,
    ontext,
    ontextinput,
    ontextblur,
    onequation,
    equationAnchor = null,
    equationPanel,
    bookmarkEditing = null,
    onbookmark,
    onbookmarkinput,
    onbookmarkenter,
    onbookmarkblur,
    oncontext,
  }: {
    doc: Doc;
    tools: ToolSettings;
    ink: Ink;
    /** Space is held: a left drag pans. */
    spacePan?: boolean;
    /** Replay: the page can only be moved around (no pen, eraser or lasso, whatever the tool). */
    readonly?: boolean;
    /** An undoable change (one per gesture). */
    onchange: (next: Doc) => void;
    /** A selection change (not an undo step). */
    onselect: (next: Doc) => void;
    oncropped?: () => void;
    /** The pen was put down while the active layer is hidden: nothing is drawn. */
    onblocked?: () => void;
    /**
     * The split panel is open: the page is read-only, the strokes that would move to the new
     * note are highlighted (the others dimmed), and with `tracing` a drag traces the zone
     * (reported to `onzone`, drawn as `zone`).
     */
    split?: { preview: SplitPreview; tracing: boolean; zone: readonly (readonly [number, number])[] | null } | null;
    onzone?: (polygon: [number, number][]) => void;
    /**
     * The setting of "Redresser les formes" is open (M15): the strokes the shapes would replace
     * (`sources`, indices in `doc`) are faded, and the shapes are drawn over them as a dashed
     * accent line. Nothing of it is in the note.
     */
    straighten?: { sources: readonly number[]; strokes: readonly Stroke[] } | null;
    /** The lines of the page's template the shape tools snap to when asked (null: none to snap to). */
    snapGrid?: SnapGrid | null;
    /**
     * A writing recording runs (M17): a stroke begun now takes its times from the sound's clock (the note time of its
     * pointer events), to its end even if the recording stops meanwhile. Null: the editor's rule.
     */
    strokeClock?: StrokeClock | null;
    /** The note's narration: outside a recording, a stroke goes after the end of one in note time (O14). */
    narration?: NarrationInfo | null;
    /** The stroke in progress: begun, grown (all its points so far), ended (`committed`: the doc gets it next). */
    oninprogress?: (event: InProgress) => void;
    /** What the canvas shows of the page (page units), at each change of the view or of its size. */
    onvisible?: (rect: Rect) => void;
    /** The area the projection shows (page units), drawn as a dashed frame; null: none. */
    projected?: Rect | null;
    /**
     * The text frame being typed: its index in the note's objects, where the caret starts, and a number that changes
     * with each editing (a new field then); null: none.
     */
    editing?: { index: number; caret: number | null; session: number } | null;
    /** A tap with the text tool (or a double click on a frame): a new frame at `at`, or typing in frame `index`. */
    ontext?: (request: { kind: 'new'; at: Vec } | { kind: 'edit'; index: number; caret: number }) => void;
    /** What the frame being typed now holds. */
    ontextinput?: (text: string) => void;
    /** The field of the frame being typed lost the focus. */
    ontextblur?: () => void;
    /** A tap with the equation tool (or a double click on an equation): a new equation at `at`, or rewriting equation `index`. */
    onequation?: (request: { kind: 'new'; at: Vec } | { kind: 'edit'; index: number; at: Vec }) => void;
    /** The page point the equation panel stands by (where the new equation goes, or under the one rewritten); null: closed. */
    equationAnchor?: Vec | null;
    /**
     * The equation panel, given where to stand in the canvas area (pixels), how wide, how tall it may be there, and what
     * lies under the ink of the page (its preview shows the equation on it).
     */
    equationPanel?: Snippet<[{ left: number; top: number; width: number; maxHeight: number }, InkGround]>;
    /** The bookmark being typed: its index in the note's objects, and a number that changes with each editing; null: none. */
    bookmarkEditing?: { index: number; session: number } | null;
    /** A tap with the bookmark tool (or a double click on a bookmark): a new bookmark at `at`, or the one at `index` to edit. */
    onbookmark?: (request: { kind: 'new'; at: Vec } | { kind: 'edit'; index: number }) => void;
    /** What the bookmark being typed says now. */
    onbookmarkinput?: (label: string) => void;
    /** Enter in the field of the bookmark being typed: the editing ends, the label kept. */
    onbookmarkenter?: () => void;
    /** The field of the bookmark being typed lost the focus. */
    onbookmarkblur?: () => void;
    /**
     * A mouse's right click on the page (after the selection tool took what was under it, if it was not selected): the
     * window position `at` for the menu, and the page point `page`. Never a pen's barrel button or a finger's long press.
     */
    oncontext?: (request: { at: Point; page: Vec }) => void;
  } = $props();

  /** Screen pixels per device unit at real size (96 dpi, 10 µm units). */
  const REAL_SIZE = 96 / 25.4 / 100;
  const HANDLE_PX = 10;

  /** A shape shorter than this on screen, in pixels, is a click: nothing is drawn. */
  const MIN_SHAPE_PX = 4;
  /** A press of the text tool that moves less than this, in screen pixels, is a tap. */
  const TAP_PX = 8;
  /** A finger's tap with the text tool lasts less than this, milliseconds (longer, it was meant to move the page). */
  const TAP_MS = 600;

  /** What a lasso does to the selection: replace it, add to it (Shift), remove from it (Ctrl). */
  type Combine = 'replace' | 'add' | 'remove';

  type Drag =
    /** `last`: where the pointer was (screen pixels). */
    | { kind: 'pan'; id: number; last: Vec }
    /** `stroke`: the id the stroke in progress is told by (`oninprogress`). */
    | { kind: 'pen'; id: number; points: InkPoint[]; t0: number; base: number; stroke: number }
    | { kind: 'eraser'; id: number; last: Vec }
    /** A shape tool: the two ends, the keys held now (Shift, Alt), and the time of the pointer-down as the pen has it. */
    | { kind: 'shape'; id: number; shape: ShapeKind; start: Vec; end: Vec; shift: boolean; alt: boolean; t0: number; base: number }
    /**
     * `barrel`: started by the pen's barrel button, which ends when the button is released. `box`: the selection tool's
     * rectangle (`points` holds the two corners, the press and the pointer now) rather than a free outline.
     */
    | { kind: 'lasso'; id: number; points: Vec[]; combine: Combine; barrel?: boolean; box?: boolean }
    | { kind: 'zone'; id: number; points: Vec[] }
    /**
     * The selection taken by its frame or by a corner: `screen` is the press in screen pixels, `transform` what the drag makes
     * of the selection, null until the pointer has gone `CLICK_PX` (before that it is a tap, which changes nothing).
     */
    | { kind: 'move'; id: number; start: Vec; screen: Vec; transform: PageTransform | null }
    | { kind: 'scale'; id: number; anchor: Vec; start: Vec; screen: Vec; transform: PageTransform | null }
    /** A side handle of the one text frame selected: its width changes, its text wraps again (`rewrapped`), past `CLICK_PX` too. */
    | { kind: 'wrap'; id: number; index: number; side: 'left' | 'right'; object: TextObject; screen: Vec }
    | { kind: 'crop'; id: number; start: Vec }
    /** The text tool: a press that is a tap when it ends where it began (screen pixels). */
    | { kind: 'text'; id: number; start: Vec; screen: Vec; bookmark: boolean };

  let stage = $state<HTMLDivElement>();
  let svg = $state<SVGSVGElement>();
  let viewport = $state<Viewport>({ width: 1000, height: 700 });
  let view = $state.raw<View>({ scale: 0.03, x: 0, y: 0 });
  let drag: Drag | null = null;
  let dragKind = $state<Drag['kind'] | null>(null);
  let transient = $state.raw<Doc | null>(null);
  let dragAffine = $state.raw<Affine | null>(null);
  let lasso = $state.raw<Vec[] | null>(null);
  /** The selection tool's rectangle being drawn (page units; dashed like the lasso). */
  let marquee = $state.raw<Rect | null>(null);
  /** The lasso or the rectangle removes from the selection (drawn in the danger colour). */
  let lassoRemoves = $state(false);
  let cropRect = $state.raw<Rect | null>(null);
  let livePath = $state('');
  /** Where the stroke of `livePath` starts: what is under it there decides its colour, as once it is finished. */
  let liveStart = $state.raw<Vec | undefined>(undefined);
  let hover = $state.raw<Vec | null>(null);
  /** The back of the pen is over the page. */
  let eraserEnd = $state(false);
  const presence = new PenPresence();
  const fingers = new TouchGestures();
  let background = $state<string | null>(null);
  /** The mean colour of `background` where the page's image is, null when it is the paper alone; the page and the background it was taken for. */
  let tone = $state.raw<Rgb | null>(null);
  let toneFor = '';

  const shown = $derived(transient ?? doc);
  const page = $derived(shown.note.page);
  /** What lies under the ink, the image where it is, the paper around it: the colours of the ink depend on it (`lib/ink-ground.ts`). */
  const ground = $derived(groundOf(doc.note.background.paper, placedImage(doc)?.image.rect, tone));
  const pageKey = $derived(`${doc.note.page.width}x${doc.note.page.height}`);
  // The paper and the background image with the key of its pixels (undo can bring another back).
  const backgroundKey = $derived(JSON.stringify([doc.note.background, placedImage(doc) ?? null]));
  const screenRatio = () => (typeof window !== 'undefined' && window.devicePixelRatio ? window.devicePixelRatio : 1);
  /** The density of the screen the window is on: it changes when the window goes to another one. */
  let pixelRatio = $state(screenRatio());
  const bgWidth = $derived(backgroundWidth(doc.note.page, view.scale, pixelRatio));
  const box = $derived(visibleRect(view, viewport));
  const zoomPercent = $derived(Math.round((view.scale / REAL_SIZE) * 100));

  // Outlines are cached per stroke object: strokes are immutable, an edit makes new ones.
  const outlines = new WeakMap<Stroke, string>();
  function outline(stroke: Stroke): string {
    let d = outlines.get(stroke);
    if (d === undefined) {
      d = ink.path(stroke);
      outlines.set(stroke, d);
    }
    return d;
  }

  /** Which note the stroke goes to while splitting; null when not splitting. */
  type Side = 'kept' | 'moved' | null;

  /** The glyphs of a text frame, cached per frame object (an edit makes a new object); an equation draws its own path. */
  const glyphs = new WeakMap<TextObject, string>();
  function glyphPath(object: TextObject): string {
    let d = glyphs.get(object);
    if (d === undefined) {
      d = ink.text.path(object.text, textStyle(object));
      glyphs.set(object, d);
    }
    return d;
  }

  /** What a bookmark looks like (its box, flag and label's glyphs), cached per bookmark object. */
  const bookmarkLooks = new WeakMap<BookmarkObject, { look: BookmarkLook; label: string }>();
  function bookmarkDrawing(object: BookmarkObject): { look: BookmarkLook; label: string } {
    let drawing = bookmarkLooks.get(object);
    if (drawing === undefined) {
      drawing = { look: bookmarkLook(object.label, ink.text), label: bookmarkLabelPath(object.label, ink.text) };
      bookmarkLooks.set(object, drawing);
    }
    return drawing;
  }

  type Item = {
    i: number;
    d: string;
    fill: string;
    highlighter: boolean;
    /** A highlighter stroke where the page is dark: screened there, as in the exports and the live view. */
    screened?: boolean;
    /** A stroke's fill opacity, the exports' and the live view's (`toolOpacity`; the pencil's pressure and grain are not drawn here); absent for an object. */
    alpha?: number;
    selected: boolean;
    side: Side;
    faded: boolean;
    /** A page object: its index and its transform; absent for a stroke. */
    object?: { transform: string };
    /** A page object's kind (`text`, `equation`); absent for a stroke. */
    kind?: string;
    /** A bookmark: what it looks like, and its text (`d` is the label's glyphs). */
    bookmark?: { look: BookmarkLook; label: string };
  };

  const items = $derived.by(() => {
    const note = shown.note;
    const selected = new Set(shown.selection);
    const selectedObjects = new Set(objectSelection(shown));
    // Nothing to highlight yet (no zone traced): the page stays as it is.
    const preview = split && split.preview.movedCount > 0 ? split.preview : null;
    const out: Item[] = [];
    const faded = new Set(straighten?.sources);
    const objects = objectsOf(note);
    for (const item of drawItems(note, drawingOrder(note))) {
      if (item.kind === 'object') {
        const object = objects[item.index];
        if (object && isBookmarkObject(object)) {
          const drawing = bookmarkDrawing(object);
          out.push({
            i: item.index,
            d: drawing.label,
            fill: '',
            highlighter: false,
            selected: selectedObjects.has(item.index),
            faded: false,
            side: !preview ? null : preview.movedObjects.has(item.index) ? 'moved' : 'kept',
            object: { transform: objectTransform(object) },
            bookmark: { look: drawing.look, label: object.label },
          });
          continue;
        }
        if (!object || !(isTextObject(object) || isEquationObject(object))) continue;
        out.push({
          i: item.index,
          // An equation's drawing, read with Rust's grammar and written out again (`equationPathData`).
          d: isTextObject(object) ? glyphPath(object) : equationPathData(object),
          fill: cssColor(inkColor(ground, null, object.color, objectCentre(object))),
          highlighter: false,
          selected: selectedObjects.has(item.index),
          faded: false,
          side: !preview ? null : preview.movedObjects.has(item.index) ? 'moved' : 'kept',
          object: { transform: objectTransform(object) },
          kind: object.kind,
        });
        continue;
      }
      const i = item.index;
      const stroke = note.strokes[i];
      const base = {
        i,
        fill: cssColor(strokeInk(ground, stroke)),
        highlighter: stroke.tool === 'highlighter',
        screened: zoneAt(ground, stroke.points[0]).dark,
        alpha: toolOpacity(stroke.tool),
        selected: selected.has(i),
        faded: faded.has(i),
      };
      const part = preview?.cut.get(i);
      if (part) {
        // Cut at the instant: the two parts are drawn apart (not cached, a few strokes at most).
        out.push({ ...base, d: ink.path(part.kept), side: 'kept' }, { ...base, d: ink.path(part.moved), side: 'moved' });
      } else {
        out.push({ ...base, d: outline(stroke), side: !preview ? null : preview.moved.has(i) ? 'moved' : 'kept' });
      }
    }
    return out;
  });

  /** The frame being typed, while it is one. */
  const editedObject = $derived.by(() => {
    if (!editing) return null;
    const object = objectsOf(shown.note)[editing.index];
    return object && isTextObject(object) ? object : null;
  });

  /** The bookmark being typed, while one is. */
  const editedBookmark = $derived.by(() => {
    if (!bookmarkEditing) return null;
    const object = objectsOf(shown.note)[bookmarkEditing.index];
    return object && isBookmarkObject(object) ? object : null;
  });

  /** The SVG transform of a drawn item: the drag's (a selection moved or resized), then the object's own. */
  function itemTransform(item: Item): string | undefined {
    const drag = item.selected && dragAffine ? svgMatrix(dragAffine) : '';
    const own = item.object?.transform ?? '';
    const both = [drag, own].filter(Boolean).join(' ');
    return both || undefined;
  }

  /** A tap with the text tool at `p`: typing in the frame of the chosen layer under it, or a new frame there. */
  function textTap(p: Vec) {
    const note = doc.note;
    const hit = textAt(note, p, 6 / view.scale, doc.activeLayer);
    const object = hit === null ? null : objectsOf(note)[hit];
    if (hit !== null && object && isTextObject(object)) {
      const local = contentPoint(object, p);
      ontext?.({ kind: 'edit', index: hit, caret: offsetAt(ink.text.layout(object.text, textStyle(object)), local.x, local.y) });
    } else {
      ontext?.({ kind: 'new', at: p });
    }
  }

  /** A tap with the equation tool at `p`: rewriting the equation of the chosen layer under it, or a new one there. */
  function equationTap(p: Vec) {
    const hit = equationAt(doc.note, p, 6 / view.scale, doc.activeLayer);
    onequation?.(hit !== null ? { kind: 'edit', index: hit, at: p } : { kind: 'new', at: p });
  }

  /** A tap with the bookmark tool at `p`: editing the bookmark under it (whatever its layer), or a new one there. */
  function bookmarkTap(p: Vec) {
    const hit = bookmarkAt(doc.note, p, 6 / view.scale);
    onbookmark?.(hit === null ? { kind: 'new', at: p } : { kind: 'edit', index: hit });
  }

  /** A tap of the tool the mode names: the bookmark tool's (`bookmark`, from the gesture's start), the equation tool's, else the text tool's. */
  function pageTap(p: Vec, bookmark: boolean) {
    if (bookmark) bookmarkTap(p);
    else if (tools.mode === 'equation') equationTap(p);
    else textTap(p);
  }

  /**
   * A double click with the selection tool on a bookmark (any layer), or on an equation or a text frame of the chosen layer:
   * editing it.
   */
  function ondblclick(e: MouseEvent) {
    if (readonly || split || tools.mode !== 'select' || e.timeStamp - fittedAt < FIT_CLICK_MS) return;
    const p = pagePoint(e);
    const bookmark = onbookmark ? bookmarkAt(doc.note, p, 6 / view.scale) : null;
    if (bookmark !== null) {
      e.preventDefault();
      onbookmark?.({ kind: 'edit', index: bookmark });
      return;
    }
    const equation = onequation ? equationAt(doc.note, p, 6 / view.scale, doc.activeLayer) : null;
    if (equation !== null) {
      e.preventDefault();
      onequation?.({ kind: 'edit', index: equation, at: p });
      return;
    }
    if (!ontext) return;
    const hit = textAt(doc.note, p, 6 / view.scale, doc.activeLayer);
    if (hit === null) return;
    e.preventDefault();
    textTap(p);
  }

  /**
   * Where the equation panel stands: under its anchor when there is room, else over it; within the canvas area, whose
   * height it does not pass (it scrolls then).
   */
  const PANEL_HEIGHT_PX = 400;
  const panelPlace = $derived.by(() => {
    if (!equationAnchor) return null;
    const at = pageToScreen(view, equationAnchor);
    const width = Math.max(220, Math.min(420, viewport.width - 16));
    const left = Math.max(8, Math.min(at.x - 24, viewport.width - width - 8));
    const below = at.y + 16;
    const top = below + PANEL_HEIGHT_PX <= viewport.height - 8 ? below : Math.max(8, at.y - 16 - PANEL_HEIGHT_PX);
    return { left, top, width, maxHeight: viewport.height - top - 8 };
  });

  /** A finger that navigates, put down with the text, equation or bookmark tool: a tap if it is lifted soon, where it went down. */
  let fingerTap: { id: number; start: Vec; screen: Vec; time: number; bookmark: boolean } | null = null;

  /** The straightened shapes of the setting's preview, as centre lines (a few strokes at most, not cached). */
  const previewLines = $derived(
    straighten && !dragAffine
      ? straighten.strokes
          .filter((stroke) => stroke.points.length > 1)
          .map((stroke) => 'M' + stroke.points.map((p) => `${p.x} ${p.y}`).join('L'))
      : [],
  );

  const selectionBox = $derived.by(() => {
    const bounds = selectionBounds(shown);
    if (!bounds || !dragAffine) return bounds;
    return rectFromCorners(
      applyAffine(dragAffine, { x: bounds.x, y: bounds.y }),
      applyAffine(dragAffine, { x: bounds.x + bounds.width, y: bounds.y + bounds.height }),
    );
  });

  /**
   * The text frame whose side handles show: the selection is that one frame alone, with the selection tool (or after a
   * barrel-button lasso). Its side handles change the width its lines wrap at; the corner handles still scale it.
   */
  const wrapFrame = $derived.by(() => {
    if (readonly || split || dragAffine || !(tools.mode === 'select' || barrelActive) || shown.selection.length > 0) return null;
    const picked = objectSelection(shown);
    if (picked.length !== 1) return null;
    const object = objectsOf(shown.note)[picked[0]];
    return object && isTextObject(object) ? { index: picked[0], object, handles: wrapHandles(object) } : null;
  });
  /** The side handles are drawn across the frame's lines: upright for an upright frame, flat for a turned one. */
  const wrapUpright = $derived(wrapFrame ? wrapFrame.object.quarterTurns % 2 === 0 : true);

  /** A press on a side handle of the text frame selected, as a drag, or null. */
  function wrapGrab(e: PointerEvent): Drag | null {
    if (!wrapFrame) return null;
    const p = pagePoint(e);
    const reach = GRAB_TOLERANCE[pointerKind(e)].handle / view.scale;
    for (const side of ['right', 'left'] as const) {
      const h = wrapFrame.handles[side];
      if (Math.abs(p.x - h.x) <= reach && Math.abs(p.y - h.y) <= reach) {
        return { kind: 'wrap', id: pointerId(e), index: wrapFrame.index, side, object: wrapFrame.object, screen: local(e) };
      }
    }
    return null;
  }

  function measure() {
    const width = stage?.clientWidth ?? 0;
    const height = stage?.clientHeight ?? 0;
    // jsdom (tests) has no layout: keep a nominal size.
    if (width > 0 && height > 0) viewport = { width, height };
  }

  export function fit() {
    measure();
    view = fitView(doc.note.page, viewport);
  }

  /** True while a gesture (stroke, erasing, lasso, move, crop, pan) is under way. */
  export function dragging(): boolean {
    return drag !== null;
  }

  /** Escape: the gesture under way is dropped, the note is not changed (a view moved by a pan stays moved). */
  export function cancelGesture() {
    dropDrag();
  }

  /** The page as wide as the stage (its top shown when it is taller). */
  export function fitWidth() {
    measure();
    view = fitWidthView(doc.note.page, viewport);
  }

  /**
   * Shows the point `p` of the page (a bookmark opened from the binder's summary): at the middle of the editor, at real
   * size at least (the zoom stays when it is larger already).
   */
  export function centreOn(p: Vec) {
    measure();
    const scale = Math.min(MAX_SCALE, Math.max(view.scale, REAL_SIZE));
    view = { scale, x: viewport.width / 2 - p.x * scale, y: viewport.height / 2 - p.y * scale };
  }

  export function zoomBy(factor: number) {
    view = zoomAt(view, { x: viewport.width / 2, y: viewport.height / 2 }, factor);
  }

  // Fit the page when it first shows and whenever its size changes (rotation, crop).
  let fittedKey = '';
  $effect(() => {
    const key = pageKey;
    untrack(() => {
      if (key !== fittedKey) {
        fittedKey = key;
        fit();
      }
    });
  });

  // Follow the size of the stage.
  $effect(() => {
    const el = stage;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => measure());
    observer.observe(el);
    return () => observer.disconnect();
  });

  // Follow the density of the screen (the window moved to another one, another scale chosen in Windows).
  $effect(() => {
    if (typeof window.matchMedia !== 'function') return;
    const query = window.matchMedia(`(resolution: ${pixelRatio}dppx)`);
    const changed = () => (pixelRatio = screenRatio());
    query.addEventListener('change', changed);
    return () => query.removeEventListener('change', changed);
  });

  // What the canvas shows of the page, at each change of the view or of the stage's size (the projected area follows it).
  $effect(() => {
    const rect = box;
    untrack(() => onvisible?.(rect));
  });

  // A stroke still being drawn when the canvas goes (another note opens) is told to be dropped.
  $effect(() => () => {
    const current = drag;
    if (current?.kind === 'pen') oninprogress?.({ kind: 'end', id: current.stroke, committed: false });
  });

  // The background, re-rendered when the page, the paper, the background image or the zoom
  // bucket changes.
  $effect(() => {
    // The image of a page of another size is another part of the picture.
    const key = `${pageKey} ${backgroundKey}`;
    const width = bgWidth;
    const current = untrack(() => doc);
    const note = current.note;
    const image = placedImage(current);
    let cancelled = false;
    api
      .renderBackground(note.page, note.background, width, image)
      .then(async (url) => {
        if (cancelled) return;
        background = url;
        // Once for a background, whatever the zoom: the tone of the one before stays until it is known.
        if (key === toneFor) return;
        const mean = image ? await pictureTone(url, note.page, image.image.rect) : null;
        if (cancelled) return;
        tone = mean;
        toneFor = key;
      })
      .catch(() => {
        // The white sheet stays; drawing still works.
      });
    return () => {
      cancelled = true;
    };
  });

  // Wheel zoom at the cursor (a non-passive listener, so that the page does not scroll).
  $effect(() => {
    const el = svg;
    if (!el) return;
    const onwheel = (e: WheelEvent) => {
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 800 : 1;
      view = zoomAt(view, local(e), Math.exp(-e.deltaY * unit * 0.0015));
    };
    el.addEventListener('wheel', onwheel, { passive: false });
    return () => el.removeEventListener('wheel', onwheel);
  });

  function local(e: MouseEvent): Vec {
    const r = svg?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  }

  function pagePoint(e: MouseEvent): Vec {
    return screenToPage(view, local(e));
  }

  function pointerId(e: PointerEvent): number {
    return typeof e.pointerId === 'number' ? e.pointerId : 1;
  }

  /**
   * The note time of a stroke's first sample put down at `timeStamp`: the sound's clock during a writing recording,
   * else after the note's ink and a note-time narration (whole milliseconds).
   */
  function strokeBase(timeStamp: number): number {
    return strokeClock ? Math.round(strokeClock.noteTime(timeStamp)) : nextStrokeBase(doc.note, narration);
  }

  /** The pen's pressure is recorded, so the line follows it; a mouse or a finger has a constant one. */
  function sample(e: PointerEvent, p: Vec, d: { t0: number; base: number }): InkPoint {
    const pressure = inkPressure(pointerKind(e), e.pressure);
    return { x: p.x, y: p.y, pressure, t: Math.min(MAX_NOTE_TIME, Math.max(0, Math.round(d.base + (e.timeStamp - d.t0)))) };
  }

  /** The stroke of the shape being dragged as it would be added now, or null while it is too small. */
  function shapeStroke(d: Extract<Drag, { kind: 'shape' }>, base: number, durationMs: number) {
    return buildShapeStroke({
      kind: d.shape,
      start: d.start,
      end: d.end,
      toggles: effectiveToggles(shapePrefs, d),
      grid: snapGrid,
      minSize: MIN_SHAPE_PX / view.scale,
      tool: tools.tool,
      color: tools.color,
      width: tools.width,
      base,
      durationMs,
    });
  }

  let frame = 0;
  function showLive() {
    if (drag?.kind === 'shape') {
      const stroke = shapeStroke(drag, 0, MIN_SHAPE_MS);
      livePath = stroke ? ink.path({ tool: stroke.tool, width: stroke.width, points: stroke.points }) : '';
      liveStart = stroke?.points[0];
      return;
    }
    if (drag?.kind !== 'pen') return;
    livePath = ink.path({ tool: tools.tool, width: tools.width, points: drag.points });
    liveStart = drag.points[0];
  }
  function scheduleLive() {
    if (typeof requestAnimationFrame === 'undefined') return showLive();
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      showLive();
    });
  }

  function begin(next: Drag) {
    drag = next;
    dragKind = next.kind;
  }

  /** Drops the gesture under way without reporting it (Escape, or a second finger or the pen took over). */
  function dropDrag() {
    grabbingFinger = false;
    if (!drag) return;
    if (drag.kind === 'pen') oninprogress?.({ kind: 'end', id: drag.stroke, committed: false });
    if (drag.kind === 'lasso' && drag.barrel) barrelSpent = true;
    drag = null;
    dragKind = null;
    if (frame && typeof cancelAnimationFrame !== 'undefined') cancelAnimationFrame(frame);
    frame = 0;
    livePath = '';
    transient = null;
    lasso = null;
    marquee = null;
    cropRect = null;
    dragAffine = null;
  }

  /** The pen is there, touching or hovering: what a finger (or the palm) began is dropped, and it is no tap. */
  function dropFingers() {
    if (drag && fingers.has(drag.id)) dropDrag();
    fingerTap = null;
    fingers.reset();
  }

  /** A finger draws (or selects, crops…) only when asked to; otherwise it navigates. */
  function fingerDraws(): boolean {
    return touchPrefs.drawWithFinger && !readonly && tools.mode !== 'pan';
  }

  /** A finger that navigates took hold of the selection (to move or resize it): it is not a pan. */
  let grabbingFinger = false;

  const touchOptions = () => ({ mode: fingerDraws() || grabbingFinger ? ('draw' as const) : ('navigate' as const) });

  /**
   * The selection was made with the pen's barrel button, whatever the tool in use: the pen's tip
   * and a finger then move and resize it, as with the selection tool, instead of drawing.
   */
  let barrelPicked = $state(false);
  $effect(() => {
    if (!hasSelection(doc)) barrelPicked = false;
  });
  const barrelActive = $derived(barrelPicked && hasSelection(doc) && tools.mode !== 'select');
  /** The selection can be grabbed: with the selection tool, or after a barrel-button lasso. */
  const grabbable = $derived(
    !readonly && !split && hasSelection(doc) && (tools.mode === 'select' || (barrelActive && (inksNewStrokes(tools.mode) || tools.mode === 'eraser'))),
  );

  /**
   * A press on a handle of the selection (resize) or on its frame (move) as a drag, or null. How near it must be depends
   * on the pointer: a pen and a finger reach farther than the mouse (`lib/selection-grab.ts`).
   */
  function frameGrab(e: PointerEvent): Drag | null {
    if (!selectionBox) return null;
    const side = wrapGrab(e);
    if (side) return side;
    const p = pagePoint(e);
    const grab = grabOnFrame(selectionBox, p, view.scale, pointerKind(e));
    if (!grab) return null;
    const taken = { id: pointerId(e), start: p, screen: local(e), transform: null };
    return grab.kind === 'scale' ? { kind: 'scale', anchor: grab.anchor, ...taken } : { kind: 'move', ...taken };
  }

  /** The same, for a press that may take hold of the selection at all: with the tool for it, and no Shift, Ctrl or Meta. */
  function grabAt(e: PointerEvent): Drag | null {
    if (!grabbable || e.ctrlKey || e.metaKey || e.shiftKey) return null;
    return frameGrab(e);
  }

  function applyTouch(action: TouchAction) {
    if (action.kind === 'pan') view = panBy(view, action.dx, action.dy);
    else if (action.kind === 'pinch') view = pinchView(view, action.from, action.to, action.factor);
    else fit();
  }

  /** The pointer is still where it was pressed (`screen`), give or take the trembling of a tap. */
  function still(e: PointerEvent, screen: Vec): boolean {
    const at = local(e);
    return Math.hypot(at.x - screen.x, at.y - screen.y) < CLICK_PX;
  }

  function capture(id: number) {
    try {
      svg?.setPointerCapture?.(id);
    } catch {
      // Not every pointer can be captured (synthetic events); moves still arrive on the canvas.
    }
  }

  /**
   * The back of the pen and the barrel button change the note whatever the tool: a typing in progress (a frame's
   * `<textarea>` too, which keeps the focus as the pointerdown's default is prevented) ends first, so that its step
   * comes before theirs in the history.
   */
  function endTyping() {
    const active = document.activeElement;
    if (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) active.blur();
  }

  /**
   * This press of the barrel button had its lasso (dropped by Escape, or ended by lifting the pen before the button): the
   * moves that follow with the button still held start no other.
   */
  let barrelSpent = false;

  /** The pen's barrel button is down: a lasso that ends with the button (or with the contact). */
  function startBarrelLasso(e: PointerEvent, id: number, p: Vec) {
    const combine: Combine = e.ctrlKey || e.metaKey ? 'remove' : e.shiftKey ? 'add' : 'replace';
    begin({ kind: 'lasso', id, points: [p], combine, barrel: true });
    lasso = [p];
    lassoRemoves = combine === 'remove';
  }

  function onpointerdown(e: PointerEvent) {
    const kind = pointerKind(e);
    const id = pointerId(e);
    if (kind === 'pen' || kind === 'eraser') {
      presence.seen(id, e.timeStamp, 'down');
      penAt = e.timeStamp;
      dropFingers();
    } else if (kind === 'touch') {
      // Palm rejection, then the finger gestures; a finger belongs to the tools only when asked.
      if (presence.blocksTouch(e.timeStamp)) return;
      if (drag && !fingers.has(drag.id)) return;
      if (fingers.down(id, local(e), e.timeStamp)) {
        e.preventDefault();
        dropDrag();
        fingerTap = null;
        return;
      }
      if (fingers.count > 1 || !fingers.has(id)) return;
      if (!fingerDraws()) {
        e.preventDefault();
        capture(id);
        // The text, equation and bookmark tools: a finger's tap places a frame, an equation or a bookmark (or edits the one
        // there), a drag moves the page.
        fingerTap =
          (tools.mode === 'text' || tools.mode === 'equation' || tools.mode === 'bookmark') && !readonly && !split
            ? { id, start: pagePoint(e), screen: local(e), time: e.timeStamp, bookmark: tools.mode === 'bookmark' }
            : null;
        // A finger on the selection moves or resizes it instead of panning the page.
        const grab = e.button === 0 ? grabAt(e) : null;
        if (grab) {
          grabbingFinger = true;
          begin(grab);
        }
        return;
      }
    }
    if (drag) return;
    // The back of the pen erases and the barrel button lassoes, whatever the tool.
    if (!readonly && !split && (kind === 'eraser' || barrelHeld(e))) {
      e.preventDefault();
      endTyping();
      capture(id);
      const p = pagePoint(e);
      if (kind === 'eraser') {
        transient = erase(doc, [p], tools.eraserRadius, tools.eraser);
        begin({ kind: 'eraser', id, last: p });
        hover = p;
      } else {
        startBarrelLasso(e, id, p);
      }
      return;
    }
    const panRequested = e.button === 1 || (e.button === 0 && (spacePan || tools.mode === 'pan'));
    if (e.button !== 0 && !panRequested) return;
    e.preventDefault();
    // Splitting: the page is read-only, except for tracing the zone.
    if (split && !panRequested && !split.tracing) return;
    if (!split && !panRequested && inksNewStrokes(tools.mode) && !canDraw(doc)) {
      onblocked?.();
      return;
    }
    // A pending title or layer name edit is committed by leaving its field.
    if (document.activeElement instanceof HTMLInputElement) document.activeElement.blur();
    capture(id);
    if (panRequested) return begin({ kind: 'pan', id, last: local(e) });
    const p = pagePoint(e);
    if (split) {
      begin({ kind: 'zone', id, points: [p] });
      lasso = [p];
      lassoRemoves = false;
      return;
    }
    // After a barrel-button lasso the pen's tip and a finger take hold of the selection, not the page.
    if (barrelActive && (kind === 'pen' || kind === 'touch')) {
      const grab = grabAt(e);
      if (grab) return begin(grab);
    }
    switch (tools.mode) {
      case 'pen': {
        const d = { t0: e.timeStamp, base: strokeBase(e.timeStamp) };
        const stroke = nextStrokeId++;
        const points = [sample(e, p, d)];
        begin({ kind: 'pen', id, points, ...d, stroke });
        showLive();
        oninprogress?.({
          kind: 'begin',
          id: stroke,
          tool: tools.tool,
          color: { ...tools.color },
          width: tools.width,
          layer: doc.activeLayer,
          points,
          // A point's wall time is the time origin plus its event's `timeStamp`.
          wallAtBase: performance.timeOrigin + d.t0,
          base: d.base,
        });
        break;
      }
      case 'eraser':
        transient = erase(doc, [p], tools.eraserRadius, tools.eraser);
        begin({ kind: 'eraser', id, last: p });
        break;
      case 'line':
      case 'rectangle':
      case 'ellipse':
        begin({ kind: 'shape', id, shape: tools.mode, start: p, end: p, shift: e.shiftKey, alt: e.altKey, t0: e.timeStamp, base: strokeBase(e.timeStamp) });
        break;
      case 'select': {
        // With Shift or Ctrl the gesture always selects (a rectangle or a lasso, by the tool's way), even on the selection's frame.
        const combine: Combine = e.ctrlKey || e.metaKey ? 'remove' : e.shiftKey ? 'add' : 'replace';
        const grab = combine === 'replace' ? frameGrab(e) : null;
        if (grab) begin(grab);
        else if (selectPrefs.way === 'rectangle') {
          begin({ kind: 'lasso', id, points: [p], combine, box: true });
          marquee = rectFromCorners(p, p);
          lassoRemoves = combine === 'remove';
        } else {
          begin({ kind: 'lasso', id, points: [p], combine });
          lasso = [p];
          lassoRemoves = combine === 'remove';
        }
        break;
      }
      case 'crop':
        begin({ kind: 'crop', id, start: p });
        cropRect = rectFromCorners(p, p);
        break;
      case 'text':
      case 'equation':
      case 'bookmark':
        begin({ kind: 'text', id, start: p, screen: local(e), bookmark: tools.mode === 'bookmark' });
        break;
      default:
        break;
    }
  }

  function onpointermove(e: PointerEvent) {
    const kind = pointerKind(e);
    if (kind === 'pen' || kind === 'eraser') {
      presence.seen(pointerId(e), e.timeStamp, ((e.buttons ?? 0) & 33) !== 0 ? 'down' : 'hover');
      penAt = e.timeStamp;
      dropFingers();
      if (!barrelHeld(e)) barrelSpent = false;
      eraserEnd = kind === 'eraser' && !readonly && !split;
    } else if (kind === 'touch' && fingers.has(pointerId(e))) {
      const action = fingers.move(pointerId(e), local(e), touchOptions());
      if (action) applyTouch(action);
      if (fingers.count > 1) return;
    }
    if (tools.mode === 'eraser' || eraserEnd) hover = pagePoint(e);
    else if (hover) hover = null;
    // Pressing the barrel button of a pen that is not drawing arrives as a move whose buttons
    // changed (no `pointerdown`, e.g. through the DevTools protocol): it starts the lasso too, and
    // releasing the button ends it.
    if (!drag && kind === 'pen' && barrelHeld(e) && !barrelSpent && !readonly && !split) {
      e.preventDefault();
      endTyping();
      capture(pointerId(e));
      startBarrelLasso(e, pointerId(e), pagePoint(e));
      return;
    }
    if (drag?.kind === 'lasso' && drag.barrel && pointerId(e) === drag.id && kind === 'pen' && !barrelHeld(e)) {
      finish(e, false);
      return;
    }
    if (!drag || pointerId(e) !== drag.id) return;
    switch (drag.kind) {
      case 'pan': {
        // From the last place, not from the press: the wheel may have zoomed meanwhile.
        const s = local(e);
        view = panBy(view, s.x - drag.last.x, s.y - drag.last.y);
        drag.last = s;
        break;
      }
      case 'pen': {
        const events = typeof e.getCoalescedEvents === 'function' ? e.getCoalescedEvents() : [];
        const before = drag.points.length;
        for (const ev of events.length > 0 ? events : [e]) {
          const p = pagePoint(ev);
          const last = drag.points[drag.points.length - 1];
          if (Math.hypot(p.x - last.x, p.y - last.y) * view.scale < 0.5) continue;
          drag.points.push(sample(ev, p, drag));
        }
        scheduleLive();
        if (drag.points.length > before) oninprogress?.({ kind: 'grow', id: drag.stroke, points: drag.points });
        break;
      }
      case 'eraser': {
        const p = pagePoint(e);
        transient = erase(transient ?? doc, [drag.last, p], tools.eraserRadius, tools.eraser);
        drag.last = p;
        break;
      }
      case 'shape':
        drag.end = pagePoint(e);
        drag.shift = e.shiftKey;
        drag.alt = e.altKey;
        scheduleLive();
        break;
      case 'lasso':
      case 'zone':
        if (drag.kind === 'lasso' && drag.box) {
          drag.points = [drag.points[0], pagePoint(e)];
          marquee = rectFromCorners(drag.points[0], drag.points[1]);
        } else {
          drag.points.push(pagePoint(e));
          lasso = [...drag.points];
        }
        break;
      case 'move':
      case 'scale': {
        if (!drag.transform && still(e, drag.screen)) break;
        const p = pagePoint(e);
        drag.transform =
          drag.kind === 'move'
            ? moveTransform(p.x - drag.start.x, p.y - drag.start.y)
            : scaleTransform(drag.anchor, resizeFactor(drag.anchor, drag.start, p, MAX_RESIZE));
        dragAffine = toAffine(drag.transform);
        break;
      }
      case 'crop':
        cropRect = rectFromCorners(drag.start, pagePoint(e));
        break;
      case 'wrap': {
        if (!transient && still(e, drag.screen)) break;
        const next = rewrapped(drag.object, drag.side, pagePoint(e), ink.text);
        transient = { ...doc, note: replaceObject(doc.note, drag.index, next) };
        break;
      }
    }
  }

  /** The pointer is up (or was taken away): finger and pen bookkeeping, then the gesture ends. */
  function release(e: PointerEvent, cancelled: boolean) {
    const kind = pointerKind(e);
    if (kind === 'pen' || kind === 'eraser') presence.lifted(pointerId(e), e.timeStamp);
    else if (kind === 'touch') {
      let action: TouchAction | null = null;
      if (cancelled) fingers.cancel(pointerId(e));
      else action = fingers.up(pointerId(e), e.timeStamp, touchOptions());
      if (action) applyTouch(action);
      if (action?.kind === 'doubleTap') fittedAt = e.timeStamp;
      const tap = fingerTap;
      if (tap && tap.id === pointerId(e)) {
        fingerTap = null;
        const at = local(e);
        if (!cancelled && Math.hypot(at.x - tap.screen.x, at.y - tap.screen.y) < TAP_PX && e.timeStamp - tap.time < TAP_MS) pageTap(tap.start, tap.bookmark);
      }
    }
    finish(e, cancelled);
  }

  /** The browser makes a double click of a finger's double tap: this soon after the page was fitted by one, it is not for the page. */
  const FIT_CLICK_MS = 600;
  /** When a finger's double tap last fitted the page (event time stamp). */
  let fittedAt = -Infinity;

  /** A right click this soon after a pen was last seen over the page, milliseconds, is taken for the pen's. */
  const PEN_MENU_MS = 600;
  /** When a pen last touched or hovered the page (event time stamp). */
  let penAt = -Infinity;

  /**
   * The right click on the page. The pen's barrel button is a right click for Windows (and its lasso is the barrel's), a
   * finger's long press is a gesture of the page: no menu from them, and none from the keyboard (the page is not a
   * control that takes the focus; the selection block has the buttons). A mouse's right click first selects what is
   * under the pointer with the selection tool, when it is not selected already (the whole selection stays when the
   * pointer is on a part of it), then the editor opens its menu. The field of a frame being typed keeps the system's menu.
   * Nothing in a replay, with the split panel open or in a gesture.
   */
  function oncontextmenu(e: MouseEvent) {
    if (isTextField(e.target)) return;
    e.preventDefault();
    const origin = menuOrigin(e);
    if (origin !== 'mouse') return;
    // No pointer type to tell a mouse from a pen's button: the pen seen a moment ago decides.
    if (!(e as Partial<PointerEvent>).pointerType && e.timeStamp - penAt < PEN_MENU_MS) return;
    if (readonly || split || drag || !oncontext) return;
    const p = pagePoint(e);
    if (tools.mode === 'select') {
      const tolerance = 6 / view.scale;
      const frame = hitObject(doc.note, p, tolerance, doc.activeLayer);
      const stroke = frame === null ? hitStroke(onLayer(doc.note, doc.activeLayer), p, tolerance) : null;
      const selected = frame !== null ? objectSelection(doc).includes(frame) : stroke !== null && doc.selection.includes(stroke);
      if ((frame !== null || stroke !== null) && !selected) {
        onselect(select(doc, stroke === null ? [] : [stroke], frame === null ? [] : [frame]));
      }
    }
    oncontext({ at: { x: e.clientX, y: e.clientY }, page: p });
  }

  function leave(e: PointerEvent) {
    hover = null;
    eraserEnd = false;
    if (e.pointerType === 'pen') {
      presence.gone(pointerId(e));
      barrelSpent = false;
    }
  }

  /** Shift or Alt pressed or let go while a shape is dragged: the preview follows without waiting for the pointer to move. */
  function shapeKeys(e: KeyboardEvent) {
    if (drag?.kind !== 'shape' || (e.key !== 'Shift' && e.key !== 'Alt')) return;
    drag.shift = e.shiftKey;
    drag.alt = e.altKey;
    scheduleLive();
  }

  function finish(e: PointerEvent, cancelled: boolean) {
    if (!drag || pointerId(e) !== drag.id) return;
    const d = drag;
    drag = null;
    dragKind = null;
    grabbingFinger = false;
    if (frame && typeof cancelAnimationFrame !== 'undefined') cancelAnimationFrame(frame);
    frame = 0;
    switch (d.kind) {
      case 'pen':
        // Told first: the doc that gets the stroke is what the projection compares with next.
        oninprogress?.({ kind: 'end', id: d.stroke, committed: !cancelled });
        if (!cancelled) {
          onchange(addStroke(doc, { tool: tools.tool, color: { ...tools.color }, width: tools.width, points: d.points }));
        }
        livePath = '';
        break;
      case 'eraser':
        if (!cancelled && transient && transient !== doc) onchange(transient);
        transient = null;
        break;
      case 'shape': {
        livePath = '';
        if (cancelled) break;
        // The keys held as the pointer is let go count, and the shape takes the time the drag took.
        d.end = pagePoint(e);
        d.shift = e.shiftKey;
        d.alt = e.altKey;
        const stroke = shapeStroke(d, d.base, shapeDuration(e.timeStamp - d.t0, strokeClock !== null));
        if (stroke) onchange(addStroke(doc, stroke));
        break;
      }
      case 'lasso': {
        lasso = null;
        marquee = null;
        if (d.barrel) barrelSpent = barrelHeld(e);
        if (cancelled) break;
        const bounds = boundsOfPoints(d.points);
        // The selection takes strokes and objects of the chosen layer only.
        const chosen = onLayer(doc.note, doc.activeLayer);
        let picked: number[];
        let pickedObjects: number[];
        if (!bounds || Math.max(bounds.width, bounds.height) * view.scale < 4) {
          // A click: a text frame is above the strokes of its layer.
          const frame = hitObject(doc.note, d.points[0], 6 / view.scale, doc.activeLayer);
          const hit = frame === null ? hitStroke(chosen, d.points[0], 6 / view.scale) : null;
          picked = hit === null ? [] : [hit];
          pickedObjects = frame === null ? [] : [frame];
        } else {
          // The rectangle takes what a lasso along its edge would (the same rules, so the same things for the same area).
          const area = d.box && bounds ? corners(bounds) : d.points;
          picked = selectInLasso(chosen, area);
          pickedObjects = objectsInLasso(doc.note, area, doc.activeLayer);
        }
        const combineWith = (current: readonly number[], found: number[]) =>
          d.combine === 'add' ? [...current, ...found] : d.combine === 'remove' ? current.filter((i) => !found.includes(i)) : found;
        const next = combineWith(doc.selection, picked);
        const nextObjects = combineWith(objectSelection(doc), pickedObjects);
        onselect(select(doc, next, nextObjects));
        barrelPicked = !!d.barrel && next.length + nextObjects.length > 0;
        break;
      }
      case 'zone': {
        lasso = null;
        const bounds = boundsOfPoints(d.points);
        if (!cancelled && d.points.length >= 3 && bounds && Math.max(bounds.width, bounds.height) * view.scale >= 8) {
          onzone?.(d.points.map((p): [number, number] => [p.x, p.y]));
        }
        break;
      }
      case 'move':
      case 'scale':
        // Brought back to where it was, the selection is not changed.
        if (!cancelled && d.transform && !isNoTransform(d.transform, view.scale)) onchange(transformSelection(doc, toAffine(d.transform)));
        dragAffine = null;
        break;
      case 'wrap':
        if (!cancelled && transient && transient !== doc) onchange(transient);
        transient = null;
        break;
      case 'crop': {
        const rect = cropRect && intersection(cropRect, { x: 0, y: 0, width: page.width, height: page.height });
        cropRect = null;
        if (!cancelled && rect && rect.width >= MIN_CROP && rect.height >= MIN_CROP) {
          onchange(crop(doc, rect));
          oncropped?.();
        }
        break;
      }
      case 'text': {
        const at = local(e);
        if (!cancelled && Math.hypot(at.x - d.screen.x, at.y - d.screen.y) < TAP_PX) pageTap(d.start, d.bookmark);
        break;
      }
      case 'pan':
        break;
    }
  }
</script>

<svelte:window onkeydown={shapeKeys} onkeyup={shapeKeys} />

<div class="stage" bind:this={stage}>
  <svg
    bind:this={svg}
    class="canvas mode-{split?.tracing ? 'zone' : tools.mode}"
    class:space={spacePan}
    class:eraser-end={eraserEnd}
    class:dragging={dragKind === 'pan'}
    role="application"
    aria-label={t('editor.canvas')}
    viewBox="{box.x} {box.y} {box.width} {box.height}"
    preserveAspectRatio="none"
    data-page-width={page.width}
    data-page-height={page.height}
    data-view="{view.scale} {view.x} {view.y}"
    {onpointerdown}
    {onpointermove}
    onpointerup={(e) => release(e, false)}
    onpointercancel={(e) => release(e, true)}
    onlostpointercapture={(e) => {
      // The capture of a child that had it implicitly (a finger on a stroke) is not the gesture's end.
      if (e.target === e.currentTarget) release(e, true);
    }}
    onpointerleave={leave}
    {oncontextmenu}
    {ondblclick}
  >
    <rect class="sheet" x="0" y="0" width={page.width} height={page.height} />
    {#if background}
      <image href={background} x="0" y="0" width={page.width} height={page.height} preserveAspectRatio="none" />
    {/if}
    <g class="ink">
      {#each items as item}
        {#if item.bookmark}
          <g
            data-object={item.i}
            data-bookmark={item.bookmark.label}
            class="bookmark"
            class:editing={bookmarkEditing?.index === item.i}
            class:split-kept={item.side === 'kept'}
            class:split-moved={item.side === 'moved'}
            transform={itemTransform(item)}
          >
            <title>{item.bookmark.label}</title>
            <rect class="bookmark-chip" x="0" y="0" width={item.bookmark.look.width} height={item.bookmark.look.height} rx="120" />
            <path class="bookmark-flag" d={item.bookmark.look.flag} />
            <path
              class="bookmark-label"
              d={item.d}
              fill-rule="nonzero"
              transform="translate({item.bookmark.look.textX} {item.bookmark.look.textY})"
            />
          </g>
        {:else if item.object}
          <path
            d={item.d}
            fill={item.fill}
            fill-rule="nonzero"
            data-object={item.i}
            data-kind={item.kind}
            class="text-frame"
            class:editing={editing?.index === item.i}
            class:split-kept={item.side === 'kept'}
            class:split-moved={item.side === 'moved'}
            transform={itemTransform(item)}
          />
        {:else}
          <path
            d={item.d}
            fill={item.fill}
            fill-opacity={item.alpha}
            fill-rule="nonzero"
            data-stroke={item.i}
            class:highlighter={item.highlighter}
            class:screened={item.screened}
            class:split-kept={item.side === 'kept'}
            class:split-moved={item.side === 'moved'}
            class:straighten-faded={item.faded}
            transform={itemTransform(item)}
          />
        {/if}
      {/each}
      {#if livePath}
        <path
          class="live"
          class:highlighter={tools.tool === 'highlighter'}
          class:screened={zoneAt(ground, liveStart).dark}
          d={livePath}
          fill={cssColor(inkColor(ground, tools.tool, tools.color, liveStart))}
          fill-opacity={toolOpacity(tools.tool)}
          fill-rule="nonzero"
        />
      {/if}
    </g>
    {#if previewLines.length > 0}
      <g class="straighten-preview" data-slot="straighten-preview" pointer-events="none">
        {#each previewLines as d}
          <path {d} fill="none" />
        {/each}
      </g>
    {/if}
    {#if selectionBox}
      <rect
        class="selection"
        x={selectionBox.x}
        y={selectionBox.y}
        width={selectionBox.width}
        height={selectionBox.height}
      />
      {#if tools.mode === 'select' || barrelActive}
        {#each corners(selectionBox) as c}
          <rect
            class="handle"
            x={c.x - HANDLE_PX / 2 / view.scale}
            y={c.y - HANDLE_PX / 2 / view.scale}
            width={HANDLE_PX / view.scale}
            height={HANDLE_PX / view.scale}
          />
        {/each}
        {#if wrapFrame}
          {#each ['left', 'right'] as const as side}
            {@const h = wrapFrame.handles[side]}
            {@const long = (HANDLE_PX * 2.2) / view.scale}
            {@const thin = (HANDLE_PX * 0.8) / view.scale}
            <rect
              class="handle wrap-handle"
              class:flat={!wrapUpright}
              data-slot="wrap-handle-{side}"
              x={h.x - (wrapUpright ? thin : long) / 2}
              y={h.y - (wrapUpright ? long : thin) / 2}
              width={wrapUpright ? thin : long}
              height={wrapUpright ? long : thin}
              rx={thin / 2}
            >
              <title>{t('editor.text.wrapHandle')}</title>
            </rect>
          {/each}
        {/if}
      {/if}
    {/if}
    {#if lasso}
      <polyline class="lasso" class:removing={lassoRemoves} points={lasso.map((p) => `${p.x},${p.y}`).join(' ')} />
    {/if}
    {#if marquee}
      <rect class="lasso marquee" class:removing={lassoRemoves} x={marquee.x} y={marquee.y} width={marquee.width} height={marquee.height} />
    {/if}
    {#if cropRect}
      <rect class="crop" x={cropRect.x} y={cropRect.y} width={cropRect.width} height={cropRect.height} />
    {/if}
    {#if split?.zone}
      <polygon class="split-zone" points={split.zone.map(([x, y]) => `${x},${y}`).join(' ')} />
    {/if}
    {#if hover && (tools.mode === 'eraser' || eraserEnd) && !split && !readonly}
      <circle class="eraser" cx={hover.x} cy={hover.y} r={tools.eraserRadius} />
    {/if}
    {#if projected}
      <rect
        class="projected"
        data-slot="projected-area"
        x={projected.x}
        y={projected.y}
        width={projected.width}
        height={projected.height}
        pointer-events="none"
      />
    {/if}
  </svg>
  {#if editing && editedObject}
    {#key editing.session}
      <TextField
        object={editedObject}
        color={inkColor(ground, null, editedObject.color, objectCentre(editedObject))}
        {view}
        engine={ink.text}
        caret={editing.caret}
        oninput={(text) => ontextinput?.(text)}
        onblur={() => ontextblur?.()}
      />
    {/key}
  {/if}
  {#if panelPlace && equationPanel}
    {@render equationPanel(panelPlace, ground)}
  {/if}
  {#if bookmarkEditing && editedBookmark}
    {#key bookmarkEditing.session}
      <BookmarkField
        label={editedBookmark.label}
        box={objectBounds(editedBookmark)}
        {view}
        {viewport}
        oninput={(label) => onbookmarkinput?.(label)}
        onenter={() => onbookmarkenter?.()}
        onblur={() => onbookmarkblur?.()}
      />
    {/key}
  {/if}
  <div class="zoom" role="group" aria-label={t('editor.zoom.label')}>
    <button class="button ghost" type="button" title={t('editor.zoom.out')} aria-label={t('editor.zoom.out')} onclick={() => zoomBy(1 / 1.25)}>−</button>
    <span class="zoom-level" aria-live="polite">{t('editor.zoom.level', { percent: zoomPercent })}</span>
    <button class="button ghost" type="button" title={t('editor.zoom.in')} aria-label={t('editor.zoom.in')} onclick={() => zoomBy(1.25)}>+</button>
    <button class="button ghost" type="button" onclick={fit}>{t('editor.zoom.fit')}</button>
    <button class="button ghost" type="button" data-action="fit-width" title={t('editor.zoom.fitWidthTitle')} onclick={fitWidth}>{t('editor.zoom.fitWidth')}</button>
    {#if !readonly}
      <button
        class="button ghost"
        type="button"
        data-action="finger-draw"
        aria-pressed={touchPrefs.drawWithFinger}
        class:on={touchPrefs.drawWithFinger}
        title={t('editor.touch.drawTitle')}
        onclick={() => touchPrefs.set(!touchPrefs.drawWithFinger)}>{t('editor.touch.draw')}</button
      >
    {/if}
  </div>
</div>

<style>
  .stage {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    background: var(--surface-2);
  }

  .canvas {
    display: block;
    width: 100%;
    height: 100%;
    touch-action: none;
    user-select: none;
  }

  .mode-pen,
  .mode-line,
  .mode-rectangle,
  .mode-ellipse,
  .mode-crop,
  .mode-zone {
    cursor: crosshair;
  }

  .mode-eraser,
  .eraser-end {
    cursor: none;
  }

  .mode-text {
    cursor: text;
  }

  .mode-equation {
    cursor: cell;
  }

  .mode-bookmark {
    cursor: cell;
  }

  /* A bookmark is on the page, which stays white whatever the theme: its colours are the page's. */
  .bookmark-chip {
    fill: #fff6dd;
    stroke: #d9a526;
    stroke-width: 1.2px;
    vector-effect: non-scaling-stroke;
  }

  .bookmark-flag {
    fill: #c2410c;
  }

  .bookmark-label {
    fill: #3d2a00;
  }

  .bookmark.editing .bookmark-chip {
    stroke: var(--accent);
    stroke-width: 2px;
  }

  .mode-pan,
  .space {
    cursor: grab;
  }

  .dragging {
    cursor: grabbing;
  }

  .sheet {
    fill: #fff;
    stroke: var(--border);
    stroke-width: 1px;
    vector-effect: non-scaling-stroke;
  }

  .highlighter {
    mix-blend-mode: multiply;
  }

  /* A highlighter multiplied with a dark page is nearly invisible: it is screened there, as in the exports and the live view. */
  .highlighter.screened {
    mix-blend-mode: screen;
  }

  .selection,
  .crop {
    fill: rgb(47 111 223 / 6%);
    stroke: var(--accent);
    stroke-width: 1.5px;
    stroke-dasharray: 6 4;
    vector-effect: non-scaling-stroke;
  }

  .crop {
    fill: rgb(47 111 223 / 12%);
  }

  .split-kept,
  .straighten-faded {
    opacity: 0.3;
  }

  .straighten-preview path {
    stroke: var(--accent);
    stroke-width: 2px;
    stroke-dasharray: 6 4;
    stroke-linecap: round;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .split-moved {
    stroke: var(--accent);
    stroke-width: 3px;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .split-zone {
    fill: rgb(47 111 223 / 10%);
    stroke: var(--accent);
    stroke-width: 2px;
    vector-effect: non-scaling-stroke;
    pointer-events: none;
  }

  .handle {
    fill: var(--surface);
    stroke: var(--accent);
    stroke-width: 1.5px;
    vector-effect: non-scaling-stroke;
    cursor: nwse-resize;
  }

  /* The side handles of a text frame: its width (where its lines wrap). */
  .handle.wrap-handle {
    fill: var(--accent);
    cursor: ew-resize;
  }

  .handle.wrap-handle.flat {
    cursor: ns-resize;
  }

  .lasso {
    fill: rgb(47 111 223 / 8%);
    stroke: var(--accent);
    stroke-width: 1.5px;
    stroke-dasharray: 4 3;
    vector-effect: non-scaling-stroke;
  }

  .lasso.removing {
    fill: rgb(180 35 24 / 8%);
    stroke: var(--danger);
  }

  .eraser {
    fill: rgb(255 255 255 / 35%);
    stroke: var(--muted);
    stroke-width: 1px;
    vector-effect: non-scaling-stroke;
    pointer-events: none;
  }

  /* What the class sees on the projector (M17, O5): a dashed frame, never in the way of the pen. */
  .projected {
    fill: none;
    stroke: var(--accent);
    stroke-width: 2px;
    stroke-dasharray: 8 5;
    vector-effect: non-scaling-stroke;
    pointer-events: none;
  }

  .zoom {
    position: absolute;
    right: 0.75rem;
    bottom: 0.75rem;
    display: flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.2rem;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .zoom .button {
    padding: 0.25rem 0.6rem;
  }

  .zoom .on {
    border-color: var(--accent);
    background: rgb(47 111 223 / 12%);
  }

  .zoom-level {
    min-width: 4.5rem;
    color: var(--muted);
    font-size: 0.875rem;
    text-align: center;
  }
</style>
