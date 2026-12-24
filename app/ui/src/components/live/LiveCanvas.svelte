<script lang="ts">
  /**
   * The live page on a `<canvas class="live-canvas">` (docs/design/tablet-live-classroom.md,
   * "Interface"). `preview`: the whole page with the projected area drawn on it; a drag moves
   * the area and the wheel zooms it (control window). `presentation`: the projected area fills
   * the canvas (presentation window).
   *
   * Drawing is `lib/live-render.ts`; this component sizes the canvas (CSS pixels ×
   * `devicePixelRatio`), loads the paper (`render_background`; `live_page_background` for a
   * page with a background image, whose pixels the session holds), and paints on the next
   * animation frame after a change, then records the latency of the points it painted: the
   * interface part when the drawing ends, the end-to-end figure at the start of the next frame
   * (`lib/latency.ts`).
   * Attributes for tests: `data-strokes` (strokes of the page, the one in progress included),
   * `data-page` (`n/N`), `data-full-redraws` and `data-partial-redraws` (`lib/perf.ts`) and, since M17, the ones the
   * journeys read in the projected windows: `data-drawn` (strokes drawn: visible layers only, the one in progress
   * included), `data-paper` (`white|cream|kraft|slate|custom`: the effective paper, slate under the blackboard),
   * `data-template`, `data-image` (the name of the image shown, empty without one and under the blackboard, which hides it), `data-paper-ready` (`true` once the
   * picture of the current paper is drawn), `data-zoom` (the view's zoom).
   *
   * The paper (M17): keyed on the page, the effective background, the placement of the image shown and the key of its pixels
   * (`LiveState.imagePixels`), so that another file placed alike is drawn again; rendered by `paper` when the window
   * has its own way (the editor's projection window renders its staged pixels), else by `live_page_background` for a
   * page with an image and `render_background` for the others, the page's under the blackboard included. With an image,
   * the mean colour of the picture where the image is, is the ground of the ink written there (`lib/ink-ground.ts`). `interactive` false (the editor's projection window)
   * shows the page and nothing else: no marks, no pinch, no wheel; the pointer only wakes the window's cursor.
   *
   * Pen and touch (docs/design/tablet-live-classroom.md, "M8: pen and touch"). `preview`: a
   * finger drags the projected area as the mouse does, two fingers pinch it (zoom and move), a
   * double tap shows the whole page. `presentation`: the pen, a finger or the mouse write
   * temporary marks over the page (the back of the pen erases them; they are not saved and go
   * with the page), two fingers pinch the projected area. A finger is ignored while a pen is in
   * contact or hovering (palm rejection). `onmarkschange` reports every change of the marks, the
   * one in progress included, for the window to pass them on to the viewers of the share.
   *
   * Selecting (M12, control window only, `tool` = `select`): the mouse and the pen draw a rectangle or a lasso (`way`), or click a
   * stroke (`lib/live-select.svelte.ts`), instead of dragging the projected area; Shift adds to the
   * selection and Ctrl removes from it. Only strokes of the chosen layer are picked (M14). A finger and the
   * wheel keep navigating. The result goes to `onselect`; the chosen strokes (`selection`, indices of the
   * finished strokes) and the lasso being drawn are painted over the page in this window only
   * (`LiveRenderer`, apart from its cache).
   *
   * Moving and resizing the selection (control window, `tool` = `select`, `ontransform`): with strokes chosen, a press
   * on a corner handle of their frame resizes them around the opposite corner, a press inside the frame (or a margin
   * around it) moves them, with the pen, a finger or the mouse (`lib/selection-grab.ts`: the reach of a handle and of the
   * margin grows from the mouse to the pen to the finger); anywhere else the mouse and the pen draw a lasso and a finger
   * navigates; with Shift, Ctrl or Meta it is always a lasso. A press that does not go `CLICK_PX` changes nothing. While
   * it moves, the strokes are drawn lifted, where the drag has them (`Scene.lift`), the page below without them; the
   * projector and the share see nothing until the release, which asks `ontransform` for the edit. The preview then stays
   * where the drag left it until the session's event for it is applied (or the call failed), so that the strokes never
   * show at their old place for a frame. Esc, `pointercancel`, a lost capture, a second finger, a change of page or of
   * tool drop the gesture: the strokes stay where they were and nothing is sent.
   *
   * The computer's hand (M14, control window only, `computer`: `lib/live-computer.ts`). With `tool` = `pen`
   * the pen's tip and the mouse's left button write on the chosen layer (the computer's): the window draws
   * its own stroke at once (`LiveComputer.locals`) and sends the samples, coalesced events included, those
   * closer than half a screen pixel to the previous one dropped. The pen's eraser end erases whole strokes of
   * the chosen layer whatever the tool, within `MARK_ERASER_PX` screen pixels, with a ring of that size around
   * it. A pen down while the chosen layer is hidden calls `onblocked` and writes nothing. A finger always
   * navigates (never ink), the wheel always zooms; a finger is ignored while a pen is near (`PenPresence`).
   * `pointercancel`, a lost capture, a second finger and a page change drop the gesture under way.
   * The presentation records the latency of the computer's points apart (`computerLatency`).
   */
  import { untrack } from 'svelte';
  import { api } from '../../lib/api';
  import { boundsOfPoints, type Rect, type Vec } from '../../lib/editor/geometry';
  import { onLayer } from '../../lib/editor/hit';
  import { PenPresence, TouchGestures, inkPressure, pointerKind, type PointerKind, type TouchAction } from '../../lib/gestures';
  import type { Ink, InkPoint } from '../../lib/ink';
  import { effectiveBackground, effectiveImage, groundOf, meanColor, zoneAt, type Rgb } from '../../lib/ink-ground';
  import { wallClock, type LatencyRecorder, type PendingSample } from '../../lib/latency';
  import type { ComputerSample, LiveViewState } from '../../lib/live';
  import type { LiveComputer } from '../../lib/live-computer';
  import {
    LiveRenderer,
    backgroundPixels,
    buildScene,
    sceneTransform,
    type Ctx2D,
    type Surface,
  } from '../../lib/live-render';
  import type { LiveState } from '../../lib/live-state.svelte';
  import { MARK_ERASER_PX, eraseMarks, markStyle, newMark } from '../../lib/live-marks';
  import { CLICK_PX, pickStrokes, type Combine } from '../../lib/live-select.svelte';
  import type { SelectWay } from '../../lib/editor/state';
  import { exposeRepaints, noteLiveRedraw } from '../../lib/perf';
  import {
    MAX_SCALE,
    corners,
    grabAt,
    isNoTransform,
    moveTransform,
    resizeCursor,
    resizeFactor,
    scaleTransform,
    selectionFrame,
    type Grab,
    type PageTransform,
  } from '../../lib/selection-grab';
  import {
    DEFAULT_ASPECT,
    moveViewTo,
    pinchPresentationView,
    pinchPreviewView,
    projectedArea,
    screenToPage,
    wholePage,
    zoomView,
    type Size,
  } from '../../lib/live-view';
  import type { Background, Layer, PageSize, Stroke } from '../../lib/note';

  let {
    live,
    ink,
    mode,
    label,
    aspect = DEFAULT_ASPECT,
    latency = null,
    onview,
    onmarks,
    onmarkschange,
    tool = 'none',
    way = 'lasso',
    selection = [],
    onselect,
    ontransform,
    computer,
    onblocked,
    computerLatency = null,
    interactive = true,
    paper,
  }: {
    live: LiveState;
    ink: Ink | null;
    mode: 'preview' | 'presentation';
    /** Accessible name of the canvas. */
    label: string;
    /** Preview: shape (width / height) of the projected area. */
    aspect?: number;
    /** Records the latency of the tablet's points painted. */
    latency?: LatencyRecorder | null;
    /** Presentation: records the latency of the computer's points painted. */
    computerLatency?: LatencyRecorder | null;
    /** The user moved or zoomed the projected area (preview: drag, wheel, pinch; presentation: pinch). */
    onview?: (view: LiveViewState) => void;
    /** Presentation: the number of marks written over the page changed. */
    onmarks?: (count: number) => void;
    /** Presentation: the marks changed, or the mark being written grew (its points change in place). */
    onmarkschange?: (marks: readonly Stroke[], current: Stroke | null) => void;
    /**
     * Preview: the computer's tool. `select`: the mouse and the pen choose strokes; `pen`: they write on the
     * chosen layer; `none`: they move the projected area.
     */
    tool?: 'none' | 'select' | 'pen';
    /**
     * Preview, `select`: how a drag chooses strokes: a rectangle (from one corner to the opposite one) or a lasso (a free
     * outline). Both are drawn by the lasso's overlay (a rectangle is its closed outline) and take what a lasso along
     * the rectangle would (`pickStrokes`).
     */
    way?: SelectWay;
    /** Preview: the chosen strokes (indices of the finished strokes; a new array at each change). */
    selection?: readonly number[];
    /** Preview: a lasso or a click ended; `picked` is empty when it found nothing. */
    onselect?: (picked: number[], combine: Combine) => void;
    /**
     * Preview: the selection was moved or resized (released after a real change): asks for the edit and answers
     * whether it went through. Absent: the selection cannot be taken hold of.
     */
    ontransform?: (transform: PageTransform) => Promise<boolean> | boolean;
    /** Preview: the control window's queue, pen and eraser (absent in the presentation). */
    computer?: LiveComputer;
    /** Preview: the pen came down while the chosen layer is hidden (nothing is written). */
    onblocked?: () => void;
    /**
     * Presentation (M17, the editor's projection window): false shows the page and nothing else: no marks,
     * no pinch, no wheel, the pointer only wakes the cursor (the window's own listeners, not this canvas's). Default true.
     */
    interactive?: boolean;
    /**
     * Renders the paper (PNG data URL) of `page` with `background`, `widthPx` wide. Default: `live_page_background`
     * for a page with an image, else `render_background`. The editor's projection window passes
     * `api.renderBackground` with the editor's staged pixels.
     */
    paper?: (page: PageSize, background: Background, widthPx: number) => Promise<string>;
  } = $props();

  /** jsdom (tests) has no layout: a nominal size. */
  const NOMINAL: Record<'preview' | 'presentation', Size> = {
    preview: { width: 800, height: 560 },
    presentation: { width: 1280, height: 720 },
  };

  let box = $state<HTMLDivElement>();
  let canvas = $state<HTMLCanvasElement>();
  let size = $state.raw<Size>(nominalSize());
  let pixelRatio = $state(currentPixelRatio());
  let dragging = $state(false);
  /** The rendered paper once loaded, and what it was rendered for. */
  let backgroundImage: HTMLImageElement | null = null;
  /**
   * The mean colour of the paper's picture where the page's image is, and which image it was taken from (the note and
   * the key of its pixels); null: the ink goes by the paper's colour everywhere. The same image drawn again (moved,
   * another opacity, shown again after the blackboard) keeps it until its new picture is there.
   */
  let imageTone: Rgb | null = null;
  let imageToneFor = '';
  /** The picture on its way is the first of its paper: its tone is to be taken. */
  let toneWanted = false;
  let backgroundFor = '';
  /** The picture of the current paper is drawn (`data-paper-ready`); false from a change of paper until its picture shows. */
  let paperReady = $state(false);
  /** Bumped by each paper request: only the latest one is shown. */
  let backgroundRequest = 0;
  let context: Ctx2D | null = null;
  let scheduled = false;
  let destroyed = false;
  let drag: { id: number; offset: Vec } | null = null;
  /** Marks written over the presentation (page units), the one in progress, and the gesture writing or erasing. */
  let marks: readonly Stroke[] = [];
  let markCurrent: Stroke | null = null;
  let markDrag: { id: number; kind: 'write' | 'erase'; t0: number } | null = null;
  /**
   * The lasso being drawn with the mouse or the pen (page units; the points grow in place). `box`: a rectangle, whose
   * `points` are the two corners (the press, and where the pointer is now).
   */
  let lassoDrag: { id: number; points: Vec[]; combine: Combine; box: boolean } | null = null;
  /** The selection taken hold of: what it took (`grab`), where the press was, and the map the drag has made so far. */
  let grabDrag: {
    id: number;
    /** Whose it is: a finger's (or a palm's) grab is dropped when the pen comes near. */
    kind: PointerKind;
    grab: Grab;
    /** The selection's frame when it was taken hold of (page units). */
    box: Rect;
    start: Vec;
    startScreen: Vec;
    indices: readonly number[];
    /** What the drag was made against: another selection or another edit of the page drops it. */
    selection: readonly number[];
    generation: number;
    moved: boolean;
    transform: PageTransform;
  } | null = null;
  /**
   * A move or a resize asked for and not yet applied by the session: the strokes stay drawn where the drag left them
   * until the page's edit (a new `generation`) is applied, the call fails, or `HELD_MS` pass.
   */
  let held: { indices: readonly number[]; selection: readonly number[]; transform: PageTransform; generation: number; timer?: ReturnType<typeof setTimeout> } | null = null;
  /** The cursor over the selection's frame (the mouse): where a press would take hold of it. */
  let grabCursor = $state<'move' | 'nwse-resize' | 'nesw-resize' | null>(null);
  /** The selection's frame as the hit tests use it, found again when the selection or the strokes change. */
  let frameFor: { selection: readonly number[]; generation: number; layers: readonly Layer[]; box: Rect | null } | null = null;
  /** The computer's pen writing (its last sample, page units), and its eraser end erasing. */
  let penDrag: { id: number; kind: PointerKind; last: Vec } | null = null;
  let eraseDrag: { id: number } | null = null;
  const presence = new PenPresence();
  const fingers = new TouchGestures();
  /** Bumped when the window is hidden or shown: frames awaited across that say nothing. */
  let visibilityEpoch = 0;

  const renderer = new LiveRenderer(createSurface);
  /** The preview of a move is kept at most this long (ms) once the call is answered, waiting for the page's event. */
  const HELD_MS = 2000;

  /** The paper shown: the page's own, slate under the blackboard, which hides the page's image. */
  const shown = $derived(effectiveBackground(live.background, live.view.board));
  const shownImage = $derived(effectiveImage(live.pageImage, live.view.board));
  const paperName = $derived(typeof shown.paper === 'string' ? shown.paper : 'custom');
  /** Strokes drawn: those of visible layers, the ones in progress included (`data-drawn`). */
  const drawn = $derived.by(() => {
    void live.strokeCount;
    void live.revision;
    const layers = live.layers;
    const visible = (stroke: Stroke) => layers[stroke.layer]?.visible !== false;
    let count = 0;
    for (const stroke of live.strokes) if (visible(stroke)) count += 1;
    for (const stroke of [live.current, live.computerCurrent]) if (stroke && visible(stroke)) count += 1;
    return count;
  });

  function nominalSize(): Size {
    return NOMINAL[mode];
  }

  function currentPixelRatio(): number {
    return typeof window !== 'undefined' && window.devicePixelRatio > 0 ? window.devicePixelRatio : 1;
  }

  function createSurface(): Surface | null {
    if (typeof document === 'undefined') return null;
    const offscreen = document.createElement('canvas');
    const ctx = offscreen.getContext('2d');
    if (!ctx) return null;
    return {
      image: offscreen,
      ctx,
      resize(width, height) {
        offscreen.width = width;
        offscreen.height = height;
      },
    };
  }

  function schedule() {
    if (scheduled) return;
    scheduled = true;
    if (typeof requestAnimationFrame === 'undefined') {
      paint();
      return;
    }
    requestAnimationFrame(paint);
  }

  /**
   * One frame: draw, take the end of the drawing for the points it shows (interface part), and
   * count them as displayed when the next frame begins (end to end).
   */
  function paint() {
    scheduled = false;
    const el = canvas;
    if (!el || destroyed) return;
    context ??= el.getContext('2d');
    if (!context) {
      live.takeUnpainted();
      live.takeUnpaintedComputer();
      return;
    }
    const width = Math.max(1, Math.round(size.width * pixelRatio));
    const height = Math.max(1, Math.round(size.height * pixelRatio));
    if (el.width !== width) el.width = width;
    if (el.height !== height) el.height = height;
    const startedAt = performance.now();
    settleGrab();
    const report = renderer.paint(
      context,
      buildScene(live, {
        mode,
        viewport: size,
        pixelRatio,
        aspect,
        backgroundImage,
        imageRect: shownImage?.rect,
        imageTone,
        marks,
        markCurrent,
        selection,
        lasso: lassoDrag ? (lassoDrag.box ? boxOutline(lassoDrag.points) : lassoDrag.points) : null,
        lift: liftNow(),
        handles: tool === 'select' && !!ontransform,
        localComputer: computer?.locals(),
        eraser: computer?.eraser.ring ?? null,
      }),
    );
    noteLiveRedraw(el, report, startedAt);
    const drawEnd = wallClock();
    const painted = live.takeUnpainted();
    const paintedComputer = live.takeUnpaintedComputer();
    // Points drawn without their outline (geometry still loading) or in a hidden window say
    // nothing about the latency.
    if (!ink || document.hidden) return;
    record(latency, painted, drawEnd);
    record(computerLatency, paintedComputer, drawEnd);
  }

  /** The interface part of `painted` now, the end-to-end figure when the next frame begins. */
  function record(recorder: LatencyRecorder | null, painted: PendingSample[], drawEnd: number) {
    if (!recorder || painted.length === 0) return;
    recorder.painted(painted, drawEnd);
    afterNextFrame(() => recorder.presented(painted, wallClock()));
  }

  /**
   * Runs `then` at the start of the next animation frame, the closest the page gets to the
   * moment the frame just drawn reaches the screen. Dropped if the window was hidden meanwhile.
   */
  function afterNextFrame(then: () => void) {
    if (typeof requestAnimationFrame === 'undefined') {
      then();
      return;
    }
    const epoch = visibilityEpoch;
    requestAnimationFrame(() => {
      if (!destroyed && epoch === visibilityEpoch && !document.hidden) then();
    });
  }

  $effect(() => {
    if (canvas) exposeRepaints(canvas, paint, () => renderer.invalidate());
  });

  // Every change of the session asks for a frame.
  $effect(() => {
    const stop = live.subscribe(schedule);
    schedule();
    return () => {
      stop();
      destroyed = true;
    };
  });

  // Geometry module, size, shape of the projected area: draw again.
  $effect(() => {
    renderer.setInk(ink);
    void size;
    void pixelRatio;
    void aspect;
    void selection;
    schedule();
  });

  // Turning the tool off, or turning the page, drops the lasso being drawn, and the selection taken hold of.
  $effect(() => {
    void live.pageIndex;
    void live.noteId;
    void tool;
    untrack(() => {
      if (lassoDrag) lassoDrag = null;
      grabDrag = null;
      clearHeld();
      grabCursor = null;
      schedule();
    });
  });

  // The computer's local strokes and its eraser's ring are drawn here: their changes ask for a frame.
  $effect(() => {
    const hand = computer;
    if (!hand) return;
    hand.onchange = schedule;
    return () => {
      if (hand.onchange === schedule) hand.onchange = undefined;
    };
  });

  // Another page or note under the pen: the gestures under way stop (the session ended the stroke there).
  $effect(() => {
    void live.pageIndex;
    void live.noteId;
    untrack(() => {
      if (computer?.cancel()) schedule();
      penDrag = null;
      eraseDrag = null;
    });
  });

  // Follow the size of the box and the screen's pixel density.
  $effect(() => {
    const el = box;
    if (!el) return;
    const measure = () => {
      const width = el.clientWidth;
      const height = el.clientHeight;
      if (width > 0 && height > 0 && (width !== size.width || height !== size.height)) size = { width, height };
      const ratio = currentPixelRatio();
      if (ratio !== pixelRatio) pixelRatio = ratio;
    };
    measure();
    window.addEventListener('resize', measure);
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure);
    observer?.observe(el);
    return () => {
      window.removeEventListener('resize', measure);
      observer?.disconnect();
    };
  });

  // Back from a hidden window: the points received meanwhile are not latency samples.
  $effect(() => {
    const onvisibility = () => {
      visibilityEpoch += 1;
      if (!document.hidden) {
        live.takeUnpainted();
        schedule();
      }
    };
    document.addEventListener('visibilitychange', onvisibility);
    return () => document.removeEventListener('visibilitychange', onvisibility);
  });

  // The paper, rendered by Rust at the width the zoom needs (re-rendered when it doubles). The
  // picture covers the whole page and goes under the strokes in page coordinates: the image of a
  // resumed sheet, placed by Rust as in the editor, is aligned with them at every zoom. The blackboard hides that image
  // (`docs/questions.md` Q29): the picture is then the slate's.
  $effect(() => {
    const page = live.pageSize;
    const background = shown;
    const sheetImage = shownImage;
    const pixelsKey = live.imagePixels?.key ?? '';
    const render = paper;
    const transform = sceneTransform({ pageSize: page, view: live.view }, { mode, viewport: size });
    const widthPx = backgroundPixels({ page, transform, pixelRatio });
    // Two notes may place an image alike, and a file may be replaced by another of the same name and place: the note
    // and the key of the pixels tell them apart.
    const paperKey = JSON.stringify(sheetImage ? [page, background, sheetImage, live.noteId, pixelsKey] : [page, background]);
    const wanted = `${paperKey}@${widthPx}`;
    if (wanted === backgroundFor) return;
    // Another paper: the old image must not show meanwhile (the paper colour does).
    if (!backgroundFor.startsWith(paperKey + '@')) {
      backgroundImage = null;
      const imageKey = `${live.noteId}|${pixelsKey}`;
      if (sheetImage && imageKey !== imageToneFor) {
        imageTone = null;
        imageToneFor = imageKey;
      }
      toneWanted = sheetImage !== null;
      paperReady = false;
      schedule();
    }
    backgroundFor = wanted;
    const request = ++backgroundRequest;
    const current = () => !destroyed && request === backgroundRequest;
    const rendered = render
      ? render(page, background, widthPx)
      : sheetImage
        ? api.livePageBackground(live.pageIndex, page, background, widthPx)
        : api.renderBackground(page, background, widthPx);
    rendered
      .then((url) => {
        if (!current() || typeof Image === 'undefined') return;
        const image = new Image();
        const show = () => {
          if (!current()) return;
          backgroundImage = image;
          // Once per paper: the same picture at another size has the same colours.
          if (sheetImage && toneWanted) imageTone = meanColor(image, page, sheetImage.rect);
          toneWanted = false;
          paperReady = true;
          schedule();
        };
        // A photo or a page of a PDF is large: decoded before it is drawn, away from the frames
        // that show the pen.
        image.onload = () => {
          if (sheetImage && typeof image.decode === 'function') image.decode().then(show, show);
          else show();
        };
        image.src = url;
      })
      .catch(() => {
        // The paper colour stays; writing still shows.
      });
  });

  // Wheel: zoom the projected area around the pointer (a non-passive listener: no page scroll).
  $effect(() => {
    const el = canvas;
    if (!el || mode !== 'preview' || !onview || !interactive) return;
    const onwheel = (e: WheelEvent) => {
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 800 : 1;
      const factor = Math.exp(-e.deltaY * unit * 0.0015);
      onview?.(zoomView(live.view, factor, live.pageSize, aspect, pagePoint(e)));
    };
    el.addEventListener('wheel', onwheel, { passive: false });
    return () => el.removeEventListener('wheel', onwheel);
  });

  /** The pointer in CSS pixels relative to the canvas. */
  function localPoint(e: MouseEvent): Vec {
    const r = canvas?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  }

  function pagePoint(e: MouseEvent): Vec {
    return screenToPage(sceneTransform(live, { mode, viewport: size }), localPoint(e));
  }

  function pointerId(e: PointerEvent): number {
    return typeof e.pointerId === 'number' ? e.pointerId : 1;
  }

  function capture(id: number) {
    try {
      canvas?.setPointerCapture?.(id);
    } catch {
      // Synthetic events cannot be captured; moves still reach the canvas.
    }
  }

  function setMarks(next: readonly Stroke[]) {
    if (next === marks) return;
    marks = next;
    onmarks?.(next.length);
    onmarkschange?.(marks, markCurrent);
    schedule();
  }

  /** Removes every mark (and the one being written). */
  export function clearMarks() {
    markCurrent = null;
    markDrag = null;
    setMarks([]);
    onmarkschange?.(marks, null);
    schedule();
  }

  // The marks belong to a page in the way it is held: another page, or the same page turned
  // (the quick switch of the orientation, which keeps the index but swaps or flips the page),
  // removes them.
  $effect(() => {
    void live.pageIndex;
    void live.orientation;
    void live.pageSize.width;
    void live.pageSize.height;
    if (marks.length > 0 || markCurrent) clearMarks();
  });

  // The control window's pinch and double tap; the presentation's pinch.
  function applyTouch(action: TouchAction) {
    if (!onview) return;
    if (action.kind === 'pinch') {
      if (mode === 'presentation') {
        onview(pinchPresentationView(live.view, live.pageSize, size, action.from, action.to, action.factor));
      } else {
        const transform = sceneTransform(live, { mode, viewport: size });
        onview(
          pinchPreviewView(live.view, live.pageSize, aspect, screenToPage(transform, action.from), screenToPage(transform, action.to), action.factor),
        );
      }
    } else if (action.kind === 'doubleTap' && mode === 'preview') {
      onview(wholePage(live.view, live.pageSize));
    }
  }

  // A finger that took hold of the selection is not navigating: no double tap from it.
  const touchOptions = () => ({ mode: mode === 'presentation' || grabDrag ? ('draw' as const) : ('navigate' as const) });

  function sample(e: PointerEvent, kind: PointerKind, p: Vec, t0: number): InkPoint {
    return { x: p.x, y: p.y, pressure: inkPressure(kind, e.pressure), t: Math.max(0, Math.round(e.timeStamp - t0)) };
  }

  /** Starts a mark with the pen, a finger or the mouse; the back of the pen erases marks. */
  function startMark(e: PointerEvent, kind: PointerKind, id: number) {
    if (kind === 'mouse' && e.button !== 0) return;
    e.preventDefault();
    capture(id);
    const p = pagePoint(e);
    const { scale } = sceneTransform(live, { mode, viewport: size });
    if (kind === 'eraser') {
      markDrag = { id, kind: 'erase', t0: e.timeStamp };
      setMarks(eraseMarks(marks, [p], MARK_ERASER_PX / scale));
      return;
    }
    const { dark } = zoneAt(groundOf(shown.paper, shownImage?.rect, imageTone), p);
    markDrag = { id, kind: 'write', t0: e.timeStamp };
    markCurrent = newMark(markStyle(dark), sample(e, kind, p, e.timeStamp), scale);
    onmarkschange?.(marks, markCurrent);
    schedule();
  }

  /** Selecting: the mouse or the pen starts a lasso; Shift adds to the selection, Ctrl removes from it. */
  function startLasso(e: PointerEvent, id: number) {
    if (e.button !== 0) return;
    e.preventDefault();
    capture(id);
    lassoDrag = { id, points: [pagePoint(e)], combine: e.ctrlKey || e.metaKey ? 'remove' : e.shiftKey ? 'add' : 'replace', box: way === 'rectangle' };
    schedule();
  }

  /** The outline a rectangle is drawn with: its four corners, closed (the lasso's overlay draws it). */
  function boxOutline(points: readonly Vec[]): readonly Vec[] {
    const bounds = points.length > 1 ? boundsOfPoints(points) : null;
    return bounds ? [...corners(bounds), { x: bounds.x, y: bounds.y }] : points;
  }

  /**
   * The lasso, the rectangle or the click ended: the strokes of the chosen layer it picks go to `onselect`. A rectangle
   * asks what a lasso along its four corners would (a press that goes nowhere stays a click on its first point).
   */
  function endLasso(drag: { points: Vec[]; combine: Combine; box: boolean }) {
    const { scale } = sceneTransform(live, { mode, viewport: size });
    const page = onLayer({ strokes: live.strokes, layers: live.layers }, live.computerLayer);
    let gesture: readonly Vec[] = drag.points;
    if (drag.box) {
      const bounds = drag.points.length > 1 ? boundsOfPoints(drag.points) : null;
      gesture = bounds && Math.max(bounds.width, bounds.height) * scale >= CLICK_PX ? corners(bounds) : drag.points.slice(0, 1);
    }
    onselect?.(pickStrokes(page, gesture, scale), drag.combine);
  }

  /** The selection's frame (page units), or null when none of the chosen strokes shows. */
  function frame(): Rect | null {
    const known = frameFor;
    if (known && known.selection === selection && known.generation === live.generation && known.layers === live.layers) return known.box;
    const box = selectionFrame(live.strokes, live.layers, selection);
    frameFor = { selection, generation: live.generation, layers: live.layers, box };
    return box;
  }

  /** What a press of `e` would take hold of on the selection's frame: nothing with a modifier (a lasso then), or with the tool off. */
  function grabFor(e: PointerEvent, kind: PointerKind): Grab | null {
    if (mode !== 'preview' || tool !== 'select' || !ontransform || selection.length === 0 || held) return null;
    if (e.shiftKey || e.ctrlKey || e.metaKey) return null;
    const box = frame();
    if (!box) return null;
    const { scale } = sceneTransform(live, { mode, viewport: size });
    return grabAt(box, pagePoint(e), scale, kind);
  }

  function cursorOf(grab: Grab | null): typeof grabCursor {
    return grab === null ? null : grab.kind === 'move' ? 'move' : resizeCursor(grab.corner);
  }

  /** Selecting: a press on the selection's frame or one of its handles takes hold of it; false when it is neither. */
  function startGrab(e: PointerEvent, kind: PointerKind, id: number): boolean {
    if (e.button !== 0 || grabDrag) return false;
    const grab = grabFor(e, kind);
    const box = grab ? frame() : null;
    if (!grab || !box) return false;
    e.preventDefault();
    capture(id);
    grabDrag = {
      id,
      kind,
      grab,
      box,
      start: pagePoint(e),
      startScreen: localPoint(e),
      indices: selection,
      selection,
      generation: live.generation,
      moved: false,
      transform: { scale: 1, x: 0, y: 0 },
    };
    grabCursor = cursorOf(grab);
    return true;
  }

  /** The drag grows: once past a click, the strokes follow the pointer (a move), or the diagonal (a resize). */
  function dragGrab(e: PointerEvent, g: NonNullable<typeof grabDrag>) {
    if (!g.moved) {
      const at = localPoint(e);
      if (Math.hypot(at.x - g.startScreen.x, at.y - g.startScreen.y) < CLICK_PX) return;
      g.moved = true;
    }
    const p = pagePoint(e);
    if (g.grab.kind === 'move') {
      // The frame's centre stays on the page: a fast drag to the window's edge does not fling the strokes away.
      const centre = { x: g.box.x + g.box.width / 2, y: g.box.y + g.box.height / 2 };
      const dx = Math.min(live.pageSize.width, Math.max(0, centre.x + p.x - g.start.x)) - centre.x;
      const dy = Math.min(live.pageSize.height, Math.max(0, centre.y + p.y - g.start.y)) - centre.y;
      g.transform = moveTransform(dx, dy);
    } else {
      g.transform = scaleTransform(g.grab.anchor, resizeFactor(g.grab.anchor, g.start, p, MAX_SCALE));
    }
    schedule();
  }

  /**
   * A finger's (or palm's) grab goes when the pen comes into range: the strokes go back, nothing is committed (the
   * pen's own gesture, a lasso or a grab, is what the user means).
   */
  function dropTouchGrab() {
    if (grabDrag?.kind !== 'touch') return;
    grabDrag = null;
    schedule();
  }

  /** The press is up after a real drag: the edit is asked for, and the preview stays until the session has applied it. */
  function endGrab(g: NonNullable<typeof grabDrag>) {
    const { scale } = sceneTransform(live, { mode, viewport: size });
    if (!ontransform || isNoTransform(g.transform, scale)) {
      schedule();
      return;
    }
    clearHeld();
    const mine = { indices: g.indices, selection: g.selection, transform: g.transform, generation: g.generation };
    held = mine;
    schedule();
    let answer: Promise<boolean>;
    try {
      answer = Promise.resolve(ontransform(g.transform));
    } catch {
      answer = Promise.resolve(false);
    }
    const settled = (went: boolean) => {
      if (held !== mine) return;
      // Refused: the strokes go back. Done: the event may be on its way, or may have been applied already.
      if (!went || live.generation !== mine.generation) clearHeld();
      else held.timer = setTimeout(clearHeld, HELD_MS);
    };
    answer.then(settled, () => settled(false));
  }

  function clearHeld() {
    if (!held) return;
    clearTimeout(held.timer);
    held = null;
    schedule();
  }

  /**
   * Before each frame: a gesture made against strokes that are no longer those of the page (another selection, an
   * edit applied meanwhile) is dropped, and the preview of an edit the session has applied is over (the strokes are
   * where the edit put them, in this very frame).
   */
  function settleGrab() {
    if (grabDrag && (grabDrag.selection !== selection || grabDrag.generation !== live.generation)) grabDrag = null;
    if (held && (held.selection !== selection || held.generation !== live.generation)) clearHeld();
  }

  /** The selection as lifted off the page now: being dragged past a click, or waiting for the session. */
  function liftNow() {
    if (mode !== 'preview') return null;
    if (grabDrag?.moved) return { indices: grabDrag.indices, ...grabDrag.transform };
    if (held) return { indices: held.indices, ...held.transform };
    return null;
  }

  /** The session runs: the computer may write (the tablet connected or not). */
  function running(): boolean {
    return live.ready && live.state !== 'idle';
  }

  /** A sample of the computer's pen: page units, the pen's pressure (0.5 for a pressed mouse), the event's time. */
  function penSample(e: PointerEvent, kind: PointerKind, p: Vec): ComputerSample {
    return { x: p.x, y: p.y, p: inkPressure(kind, e.pressure), ms: e.timeStamp };
  }

  /** The Pen tool: the pen's tip or the mouse's left button begins a stroke on the chosen layer. */
  function startPen(e: PointerEvent, kind: PointerKind, id: number, hand: LiveComputer) {
    if (e.button !== 0) return;
    e.preventDefault();
    if (!running()) return;
    if (live.layers[live.computerLayer]?.visible === false) {
      onblocked?.();
      return;
    }
    capture(id);
    const p = pagePoint(e);
    penDrag = { id, kind, last: p };
    hand.pen.down({ pageIndex: live.pageIndex, noteId: live.noteId, layer: live.computerLayer }, penSample(e, kind, p));
    schedule();
  }

  /** The pen's eraser end, whatever the tool: whole strokes of the chosen layer within its ring. */
  function startErase(e: PointerEvent, id: number, hand: LiveComputer) {
    e.preventDefault();
    if (!running()) return;
    capture(id);
    const { scale } = sceneTransform(live, { mode, viewport: size });
    eraseDrag = { id };
    hand.eraser.down(pagePoint(e), MARK_ERASER_PX / scale);
    schedule();
  }

  /** Preview: grabs the projected area (or, outside it, centres it there first). Presentation: starts a mark. */
  function onpointerdown(e: PointerEvent) {
    // A display-only window (the editor's projection) takes nothing from the pointer.
    if (!interactive) return;
    const kind = pointerKind(e);
    const id = pointerId(e);
    if (kind === 'pen' || kind === 'eraser') {
      presence.seen(id, e.timeStamp, 'down');
      fingers.reset();
      dropTouchGrab();
    } else if (kind === 'touch') {
      if (presence.blocksTouch(e.timeStamp)) return;
      const second = fingers.down(id, localPoint(e), e.timeStamp);
      if (second) {
        // Two fingers: whatever the first one began is dropped, the pinch takes over.
        e.preventDefault();
        const dropped = markCurrent !== null;
        markCurrent = null;
        markDrag = null;
        drag = null;
        dragging = false;
        if (grabDrag) {
          grabDrag = null;
          schedule();
        }
        if (penDrag) computer?.pen.cancel();
        penDrag = null;
        if (dropped) onmarkschange?.(marks, null);
        schedule();
        return;
      }
      if (fingers.count > 1 || !fingers.has(id)) return;
    }
    if (mode === 'presentation') {
      startMark(e, kind, id);
      return;
    }
    if (kind === 'eraser') {
      if (computer) startErase(e, id, computer);
      return;
    }
    if (tool === 'select' && onselect && kind === 'touch' && startGrab(e, kind, id)) return;
    if (tool === 'select' && onselect && (kind === 'mouse' || kind === 'pen')) {
      // While an edit of the selection waits for the session, its strokes are where they were: nothing is taken.
      if (held || grabDrag) return;
      if (!startGrab(e, kind, id)) startLasso(e, id);
      return;
    }
    if (tool === 'pen' && computer && (kind === 'mouse' || kind === 'pen')) {
      startPen(e, kind, id, computer);
      return;
    }
    if (!onview || e.button !== 0) return;
    e.preventDefault();
    const p = pagePoint(e);
    const area = projectedArea(live.pageSize, live.view, aspect);
    let centre = { x: area.x + area.width / 2, y: area.y + area.height / 2 };
    const inside = p.x >= area.x && p.x <= area.x + area.width && p.y >= area.y && p.y <= area.y + area.height;
    if (!inside) {
      const view = moveViewTo(live.view, p, live.pageSize, aspect);
      onview(view);
      centre = { x: view.x, y: view.y };
    }
    drag = { id, offset: { x: centre.x - p.x, y: centre.y - p.y } };
    dragging = true;
    capture(id);
  }

  function onpointermove(e: PointerEvent) {
    if (!interactive) return;
    const kind = pointerKind(e);
    const id = pointerId(e);
    if (kind === 'pen' || kind === 'eraser') {
      presence.seen(id, e.timeStamp, ((e.buttons ?? 0) & 33) !== 0 ? 'down' : 'hover');
      // Any pen event: a finger or palm that had taken hold of the selection lets go of it.
      dropTouchGrab();
    } else if (kind === 'touch') {
      if (!fingers.has(id)) return;
      if (presence.blocksTouch(e.timeStamp)) dropTouchGrab();
      const action = fingers.move(id, localPoint(e), touchOptions());
      if (action) applyTouch(action);
      if (fingers.count > 1) return;
    }
    if (mode === 'presentation') {
      if (!markDrag || markDrag.id !== id) return;
      const { scale } = sceneTransform(live, { mode, viewport: size });
      if (markDrag.kind === 'erase') {
        setMarks(eraseMarks(marks, [pagePoint(e)], MARK_ERASER_PX / scale));
        return;
      }
      const current = markCurrent;
      if (!current) return;
      const events = typeof e.getCoalescedEvents === 'function' ? e.getCoalescedEvents() : [];
      for (const ev of events.length > 0 ? events : [e]) {
        const q = pagePoint(ev);
        const last = current.points[current.points.length - 1];
        if (Math.hypot(q.x - last.x, q.y - last.y) * scale < 0.5) continue;
        current.points.push(sample(ev, kind, q, markDrag.t0));
      }
      onmarkschange?.(marks, current);
      schedule();
      return;
    }
    if (penDrag && id === penDrag.id && computer) {
      const { scale } = sceneTransform(live, { mode, viewport: size });
      const events = typeof e.getCoalescedEvents === 'function' ? e.getCoalescedEvents() : [];
      const samples: ComputerSample[] = [];
      for (const ev of events.length > 0 ? events : [e]) {
        const q = pagePoint(ev);
        if (Math.hypot(q.x - penDrag.last.x, q.y - penDrag.last.y) * scale < 0.5) continue;
        samples.push(penSample(ev, penDrag.kind, q));
        penDrag.last = q;
      }
      if (samples.length > 0) {
        computer.pen.move(samples);
        schedule();
      }
      return;
    }
    if (eraseDrag && id === eraseDrag.id && computer) {
      computer.eraser.move(pagePoint(e));
      schedule();
      return;
    }
    if (computer && kind === 'eraser') {
      // The eraser end hovers: its ring follows it.
      computer.eraser.hover(pagePoint(e));
      schedule();
    } else if (computer?.eraser.ring) {
      computer.eraser.hover(null);
      schedule();
    }
    // The pointer that took hold of the selection moves it; the events of the others are theirs.
    if (grabDrag && id === grabDrag.id) {
      dragGrab(e, grabDrag);
      return;
    }
    if (kind === 'mouse' && !lassoDrag && !drag && !grabDrag) {
      // Over the selection's frame the mouse shows what a press would take hold of.
      const over = cursorOf(grabFor(e, kind));
      if (over !== grabCursor) grabCursor = over;
    }
    if (lassoDrag) {
      if (id !== lassoDrag.id) return;
      const { scale } = sceneTransform(live, { mode, viewport: size });
      const events = typeof e.getCoalescedEvents === 'function' ? e.getCoalescedEvents() : [];
      for (const ev of events.length > 0 ? events : [e]) {
        const q = pagePoint(ev);
        const last = lassoDrag.points[lassoDrag.points.length - 1];
        if (Math.hypot(q.x - last.x, q.y - last.y) * scale < 0.5) continue;
        // A rectangle keeps its press and the pointer's latest place.
        if (lassoDrag.box) lassoDrag.points = [lassoDrag.points[0], q];
        else lassoDrag.points.push(q);
      }
      schedule();
      return;
    }
    if (!drag || !onview || id !== drag.id) return;
    const p = pagePoint(e);
    onview(moveViewTo(live.view, { x: p.x + drag.offset.x, y: p.y + drag.offset.y }, live.pageSize, aspect));
  }

  function release(e: PointerEvent, cancelled = false) {
    const kind = pointerKind(e);
    const id = pointerId(e);
    if (kind === 'pen' || kind === 'eraser') presence.lifted(id, e.timeStamp);
    else if (kind === 'touch') {
      let action: TouchAction | null = null;
      if (cancelled) fingers.cancel(id);
      else action = fingers.up(id, e.timeStamp, touchOptions());
      if (action) applyTouch(action);
    }
    if (markDrag && markDrag.id === id) {
      const current = markCurrent;
      markDrag = null;
      markCurrent = null;
      if (current && !cancelled) setMarks([...marks, current]);
      else if (current) onmarkschange?.(marks, null);
      schedule();
    }
    if (lassoDrag && lassoDrag.id === id) {
      const done = lassoDrag;
      lassoDrag = null;
      if (!cancelled) endLasso(done);
      schedule();
    }
    if (grabDrag && grabDrag.id === id) {
      const done = grabDrag;
      grabDrag = null;
      if (!cancelled && done.moved) endGrab(done);
      else schedule();
    }
    if (penDrag && penDrag.id === id) {
      penDrag = null;
      if (cancelled) computer?.pen.cancel();
      else computer?.pen.up();
      schedule();
    }
    if (eraseDrag && eraseDrag.id === id) {
      eraseDrag = null;
      computer?.eraser.up();
      computer?.eraser.hover(null);
      schedule();
    }
    if (!drag || id !== drag.id) return;
    drag = null;
    dragging = false;
  }

  function onpointerleave(e: PointerEvent) {
    const kind = pointerKind(e);
    if (kind === 'pen' || kind === 'eraser') presence.gone(pointerId(e));
    if (!grabDrag && grabCursor !== null) grabCursor = null;
    if (computer?.eraser.ring && !eraseDrag) {
      computer.eraser.hover(null);
      schedule();
    }
  }

  /** Esc: drops the gesture under way (the pen, the eraser, the selection taken hold of); true if there was one. */
  export function cancelGesture(): boolean {
    const was = penDrag !== null || eraseDrag !== null || grabDrag !== null;
    if (penDrag) computer?.pen.cancel();
    if (eraseDrag) computer?.eraser.cancel();
    penDrag = null;
    eraseDrag = null;
    grabDrag = null;
    if (was) schedule();
    return was;
  }

  /** The selection is being moved or resized: Ctrl + Z waits for the gesture to end, as for the computer's pen. */
  export function gripping(): boolean {
    return grabDrag !== null;
  }
</script>

<div class="live-canvas-box" class:presentation={mode === 'presentation'} role="img" aria-label={label} bind:this={box}>
  <canvas
    bind:this={canvas}
    class="live-canvas"
    class:interactive={mode === 'preview' && !!onview}
    class:dragging
    class:zoomed={live.view.zoom > 1.001 && tool === 'none'}
    class:selecting={tool === 'select' && mode === 'preview'}
    class:pen={tool === 'pen' && mode === 'preview'}
    style:cursor={grabCursor}
    class:writable={mode === 'presentation' && interactive}
    data-tool={mode === 'preview' ? tool : undefined}
    data-strokes={live.strokeCount}
    data-page="{live.pageIndex + 1}/{live.pageCount}"
    data-page-size="{live.pageSize.width}x{live.pageSize.height}"
    data-drawn={drawn}
    data-paper={paperName}
    data-template={shown.template}
    data-image={shownImage?.name ?? ''}
    data-paper-ready={paperReady}
    data-zoom={live.view.zoom}
    {onpointerdown}
    {onpointermove}
    onpointerup={(e) => release(e)}
    onpointercancel={(e) => release(e, true)}
    onlostpointercapture={(e) => release(e, true)}
    {onpointerleave}
  ></canvas>
</div>

<style>
  .live-canvas-box {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }

  .live-canvas-box.presentation {
    position: fixed;
    inset: 0;
    background: #000;
  }

  .live-canvas {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
    touch-action: none;
    user-select: none;
  }

  .live-canvas.writable {
    cursor: crosshair;
  }

  .live-canvas.interactive {
    cursor: crosshair;
  }

  .live-canvas.selecting,
  .live-canvas.pen {
    cursor: crosshair;
  }

  .live-canvas.interactive.zoomed {
    cursor: grab;
  }

  .live-canvas.interactive.dragging {
    cursor: grabbing;
  }
</style>
