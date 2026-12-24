<script lang="ts" module>
  /**
   * Done once the editor last torn down has finished its writes and released its background
   * images: an editor opening a note waits for it, so that this late release never empties the
   * staging area it has just filled.
   */
  let lastRelease: Promise<void> = Promise.resolve();
</script>

<script lang="ts">
  /**
   * The note editor (milestone M3). Contract used by the library screen: it opens the note at
   * `path`, calls `onsaved` with the note's path after each save or rename (the path changes
   * when the title changes, or becomes the copy's after "save as a copy"), and `onclose` when
   * the user goes back to the library. Neither is called once the editor is closed or destroyed.
   *
   * State: an undo/redo history of immutable `Doc` snapshots (note + selection + active layer,
   * `lib/editor/state.ts`), tool settings beside it. The note is dirty while the present note
   * is not the object last saved. Every write to the note's file (save, rename, copy) goes
   * through one queue, so that each uses the path and stamp left by the previous one. Going back
   * to the library waits for the writes still queued (a "save as a copy" needs the background
   * image's pixels, which Rust keeps only while the editor is there); the editor releases those
   * pixels when it goes away, once its writes are done.
   *
   * Replay mode (milestone M6, SPEC §4.5): the page is read-only and shows the note as drawn at the
   * playhead (`ReplayPlayer`, `lib/replay.ts`), with a bar of controls; the narration of the note
   * plays along, and a new one is recorded while the replay runs (`NarrationRecorder`). While it
   * records, the note cannot be renamed, copied or reloaded (the recording is saved into the note
   * at its current path when it stops); a recording that cannot be saved is kept for a retry.
   *
   * Milestone M7: "Redresser les formes" straightens the shapes of the selection
   * (`lib/editor/shapes.ts`, the WebAssembly geometry); "Revenir à l'original" puts back the ink
   * the note had when it came from the tablet or before its first edit (`note_original`,
   * `lib/editor/original.ts`). Both are one undoable step, saved like any edit.
   *
   * Milestone M15: "Redresser les formes" follows a setting (`AppState.shapes`, kept through
   * `api.setShapes` a moment after each change and when its panel closes). While the panel next to
   * the button is open, the canvas previews what the selection would give (`straightenPreview`,
   * recomputed at most once per frame) and the panel counts the shapes; nothing changes in the
   * note until the button, the F key or the panel's « Redresser » straightens.
   *
   * Milestone M16: the side panel is the shared tabbed rail (`SidePanel`, docs/design/side-panel.md): Calques,
   * Page, Fond, Son, Projection and Aide, the selection and the split panel above the open tab. A replay shows
   * Son and gives back the tab it found when it ends; a selection appearing or a split starting reopens a collapsed
   * pane. A replay is read-only: the tabs that edit the note are disabled meanwhile.
   *
   * Milestone M17 (docs/design/paper-projection-narration.md §2.6, §3.4, §3.5):
   * - The Projection tab projects the page (`EditorProjection`, `EditorProjectionTab`): what the editor shows (a replay
   *   included) and the stroke in progress are fed to the projection window while it is open; the area it shows follows
   *   what the canvas shows and is framed on the page; another note keeps the projection, leaving the editor closes it.
   * - Son « Pendant que j'écris »: a narration recorded while writing (`WritingClock`). The strokes written meanwhile
   *   take the time of the sound; « Arrêter » keeps the sound in memory (staged by Rust) and saves the note with it at
   *   once (`saveNote`'s narration key); a failed save keeps both for the next save (a copy takes the sound too), « Ne
   *   pas enregistrer » and « Recharger » let the sound go. « Annuler » drops the sound and keeps the strokes. While it
   *   records, what acts on the timeline it writes waits: the replay, « Revenir à l'original », the split, the video.
   *   The narration the note stores is known from its opening (`OpenedNote.narration`), not only in a replay.
   *
   * Escape acts by steps, the smallest first (`lib/editor/escape.ts`, `onescape`): the gesture under way, then the panel
   * or the tool mode that is open, then the selection, then the editor goes back to the library as the « Bibliothèque »
   * button does (`back`: it asks to save when there are changes, and refuses while a narration is recorded). The shape tools (`lib/editor/shape-tools.ts`) are the
   * canvas's; the editor only gives it the snap grid of the page's template (`SnapGridWatch`).
   *
   * The text tool (SPEC §4.4, docs/design/page-objects.md §5): a tap asks for a frame (`startText`); what is typed
   * changes the present doc without a step (`typeText`), and the end of the typing (Escape, the field left, another tap,
   * another tool) makes one undoable step of it, or none when nothing changed; an empty frame goes (`endText`). The
   * family, the size and bold are the tool's (`tools.text`) and those of the frame typed in or of the selected frames;
   * the colour is the tool's colour.
   *
   * The bookmark tool (SPEC §4.4 « Signets », docs/design/page-objects.md §7) works the same way: a tap asks for a
   * bookmark there, or for the one under it to be renamed (`startBookmark`); the label typed in its field changes the
   * present doc without a step (`typeBookmark`), and the end of the typing (Enter, Escape, the field left, another tool)
   * makes one undoable step, or none; an empty label removes the bookmark (`endBookmark`). `focus` opens the note at one
   * of its bookmarks (the binder's summary): selected, and shown at the middle of the page.
   *
   * The equation tool (SPEC §4.4 « Équation », docs/design/equations.md): a tap opens its panel (`EquationPanel`, put
   * by the canvas next to the tap, `equationEdit`) for a new equation there, or for the equation under it (a double
   * click with the selection tool too); the panel converts the LaTeX with MathJax (loaded the first time) into our own
   * drawing, and « Poser » / « Mettre à jour » makes one undoable step of it (`placeEquation`). Escape ends it as Enter
   * does, the work kept as with a text frame (`endEquation`: an empty field puts nothing down, an invalid code keeps the
   * panel open with its error); « Annuler » drops it (`cancelEquation`), the page unchanged. Anything else that would close
   * the panel (another tool, undo, the replay, the split, another note, leaving the editor, the window, an export) first
   * asks, when the field holds code that is not on the page (`askEquation`, docs/design/equations.md §4). The equation rewritten stays selected while its panel is open, so that the colours and the sizes act on
   * it (each change one undoable step); a new one takes the tool's colour, which the swatches change meanwhile.
   */
  import { tick, untrack } from 'svelte';
  import { api, errorMessage, onLibraryChanged, onSessionEnding, type AppState } from '../../lib/api';
  import { NoteLoads, bridgeScreens } from '../../lib/app-bridge.svelte';
  import { loadCustomColors, rememberCustomColor } from '../../lib/editor/colors';
  import { binderOf, diskChange, type DiskChange } from '../../lib/editor/disk';
  import { DraftKeeper, findOffer, type Offer } from '../../lib/editor/drafts';
  import { withSourceIn } from '../../lib/editor/revision';
  import type { MenuItem, Point } from '../../lib/context-menu';
  import { decodeClipboard, encodeClipboard } from '../../lib/editor/clipboard';
  import {
    bookmarkLook,
    changeTexts,
    cleanBookmarkLabel,
    measureBookmark,
    measureText,
    measureTexts,
    newBookmarkObject,
    newEquationObject,
    newObjectId,
    newFrameWrap,
    newTextObject,
    objectBounds,
    objectCentre,
    objectsOf,
    redrawnEquation,
  } from '../../lib/editor/objects';
  import type { Vec } from '../../lib/editor/geometry';
  import type { EquationDrawing } from '../../lib/equation';
  import { LINE_HEIGHT, registerTextFonts } from '../../lib/text';
  import type { PixelsRef } from '../../lib/background';
  import { pixelsOf, removeBackgroundImage, setBackgroundImage, setImageFit, setImageOpacity } from '../../lib/editor/image';
  import { strokesOutsidePage } from '../../lib/editor/ops';
  import type { Orientation } from '../../lib/editor/page-size';
  import { revertToOriginal } from '../../lib/editor/original';
  import { escapeStep } from '../../lib/editor/escape';
  import { SnapGridWatch } from '../../lib/editor/shape-prefs.svelte';
  import { nextFrame, previewStraightening, straightenSelection, type StraightenPreview } from '../../lib/editor/shapes';
  import {
    DEFAULT_SHAPE_SETTINGS,
    ShapesSaver,
    clampShapeSettings,
    closedMinMm,
    formatShapeNumber,
    sameShapeSettings,
    toShapeTuning,
  } from '../../lib/shape-settings';
  import { selectPrefs } from '../../lib/select-prefs.svelte';
  import { canRedo, canUndo, commit, createHistory, redo, replacePresent, undo, type History } from '../../lib/editor/history';
  import {
    DEFAULT_TOOLS,
    addLayer,
    addObjectToDoc,
    applyEquationSize,
    applyStyle,
    applyTextStyle,
    autoCrop,
    canDraw,
    clearSelection,
    deleteSelection,
    docFromNote,
    duplicateSelection,
    equationToolSize,
    hasSelection as anySelected,
    mergeDown,
    moveLayer,
    objectSelection,
    pasteStrokes,
    removeObjectAt,
    renameLayer,
    replaceObjectAt,
    resizePage,
    rotate,
    rotateBackgroundImage,
    selectAll,
    select as selectItems,
    selectedObjects,
    selectedStrokes,
    selectionCount,
    setActiveLayer,
    setBackground,
    setLayerVisible,
    setOrientation,
    textSettings,
    type Doc,
    type EraserMode,
    type Mode,
    type TextSettings,
    type ToolSettings,
  } from '../../lib/editor/state';
  import {
    EMPTY_PREVIEW,
    canSplit,
    previewSplit,
    timeRange,
    type SplitMode,
  } from '../../lib/editor/split';
  import { SOUND_OVERLAP, soundInstant, soundTimeline, splitSound } from '../../lib/editor/split-sound';
  import { defaultWindowClose, type WindowClose } from '../../lib/editor/window-close';
  import { EditorProjection } from '../../lib/editor/projection.svelte';
  import { STROKE_ROOM_MS, WritingClock, lastTimeWithRoom, nextStrokeBase, noteSoundEnd, writingOrigin } from '../../lib/editor/writing-clock';
  import { largestFittingDpi } from '../../lib/export-options';
  import { inkColor, zoneAt, type InkGround } from '../../lib/ink-ground';
  import { currentLocale, t } from '../../lib/i18n.svelte';
  import { share } from '../../lib/share-state.svelte';
  import { layerWarnings } from '../../lib/layers-zone';
  import { SIDE_DEFAULTS, SidePanelState, type SideBadges, type SideView } from '../../lib/side-panel.svelte';
  import { editorKeyAction, type EditorKeyAction } from '../../lib/editor/keys';
  import { EDITOR_SHORTCUTS } from '../../lib/editor/shortcuts';
  import { resumeBlock } from '../../lib/live-resume.svelte';
  import { tablet } from '../../lib/tablet-state.svelte';
  import { loadInk, type Ink, type Tool } from '../../lib/ink';
  import {
    isBookmarkObject,
    isEquationObject,
    isTextObject,
    type EquationObject,
    type BackgroundImage,
    type ExportSource,
    type FileStamp,
    type Note,
    type PageObject,
    type Rgba,
    type RevisionOfNote,
    type ShapeSettings,
    type SplitSpec,
    type Stroke,
  } from '../../lib/note';
  import type { NoteOriginal } from '../../lib/original';
  import type { NarrationInfo } from '../../lib/video';
  import ExportDialog from '../ExportDialog.svelte';
  import Modal, { modalOpen } from '../Modal.svelte';
  import ContextMenu from '../ContextMenu.svelte';
  import PrintDialog from '../PrintDialog.svelte';
  import VideoExportDialog from '../VideoExportDialog.svelte';
  import LayersZone from '../layers/LayersZone.svelte';
  import { clock } from '../narration/format';
  import { NarrationRecorder } from '../narration/recorder.svelte';
  import EditorProjectionTab from '../projection/EditorProjectionTab.svelte';
  import ShortcutsHelp from '../side/ShortcutsHelp.svelte';
  import SidePanel from '../side/SidePanel.svelte';
  import BackgroundImageSection from './BackgroundImageSection.svelte';
  import Canvas from './Canvas.svelte';
  import EditorSound from './EditorSound.svelte';
  import CharactersTab from './CharactersTab.svelte';
  import EquationPanel from './EquationPanel.svelte';
  import OriginalPanel from './OriginalPanel.svelte';
  import PagePanel from './PagePanel.svelte';
  import RecoveryDialog from './RecoveryDialog.svelte';
  import { narrationType } from './narration-playback';
  import ReplayBar from './ReplayBar.svelte';
  import { ReplayPlayer } from './replay-player.svelte';
  import RevisionAccount from './RevisionAccount.svelte';
  import RevisionBar from './RevisionBar.svelte';
  import RevisionCompare from './RevisionCompare.svelte';
  import SplitPanel from './SplitPanel.svelte';
  import Toolbar from './Toolbar.svelte';

  let {
    path,
    app,
    onclose,
    onsaved,
    onresume,
    onchange,
    pages,
    onpage,
    focus = null,
    windowClose = defaultWindowClose(),
  }: {
    path: string;
    app: AppState;
    onclose: () => void;
    onsaved?: (path: string) => void;
    /**
     * « Reprendre en mode direct » (M12): the note was saved (or its changes let go, or it had
     * none) and live mode takes the window on it, like leaving the editor; given the note's path.
     * Without it the toolbar has no such button.
     */
    onresume?: (path: string) => void;
    /** The app state changed (the microphone chosen here): the screen holding it takes the new one. */
    onchange?: (next: AppState) => void;
    /**
     * The notes the library shows, in its order (same binder, tag, search and sort): the editor's
     * « Page précédente » and « Page suivante » go to the one before or after the open note. The
     * buttons are hidden when the open note is not in the list, or is alone in it.
     */
    pages?: string[];
    /**
     * The editor moved on to this note by its own choice (the page buttons or keys), after the
     * answer to the unsaved-changes question: the screen holding it follows, so that its `path` is
     * the editor's again.
     */
    onpage?: (path: string) => void;
    /**
     * Open the note at one of its bookmarks (the binder's summary): the bookmark `id`, found by its id in the note as it is
     * now (a bookmark deleted since the listing: the note just opens, with a notice). Used for the note `path` it came with,
     * at its first opening.
     */
    focus?: { id: string } | null;
    /** How a window close is held back while there are unsaved changes (tests replace it). */
    windowClose?: WindowClose;
  } = $props();

  /** Nominal width remembered per ink tool (device units). */
  const DEFAULT_WIDTHS: Record<Tool, number> = {
    ballpoint: 60,
    fountainPen: 80,
    feltTip: 120,
    pencil: 50,
    brush: 150,
    highlighter: 500,
    chalk: 150,
  };

  /** How long a short notice stays, milliseconds. */
  const NOTICE_MS = 4000;

  /** Resolutions tried for the image copied to the clipboard: the first whose image fits. */
  const COPY_DPIS = [150, 96, 72];

  /** The copied image's resolution: 150 dpi, lower for a page that would exceed the size limit. */
  function copyDpi(source: ExportSource): number {
    const page = source.note?.page;
    return (page && largestFittingDpi([page], COPY_DPIS)) ?? COPY_DPIS[COPY_DPIS.length - 1];
  }

  /** The split panel's settings. */
  interface SplitState {
    mode: SplitMode;
    /** Instant of the cut, ms since `created`. */
    at: number;
    /** The traced zone, page units. */
    zone: [number, number][] | null;
    /** Title of the new note. */
    title: string;
    /** The user typed the title: it no longer follows the mode. */
    titleEdited: boolean;
    /** At an instant, for a note with a narration: cut the sound too, `overlapMs` of it on each side being in both notes. */
    cutSound: boolean;
    overlapMs: number;
    busy: boolean;
    error: string | null;
  }

  let currentPath = $state('');
  /**
   * The paths this note had before its renames, newest last: the library's list still holds the old
   * one until it is read again, and the page position must not disappear in between.
   */
  let formerPaths = $state.raw<string[]>([]);
  let loadError = $state<string | null>(null);
  /** The loads of this editor, for the assistant's `open_note` (answered once the note is shown). */
  const loads = new NoteLoads();
  let ink = $state.raw<Ink | null>(null);
  let history = $state.raw<History<Doc> | null>(null);
  let savedNote = $state.raw<Note | null>(null);
  let stamp = $state.raw<FileStamp | null>(null);
  let title = $state('');
  let titleDraft = $state('');
  let tools = $state.raw<ToolSettings>(DEFAULT_TOOLS);
  let widths = { ...DEFAULT_WIDTHS };
  let customColors = $state.raw<Rgba[]>(loadCustomColors());
  let saving = $state(false);
  let saveError = $state<string | null>(null);
  /** A save was refused because the note's file changed, or is no longer there. */
  let conflict = $state<DiskChange | null>(null);
  let titleError = $state<string | null>(null);
  let disk = $state<DiskChange | null>(null);
  let notice = $state<string | null>(null);
  let noticeError = $state(false);
  let split = $state<SplitState | null>(null);
  /** What the export dialog exports; null while it is closed. */
  let exporting = $state.raw<ExportSource[] | null>(null);
  let printing = $state.raw<ExportSource[] | null>(null);
  let copying = $state(false);
  let leaving = $state(false);
  /** « Enregistrer et … » was answered: the save runs, then what was asked is done. The question takes no other answer. */
  let answered = $state(false);
  /** Another note was asked for while this one has changes: the path to open once answered. */
  let switching = $state<string | null>(null);
  /** Set when the open note is a revision (a retouched copy made by an assistant): its account and its source. */
  let revision = $state.raw<RevisionOfNote | null>(null);
  /**
   * Q27: the open note was made from only part of its tablet page. What it holds now is `Doc.partialPage` (going back
   * to the original may give the whole page, and undo takes it back); the banner says it until it is closed.
   */
  let partialNote = $state(false);
  let partialDismissed = $state(false);
  /** What the file says of it: as opened, then as last saved. */
  let savedPartial = false;
  /** The dialog of the revision that is open, if any. */
  let revisionDialog = $state<'account' | 'compare' | null>(null);
  /** « Ouvrir l'original » is looking for the source: a second click waits. */
  let openingOriginal = false;
  /** Renames that failed so far: leaving waits for the answer of the queued ones. */
  let renameFailures = 0;
  /** The leave dialog was opened by a window close (not by the Back button). */
  let closing = $state(false);
  /** The leave dialog was opened by « Reprendre en mode direct »: its answer resumes live mode. */
  let resuming = $state(false);
  let spaceDown = $state(false);
  let canvas = $state<ReturnType<typeof Canvas>>();
  let toolbar = $state<ReturnType<typeof Toolbar>>();
  /** The Fond tab, while it shows: Escape drops the question it may be asking (the PDF page, the orientation). */
  let backgroundSection = $state<ReturnType<typeof BackgroundImageSection>>();
  /** The lines of the page's template the shape tools snap to (null: none, or not known yet). */
  const snap = new SnapGridWatch();
  $effect(() => {
    const page = doc?.note.page;
    const template = doc?.note.background.template;
    if (page && template) untrack(() => snap.follow(page, template));
  });
  /** What the video export dialog exports; null while it is closed. */
  let video = $state.raw<ExportSource | null>(null);
  /** The video export dialog is exporting: the window must not close under it. */
  let videoRunning = $state(false);
  /** What "Revenir à l'original" would bring back; null while it is looked for. */
  let original = $state.raw<NoteOriginal | null>(null);
  let originalError = $state<string | null>(null);
  /** Bumped by each look for the original: only the latest answer counts. */
  let originalRequest = 0;

  // Replay mode.
  const player = new ReplayPlayer();
  const recorder = new NarrationRecorder(api, ({ key, params }) => showNotice(t(key, params), true));
  let replaying = $state(false);
  /** The narration stored in the note (told when it opens, read again after a recording or a deletion). */
  let narration = $state.raw<NarrationInfo | null>(null);
  /** The clock of the writing recording under way (M17): the strokes drawn meanwhile take their times from it. */
  let writingClock = $state.raw<WritingClock | null>(null);
  /**
   * The sound of a writing recording kept in memory by Rust until the note is saved with it (`key`); `info`: where it
   * lies in note time (an estimate until the note's narration is read again), so that new strokes go after it.
   */
  let stagedNarration = $state.raw<{ key: string; durationMs: number; info: NarrationInfo } | null>(null);
  /** The save that follows « Arrêter et enregistrer » runs: the kept sound is not yet one that waits. */
  let savingSound = $state(false);
  /** The narration's sound (a Blob URL) while it plays along. */
  let narrationUrl = $state<string | null>(null);
  let narrationLoading = $state(false);
  let narrationError = $state<string | null>(null);
  let recordOpen = $state(false);
  let confirmDelete = $state(false);
  /** The microphone chosen here, until the app state says so. */
  let chosenMicrophone = $state<string | null | undefined>(undefined);
  /** `Date.now()` when the recording's replay was at instant 0 and playing; places the sound in the replay. */
  let replayStartedAt: number | null = null;

  // The side panel (M16): one state for the editor's life (Alt + ←/→ keeps the component), remembered per PC.
  const side = new SidePanelState('editor');
  /** The tab and collapsed state the replay found: given back when it ends (it shows Son meanwhile). */
  let sideBeforeReplay: SideView | null = null;
  /** The side panel shows its « Caractères » tab (the Greek letters and symbols of the Text tool). */
  const charactersShown = $derived(side.tab === 'characters' && !side.collapsed);
  /** The panel's view before the « Caractères » tab last showed, for « αβγ » to give it back (null: none in this editor). */
  let beforeCharacters: SideView | null = null;
  $effect(() => {
    const view = side.snapshot();
    if (!(view.tab === 'characters' && !view.collapsed)) beforeCharacters = view;
  });

  /**
   * « αβγ » of the Text tool: shows the « Caractères » tab, unfolding the panel when it is folded; pressed while the tab
   * shows, gives back the view before it (the tab that was open, and the panel folded again if it was), or the panel's
   * default (Calques) when the tab showed from the start.
   */
  function toggleCharacters() {
    if (charactersShown) side.restore(beforeCharacters ?? SIDE_DEFAULTS.editor);
    else side.open('characters');
  }

  // The projection of the page (M17): one for the editor's life, so that another note stays projected.
  const pageProjection = new EditorProjection();

  const doc = $derived(history?.present ?? null);
  /** Q27: this version reads the whole tablet page of a note that holds only part of it: "back to the original" gives it. */
  const partialReadable = $derived(original?.source === 'tablet' && !original.partial);
  /** What `withoutBlank` gave for a doc: the same version each time it is asked for. */
  const unblanked = new WeakMap<Doc, Doc>();
  /** The note differs from the one last saved (a frame or a bookmark put on the page and still empty is not a change). */
  const noteDirty = $derived(!!doc && withoutBlank(doc).note !== savedNote);
  /** Something waits to be saved: the note's changes, or the sound of a writing recording. */
  const dirty = $derived(noteDirty || (!!doc && stagedNarration !== null));
  /** What new strokes go after (O14): the sound waiting to be saved, else the stored narration. */
  const strokeNarration = $derived(stagedNarration?.info ?? narration);
  const hasSelection = $derived(doc ? anySelected(doc) : false);
  /** The text frame being typed: its index, the doc before the typing began, where the caret starts, and its number. */
  let textEdit = $state.raw<{ index: number; base: Doc; caret: number | null; session: number } | null>(null);
  let textSessions = 0;
  /**
   * The bookmark being typed: its index, the doc before the typing began, and its number. Its keys are the field's (the
   * shortcuts ignore them).
   */
  let bookmarkEdit = $state.raw<{ index: number; base: Doc; session: number } | null>(null);
  let bookmarkSessions = 0;
  /** The bookmark to show when the note named opens (`focus`): once. */
  let pendingFocus: { path: string; id: string } | null = untrack(() => (focus ? { path, id: focus.id } : null));
  /** The text frames the tool's family, size and bold apply to: the one typed in, else the selected ones. */
  const textTargets = $derived.by((): number[] => {
    if (!doc) return [];
    if (textEdit) return [textEdit.index];
    const objects = objectsOf(doc.note);
    return objectSelection(doc).filter((i) => isTextObject(objects[i]));
  });
  /**
   * The equation tool's panel while it is open: where a new equation goes (`at`, the page point tapped) or the id of the
   * equation rewritten (`at`: under it, where the panel stands), the source it starts with, and its number (a new
   * panel each time it opens).
   */
  let equationEdit = $state.raw<{
    at: Vec;
    id: string | null;
    /** The equation rewritten, as it was when its panel opened (put back from it if it is deleted meanwhile). */
    original: EquationObject | null;
    latex: string;
    session: number;
  } | null>(null);
  let equationSessions = 0;
  /** The panel while it is open (Escape asks it to end, `endEquation`). */
  let equationView = $state<ReturnType<typeof EquationPanel>>();
  /**
   * The question « L'équation en cours n'est pas posée. » while it is asked: whether the code can be put down (valid),
   * whether « Poser » is offered at all (`place`: not for an undo, which would take it away at once), whether it is an
   * equation of the page that was changed (`changed`, not a new one), what to do once it is answered (`proceed`) and what to
   * do when the writing goes on (`keep`).
   */
  let equationAsk = $state.raw<{ valid: boolean; place: boolean; changed: boolean; proceed: () => void; keep?: () => void } | null>(null);
  /** The code of the panel is being drawn for the question: a second request waits for it. */
  let equationChecking = false;
  /** The selected equations the tool's size acts on. */
  const equationTargets = $derived.by((): number => {
    if (!doc) return 0;
    const objects = objectsOf(doc.note);
    return objectSelection(doc).filter((i) => isEquationObject(objects[i])).length;
  });
  /** The equation of the page that the panel rewrites; null for a new one. */
  const equationObject = $derived.by(() => {
    const id = equationEdit?.id;
    const object = id && doc ? objectsOf(doc.note).find((o) => o.id === id) : undefined;
    return object && isEquationObject(object) ? object : null;
  });
  /** The colour the equation of the panel has, or will have: the one rewritten keeps its own, a new one takes the tool's. */
  const equationColor = $derived<Rgba>(equationObject?.color ?? tools.color);
  /** The point whose background the page draws that equation for: the centre of its box, or where a new one is put. */
  const equationPoint = $derived(equationObject ? objectCentre(equationObject) : equationEdit?.at);
  /** The split panel is open or a replay runs: the tabs that edit the note are disabled. */
  const locked = $derived(split !== null || replaying);
  /** The rail's badges (docs/design/side-panel.md, §4): layers, a layer in use hidden, recording (or its microphone giving no sound), a share running. */
  const badges = $derived.by((): SideBadges => {
    const layers = doc?.note.layers ?? [];
    return {
      layers: {
        count: doc ? layers.length : undefined,
        dot: doc && layerWarnings(layers, doc.activeLayer).length > 0 ? 'warn' : undefined,
      },
      sound: { dot: recorder.trouble ? 'fault' : recorder.phase === 'recording' ? 'rec' : undefined },
      projection: { dot: share.status.active || pageProjection.presentation ? 'live' : undefined },
    };
  });
  // A selection appearing reopens a collapsed pane (not at each change of the selection).
  let hadSelection = false;
  $effect(() => {
    const has = hasSelection;
    if (has && !hadSelection) untrack(() => side.open());
    hadSelection = has;
  });
  /** Live mode cannot resume this note now (no tablet, or it is busy): the toolbar button says why. */
  const resumeHint = $derived.by(() => {
    const block = resumeBlock(tablet.status);
    return block === 'noTablet' ? t('live.resume.noTablet') : block === 'busy' ? t('live.resume.tabletBusy') : null;
  });
  /** Where the open note stands among `pages`; null when it is not there or alone (no page buttons). */
  const place = $derived.by(() => {
    if (!pages || pages.length < 2) return null;
    let index = pages.indexOf(currentPath);
    for (let i = formerPaths.length - 1; index < 0 && i >= 0; i--) index = pages.indexOf(formerPaths[i]);
    return index < 0 ? null : { index, count: pages.length };
  });
  const range = $derived(doc ? timeRange(doc.note) : null);
  const splitSpec = $derived.by((): SplitSpec | null => {
    if (!split) return null;
    if (split.mode === 'time') return { kind: 'time', at: split.at };
    return split.zone ? { kind: 'zone', polygon: split.zone.map(([x, y]): [number, number] => [x, y]) } : null;
  });
  const preview = $derived(doc && splitSpec ? previewSplit(doc.note, splitSpec) : EMPTY_PREVIEW);
  /** « Couper aussi le son » (Q29): the stored narration is cut with the note. Not one still waiting to be saved with it. */
  const cutsSound = $derived(split?.mode === 'time' && split.cutSound && narration !== null && stagedNarration === null);
  /** The replay the narration was recorded in, for the instant of the cut in its sound (one for all of the slider's moves). */
  const splitTimeline = $derived(cutsSound && doc && narration ? soundTimeline(doc.note, narration) : null);
  /** How much of the sound each note will hold. */
  const splitSounds = $derived(
    cutsSound && split && narration
      ? splitSound(narration, soundInstant(narration, split.at, splitTimeline), split.overlapMs)
      : null,
  );
  /** The page as drawn at the playhead: nothing selected, nothing to edit. */
  const replayDoc = $derived.by((): Doc | null => {
    const shown = player.shown;
    return replaying && doc && shown ? { ...clearSelection(doc), note: shown } : null;
  });
  /** The pan tool: a drag moves the page and never draws. */
  const replayTools = $derived<ToolSettings>({ ...tools, mode: 'pan' });
  const microphone = $derived(chosenMicrophone === undefined ? app.microphone : chosenMicrophone);

  // "Redresser les formes" (M15): the setting, its panel and the preview the panel asks for.
  /** The setting changed here, until the app state (which keeps it) says so. */
  let chosenShapes = $state.raw<ShapeSettings | undefined>(undefined);
  const shapes = $derived(chosenShapes ?? clampShapeSettings(app.shapes));
  let shapesOpen = $state(false);
  /** What straightening would do with the setting now, while the panel is open (null: no preview). */
  let straightenPreview = $state.raw<StraightenPreview | null>(null);
  /** The panel and its preview exist only with the selection tool, on a page that can be edited. */
  const shapesPanel = $derived(shapesOpen && tools.mode === 'select' && split === null && !replaying);
  // The values are kept a moment after the last change, and when the panel closes. A late answer
  // still tells the screen holding the app state (the panel may have gone with the editor).
  const shapesSaver = new ShapesSaver(
    async (values) => {
      const next = await api.setShapes(values);
      onchange?.(next);
    },
    (error) => {
      if (alive) showNotice(t('editor.straighten.settings.saveFailed', { message: errorMessage(error) }), true);
    },
  );
  const numberFormat = $derived(new Intl.NumberFormat(currentLocale(), { maximumFractionDigits: 2 }));
  /** The replay options a recording would use, as a sentence. */
  const recordInfo = $derived(
    t('narration.record.settings', {
      speed: t('replay.speedValue', { speed: numberFormat.format(player.options.speed) }),
      pauses: t(player.trimmed ? 'narration.record.pausesTrimmed' : 'narration.record.pausesKept'),
    }),
  );

  // Drafts (M10, `lib/editor/drafts.ts`): the unsaved note is kept outside the library a few
  // seconds after each change, and at once when Windows ends the session; a draft left by an
  // earlier run is offered when its note is opened.
  /** The id of the note in its file (the key of its draft; the edited note may carry another). */
  let noteId = '';
  let offer = $state.raw<Offer | null>(null);
  let recovering = $state(false);
  let recoveryError = $state<string | null>(null);
  let draftErrorShown = false;
  const drafts = new DraftKeeper(
    {
      write: (snapshot) => api.draftWrite(snapshot),
      discard: (id) => api.draftDiscard(id),
      unsaved: (unsaved) => api.setUnsavedWork(unsaved ? t('drafts.shutdownReason') : null),
    },
    {
      onerror: (error) => {
        if (!alive || draftErrorShown) return;
        draftErrorShown = true;
        showNotice(t('drafts.writeFailed', { message: errorMessage(error) }), true);
      },
    },
  );
  $effect(() => {
    const present = history ? withoutBlank(history.present) : undefined;
    // Not for a sound alone: the draft keeps the strokes, the sound has its own backup copy (R4).
    const snapshot =
      present && noteDirty && stamp
        ? {
            path: currentPath,
            noteId,
            note: { ...present.note, title },
            baseStamp: stamp,
            imageKey: present.backgroundPixels?.key ?? null,
            ...(partialNote ? { partialPage: present.partialPage === true } : {}),
          }
        : null;
    untrack(() => drafts.update(snapshot));
  });

  // The share on the network shows the note being edited, unsaved changes included, from the same
  // source as the drafts (the library says « waiting » again when the editor is closed).
  $effect(() => {
    const present = history?.present;
    if (!present) return;
    // Not the title: it never leaves the PC (Rust keeps only what is drawn), so typing it sends nothing.
    const shown = present.note;
    const imageKey = present.backgroundPixels?.key ?? null;
    untrack(() => share.showNote(shown, imageKey));
  });

  // The projection (M17) shows what the editor shows, a replay included, at every change while it is open (the feed
  // sends only what changed: `lib/projection-feed.ts`). A drag's transient page is not fed: its result is.
  $effect(() => {
    if (!pageProjection.presentation) return;
    const present = history?.present;
    if (!present) return;
    const shown = (replayDoc ?? present).note;
    const imageKey = present.backgroundPixels?.key ?? null;
    untrack(() => pageProjection.show(shown, imageKey));
  });

  /** False once the editor was closed or destroyed: late results call back no one. */
  let alive = true;
  /** Tail of the write queue. */
  let writes: Promise<void> = Promise.resolve();
  /** Writes queued or running. */
  let pendingWrites = 0;
  /** Bumped by each `open`: writes queued for the note opened before are dropped. */
  let generation = 0;
  /** The title once the queued renames are done. */
  let targetTitle = '';
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;

  // (Re)open when the library screen gives another note; a path we produced ourselves (after
  // a rename or a copy) is already open.
  $effect(() => {
    const next = path;
    untrack(() => followPath(next));
  });

  /**
   * The screen gave another note: this editor moves on to it, by the rules of leaving it. An equation being written is
   * asked about first (the screen follows this note again if the writing goes on).
   */
  function followPath(next: string) {
    if (next === currentPath) return;
    if (askEquation(() => followPath(path), () => notifySaved(currentPath))) return;
    // Unsaved edits are never dropped silently, nor writes still queued (opening drops them).
    if (doc && (dirty || titleEdited())) {
      switching = next;
      closing = false;
      resuming = false;
      leaving = true;
    } else if (pendingWrites > 0) {
      void settled().then(() => {
        if (alive && next !== currentPath) void open(next);
      });
    } else {
      void open(next);
    }
  }

  // The setting's panel goes when its button does (another tool, the split panel, replay).
  $effect(() => {
    if (!shapesPanel && shapesOpen) closeShapes(false);
  });

  // The preview of the panel: at once when it opens, then at most once per frame while a value or
  // the selection changes (a frame already booked is kept: it reads the values when it runs).
  let previewFrame: (() => void) | null = null;
  function cancelPreviewFrame() {
    previewFrame?.();
    previewFrame = null;
  }
  $effect(() => {
    if (!shapesPanel || !doc || !ink) {
      cancelPreviewFrame();
      straightenPreview = null;
      return;
    }
    const [current, engine, tuning] = [doc, ink, toShapeTuning(shapes)];
    if (untrack(() => straightenPreview) === null) {
      cancelPreviewFrame();
      straightenPreview = previewStraightening(current, engine, tuning);
      return;
    }
    if (previewFrame) return;
    previewFrame = nextFrame(() => {
      previewFrame = null;
      if (shapesPanel && doc && ink) straightenPreview = previewStraightening(doc, ink, toShapeTuning(shapes));
    });
  });

  // The source went (trashed, deleted) while "Comparer" was open: the dialog goes with it.
  $effect(() => {
    if (revisionDialog === 'compare' && !revision?.source) revisionDialog = null;
  });

  // The assistant's bridge sees the note open and whether the editor may be left now
  // (`lib/app-bridge.svelte.ts`); the reasons are for the assistant, in English.
  $effect(() =>
    untrack(() =>
      bridgeScreens.register('editor', {
        path: () => currentPath || path,
        dirty: () => dirty,
        blocker: () =>
          recorder.busy
            ? 'a narration is being recorded in the editor'
            : videoRunning
              ? 'a video is being exported from the editor'
              : exporting || printing || video
                ? 'a dialog (export, print or video) is open in the editor: the teacher must close it first'
                : revisionDialog
                  ? 'a dialog of the revision (what changed, compare) is open in the editor: the teacher must close it first'
                  : split
                    ? 'the split panel is open in the editor: the teacher must finish or cancel it first'
                    : equationUnsettled()
                      ? 'an equation is being written in the editor: the teacher must put it down or drop it first'
                      : leaving
                      ? 'the editor is asking whether to save its changes: the teacher must answer first'
                      : dirty || titleEdited()
                        ? 'the note open in the editor has unsaved changes: the teacher must save or close it first'
                        : pendingWrites > 0
                          ? 'the note open in the editor is being saved'
                          : null,
        loaded: () => loads.loaded(),
      }),
    ),
  );

  // Mounted: hold back window closes with unsaved changes, and watch the note on disk. The
  // teardown runs once, when the editor goes away.
  $effect(() => {
    const closer = untrack(() => windowClose);
    // « Reprendre en mode direct » needs to know whether a tablet is registered.
    tablet.start();
    // The Projection tab hears where the projection is open, also when its own window closes it.
    untrack(() => pageProjection.watch());
    let stopped = false;
    const stops: (() => void)[] = [];
    const keep = (unlisten: () => void) => {
      if (stopped) unlisten();
      else stops.push(unlisten);
    };
    closer.subscribe(holdClose).then(keep, () => {
      // No close guard (e.g. not allowed): closing then works as before.
    });
    onLibraryChanged(() => void checkDisk()).then(keep, () => {
      // Not watched: saving still detects conflicts.
    });
    onSessionEnding(() => {
      void drafts.flush();
      // The setting being moved is kept too, before Windows ends the session.
      void shapesSaver.flush();
    }).then(keep, () => {
      // Not told: the drafts written after each change are there.
    });
    return () => {
      stopped = true;
      alive = false;
      clearTimeout(noticeTimer);
      cancelPreviewFrame();
      void shapesSaver.flush();
      for (const stop of stops) stop();
      player.dispose();
      recorder.dispose();
      // Leaving the editor stops its projection (Q13); another note kept it.
      pageProjection.dispose();
      // A recording is never thrown away silently: it goes into its note (or stays pending, or staged with a copy).
      salvageRecording();
      // Unsaved edits leave with the editor only as a draft (written now, with its image's pixels).
      const kept = drafts.dispose();
      dropNarrationSound();
      // The background images imported or opened here are no longer needed once the writes
      // still queued (a "save as a copy" started just before leaving) and the draft have used
      // their pixels; the next editor waits for this before it stages its own.
      lastRelease = Promise.all([settled(), kept])
        .then(() => api.releaseBackgroundImages())
        .catch(() => {});
    };
  });

  async function open(target: string) {
    // Another note is opened: the recording of this one is saved before the editor moves on, and
    // its unsaved edits (never expected here) are kept as a draft.
    salvageRecording();
    const detached = drafts.detach();
    offer = null;
    recoveryError = null;
    drafts.hold(false);
    generation += 1;
    currentPath = target;
    formerPaths = [];
    // Replaced by the load of another note if one starts before this one ends.
    const load = loads.begin();
    loadError = null;
    history = null;
    disk = null;
    split = null;
    exporting = null;
    printing = null;
    closeVideo();
    resetReplay();
    narration = null;
    // A sound kept for the note left was let go or saved by the answer that led here; Rust keeps its backup copy anyway.
    stagedNarration = null;
    writingClock = null;
    original = null;
    originalError = null;
    revision = null;
    revisionDialog = null;
    partialNote = false;
    partialDismissed = false;
    savedPartial = false;
    // Nothing of the previous note stays on screen while this one loads: its name, its errors, its notices.
    title = '';
    titleDraft = '';
    targetTitle = '';
    titleError = null;
    saveError = null;
    conflict = null;
    notice = null;
    spaceDown = false;
    try {
      // The previous note's background images go; this note's image is kept in memory by Rust
      // (its key goes into the history with the note, `lib/editor/image.ts`).
      await settled();
      await detached;
      await lastRelease;
      await api.releaseBackgroundImages().catch(() => {});
      const [opened, module] = await Promise.all([api.openNote(target), ink ?? loadInk()]);
      if (currentPath !== target) return;
      let imageFailure: string | null = null;
      const staged = opened.note.backgroundImage
        ? await api.stageNoteBackground(target).catch((error: unknown) => {
            imageFailure = errorMessage(error);
            return null;
          })
        : null;
      if (currentPath !== target) return;
      // Text frames measured as this module lays them out (Rust measures them too when it reads a note: no change then).
      const fresh = docFromNote(measureTexts(opened.note, module.text), t('editor.layers.defaultName', { n: 1 }));
      const start: Doc = {
        ...fresh,
        ...(staged ? { backgroundPixels: pixelsOf(staged) } : {}),
        ...(opened.partialPage ? { partialPage: true } : {}),
      };
      partialNote = opened.partialPage === true;
      savedPartial = partialNote;
      ink = module;
      // The fonts of the text frames, for the field where one types and the toolbar's family buttons.
      void registerTextFonts(module.text);
      noteId = opened.note.id;
      // A frame being typed, an equation being written, belong to the doc that goes.
      textEdit = null;
      equationEdit = null;
      bookmarkEdit = null;
      history = createHistory(start);
      savedNote = start.note;
      stamp = opened.stamp;
      revision = opened.revision ?? null;
      if (pendingFocus?.path === target) {
        const wanted = pendingFocus.id;
        pendingFocus = null;
        void showBookmark(wanted);
      }
      // M17: the note says its narration when it opens (Rust before M17 did not: it is read then).
      if (opened.narration !== undefined) narration = opened.narration;
      else void loadNarration();
      title = opened.note.title;
      titleDraft = opened.note.title;
      targetTitle = opened.note.title;
      conflict = null;
      saveError = null;
      void refreshOriginal(true);
      void lookForDraft(target, opened);
      load.ok();
      // The note opens without its image: say so instead of showing a bare page.
      if (imageFailure !== null) showNotice(t('editor.backgroundLoadFailed', { message: imageFailure }), true);
    } catch (error) {
      if (currentPath === target) loadError = errorMessage(error);
      load.fail(error);
    }
  }

  /**
   * Looks for the note's original. Unless `force`, only while it has none: the first save that
   * changes the ink of a note keeps one, and it never changes afterwards.
   */
  async function refreshOriginal(force = false) {
    if (!force && original !== null && original.source !== 'none') return;
    const request = ++originalRequest;
    const gen = generation;
    try {
      const found = await api.noteOriginal(currentPath);
      if (request !== originalRequest || gen !== generation) return;
      original = found;
      originalError = null;
    } catch (error) {
      if (request !== originalRequest || gen !== generation) return;
      original = { source: 'none' };
      originalError = t('editor.original.failed', { message: errorMessage(error) });
    }
  }

  // --- Writes -----------------------------------------------------------------------------

  /** Runs `task` after every write queued before it; `skipped` if another note was opened since. */
  function enqueue<T>(task: () => Promise<T>, skipped: T): Promise<T> {
    const queuedFor = generation;
    pendingWrites += 1;
    const run = writes.then(() => (queuedFor === generation ? task() : skipped));
    const done = () => {
      pendingWrites -= 1;
    };
    writes = run.then(done, done);
    return run;
  }

  /** Resolves once no write is queued or running. */
  async function settled(): Promise<void> {
    while (pendingWrites > 0) await writes;
  }

  function notifySaved(saved: string) {
    if (alive) onsaved?.(saved);
  }

  function writeFailed(error: unknown) {
    const code = typeof error === 'object' && error !== null && 'code' in error ? (error as { code: unknown }).code : null;
    // The file changed or went away: the edits are kept, and can be saved as a copy.
    if (code === 'noteConflict') conflict = 'changed';
    else if (code === 'noteNotFound') conflict = 'missing';
    else saveError = errorMessage(error);
  }

  /** A title typed in the field and not renamed yet. */
  function titleEdited(): boolean {
    return !!doc && titleDraft.trim() !== targetTitle;
  }

  function save(): Promise<boolean> {
    if (!doc) return Promise.resolve(false);
    // A title typed but not committed yet (Ctrl+S in the field) is renamed first, unless a
    // recording is under way: the note keeps its name until it is stopped.
    if (!recorder.busy && titleDraft.trim() !== targetTitle) void retitle();
    return enqueue(writeNote, false);
  }

  async function writeNote(): Promise<boolean> {
    if (!history || !stamp) return false;
    const present = withoutBlank(history.present);
    // The sound of a writing recording goes with the note, in the same write.
    const staged = stagedNarration;
    if (present.note === savedNote && !staged) return true;
    const gen = generation;
    const target = currentPath;
    saving = true;
    saveError = null;
    conflict = null;
    try {
      const note = { ...present.note, title };
      const imageKey = present.backgroundPixels?.key;
      const next = partialNote
        ? await api.saveNote(target, note, stamp, imageKey, staged?.key, present.partialPage === true)
        : staged
          ? await api.saveNote(target, note, stamp, imageKey, staged.key)
          : await api.saveNote(target, note, stamp, imageKey);
      if (gen !== generation) return false;
      stamp = next;
      savedNote = present.note;
      if (partialNote) savedPartial = present.partialPage === true;
      notifySaved(target);
      void refreshOriginal();
      if (staged) soundSaved(staged);
      return true;
    } catch (error) {
      if (gen === generation) {
        writeFailed(error);
        if (staged) soundNotSaved(staged, error);
      }
      return false;
    } finally {
      saving = false;
    }
  }

  /** The sound kept in memory went into the note with it: it is the note's narration now. */
  function soundSaved(staged: { key: string }) {
    if (stagedNarration?.key === staged.key) stagedNarration = null;
    // The replay may be playing the one it replaced.
    dropNarrationSound();
    void loadNarration();
  }

  /**
   * A save with the sound failed: the sound stays kept for the next save (a conflict, a disk error), unless Rust no
   * longer has it (`noStagedNarration`: its backup copy remains, the error says where).
   */
  function soundNotSaved(staged: { key: string }, error: unknown) {
    const code = typeof error === 'object' && error !== null ? (error as { code?: unknown }).code : null;
    if (code === 'noStagedNarration' && stagedNarration?.key === staged.key) stagedNarration = null;
  }

  /**
   * The sound kept in memory is let go (« Ne pas enregistrer », « Recharger », or a replay narration saved in its place).
   * A new writing recording does not let it go: Rust replaces it only once the new sound is stopped and kept, so a
   * recording that cannot start, or is cancelled, loses nothing.
   */
  async function dropStaged(): Promise<void> {
    const staged = stagedNarration;
    if (!staged) return;
    stagedNarration = null;
    await api.narrationDropStaged(staged.key).catch(() => {
      // Already gone: nothing is kept for it.
    });
  }

  function retitle(): Promise<void> {
    const next = titleDraft.trim();
    if (!doc || next === targetTitle) {
      titleDraft = targetTitle;
      return Promise.resolve();
    }
    targetTitle = next;
    return enqueue(async () => {
      if (!stamp) return;
      const gen = generation;
      titleError = null;
      try {
        const result = await api.retitleNote(currentPath, next, stamp);
        if (gen !== generation) return;
        if (result.path !== currentPath) formerPaths = [...formerPaths, currentPath];
        currentPath = result.path;
        stamp = result.stamp;
        title = next;
        if (titleDraft.trim() === next) titleDraft = next;
        notifySaved(result.path);
      } catch (error) {
        if (gen !== generation) return;
        titleError = errorMessage(error);
        renameFailures += 1;
        targetTitle = title;
        titleDraft = title;
      }
    }, undefined);
  }

  /** Saves the edits as a new note in the same binder, which the editor then edits. */
  function saveCopy(): Promise<boolean> {
    return enqueue(async () => {
      if (!history) return false;
      const present = withoutBlank(history.present);
      const gen = generation;
      const copyTitle = t('editor.copyTitle', { title: title || t('editor.untitled') });
      saving = true;
      saveError = null;
      try {
        const created = await api.createNote(binderOf(currentPath, app.library), copyTitle);
        // `save_note` keeps the new file's own id; the content is the edited note's.
        const note: Note = { ...present.note, title: copyTitle, created: created.created, origin: { kind: 'ardoise' } };
        // The copy gets the background image too (the same staged pixels), and the sound of a writing recording kept
        // in memory: the strokes timed on it go with it.
        const staged = stagedNarration;
        const imageKey = present.backgroundPixels?.key;
        let next: FileStamp;
        try {
          next = staged
            ? await api.saveNote(created.path, note, created.stamp, imageKey, staged.key)
            : await api.saveNote(created.path, note, created.stamp, imageKey);
        } catch (error) {
          if (staged && gen === generation) soundNotSaved(staged, error);
          // No blank "Copie de …" note is left behind (it goes to the trash, best effort).
          await api.trashNotes([created.path]).catch(() => {});
          throw error;
        }
        if (gen !== generation) return false;
        currentPath = created.path;
        noteId = created.id;
        stamp = next;
        savedNote = present.note;
        title = copyTitle;
        targetTitle = copyTitle;
        titleDraft = copyTitle;
        conflict = null;
        disk = null;
        notifySaved(created.path);
        // The copy has no original until its own first edit, and is not a revision of anything.
        void refreshOriginal(true);
        revision = null;
        revisionDialog = null;
        // Nor of a tablet page.
        partialNote = false;
        // The copy has no narration, or the sound it was saved with.
        if (staged && stagedNarration?.key === staged.key) stagedNarration = null;
        void loadNarration();
        return true;
      } catch (error) {
        if (gen === generation) saveError = errorMessage(error);
        return false;
      } finally {
        saving = false;
      }
    }, false);
  }

  // --- The note on disk -------------------------------------------------------------------

  let checking = false;
  let recheck = false;

  /** After a library change: did the open note's file change or go away under the editor? */
  async function checkDisk() {
    if (checking) {
      recheck = true;
      return;
    }
    checking = true;
    try {
      do {
        recheck = false;
        // Our own writes change the file too: look once they are done.
        await settled();
        if (!alive || !history || !stamp) return;
        const gen = generation;
        const target = currentPath;
        const known = stamp;
        let listing;
        try {
          listing = await api.libraryList();
        } catch {
          return;
        }
        if (!alive) return;
        if (gen !== generation || target !== currentPath || known !== stamp || pendingWrites > 0) {
          recheck = true;
          continue;
        }
        disk = diskChange(listing.notes, target, known);
        // The source may have moved, been renamed or gone since the note was opened.
        if (revision) revision = withSourceIn(revision, listing.notes);
      } while (recheck);
    } finally {
      checking = false;
    }
  }

  function reload() {
    // The note on disk comes back as it is: a sound kept for the edited one goes.
    void dropStaged();
    void open(currentPath);
  }

  // --- Drafts (M10) -----------------------------------------------------------------------

  /** Offers the draft of the note just opened, if one was left (`RecoveryDialog`). */
  async function lookForDraft(target: string, opened: { note: Note; stamp: FileStamp }) {
    const gen = generation;
    const found = await findOffer(api.draftFind, api.draftDiscard, opened.note.id, opened);
    if (!alive || gen !== generation || currentPath !== target) return;
    offer = found;
    // Until the user chooses, nothing written here may replace that draft.
    drafts.hold(found !== null);
  }

  function closeOffer() {
    offer = null;
    recoveryError = null;
    drafts.hold(false);
  }

  /** The draft's note over the opened one, as one undoable step (Ctrl+Z gives the saved version back). */
  async function restoreDraft() {
    const current = offer;
    if (!current || !history || recovering) return;
    recovering = true;
    recoveryError = null;
    const gen = generation;
    try {
      const restored = current.draft.note;
      let pixels = history.present.backgroundPixels;
      const kept = current.draft.hasImage ? await api.draftStageImage(noteId) : null;
      if (gen !== generation || !history) return;
      if (kept) pixels = pixelsOf(kept);
      else if (!sameImage(restored.backgroundImage, history.present.note.backgroundImage)) pixels = undefined;
      // What the draft says of its tablet page (the whole page gone back to, or that undone, and not saved); a draft
      // that says nothing leaves it as the opened note has it.
      const partial = current.draft.partialPage ?? history.present.partialPage === true;
      if (current.draft.partialPage !== undefined) partialNote = true;
      const fresh: Doc = {
        ...docFromNote(restored, t('editor.layers.defaultName', { n: 1 })),
        ...(partial ? { partialPage: true } : {}),
      };
      change(restored.backgroundImage && pixels ? { ...fresh, backgroundPixels: pixels } : fresh);
      // That draft now follows the note: replaced by the next one, removed once it is saved.
      drafts.adopt(noteId);
      closeOffer();
    } catch (error) {
      if (gen === generation) recoveryError = errorMessage(error);
    } finally {
      recovering = false;
    }
  }

  function sameImage(a: BackgroundImage | undefined, b: BackgroundImage | undefined): boolean {
    return !!a && !!b && a.name === b.name && a.pdfPage === b.pdfPage;
  }

  /** The draft as a new note beside this one (left untouched), which the editor then opens. */
  async function restoreDraftAsCopy() {
    const current = offer;
    if (!current || recovering) return;
    recovering = true;
    recoveryError = null;
    const gen = generation;
    try {
      const name = current.draft.title.trim() || title.trim() || t('editor.untitled');
      const created = await api.draftRestoreCopy(noteId, t('drafts.copyTitle', { title: name }));
      if (gen !== generation || !alive) return;
      closeOffer();
      const opening = open(created.path);
      notifySaved(created.path);
      await opening;
      showNotice(t('drafts.restoredCopy', { title: created.title }));
    } catch (error) {
      if (gen === generation) recoveryError = errorMessage(error);
    } finally {
      recovering = false;
    }
  }

  async function discardDraft() {
    if (!offer || recovering) return;
    closeOffer();
    await drafts.discard(noteId);
  }

  // --- Leaving ----------------------------------------------------------------------------

  /** Set while leaving waits for the queued writes. */
  let closeAfterWrites = false;

  /**
   * Back to the library, once the queued writes are done (a "save as a copy" still under way
   * needs the background image's pixels, which the editor releases when it goes away).
   */
  function close(done: () => void = onclose) {
    if (pendingWrites > 0) {
      if (closeAfterWrites) return;
      closeAfterWrites = true;
      const failures = renameFailures;
      void settled().then(() => {
        closeAfterWrites = false;
        // A rename that failed meanwhile (the title field's blur): its error is shown, not lost.
        if (alive && renameFailures === failures) close(done);
      });
      return;
    }
    alive = false;
    done();
  }

  /** Live mode takes the window on this note (after the same waits and checks as leaving). */
  function goLive() {
    onresume?.(currentPath);
  }

  /** The editor cannot be left now (a narration is recorded, a video is written): the notice says it. */
  function leaveRefused(): boolean {
    if (recorder.busy) showNotice(t('editor.replay.recordingBusy'), true);
    else if (videoRunning) showNotice(t('videoExport.closeBusy'), true);
    else return false;
    return true;
  }

  /**
   * The back button, Ctrl + W and Escape's last step: back to the library, once the question is answered when there are
   * unsaved changes (save, go back without saving, stay). An equation being written is asked about first. A save or a
   * rename that fails keeps the editor open, with its error in view.
   */
  function back() {
    if (leaveRefused() || equationAsk) return;
    if (askEquation(back)) return;
    if (dirty || titleEdited()) leaving = true;
    else close();
  }

  /**
   * « Reprendre en mode direct »: leaving the editor as the Back button does (unsaved changes ask
   * first: save, let go, or stay), then live mode reads the note from the library.
   */
  function resumeLive() {
    if (!onresume || resumeHint !== null) return;
    if (recorder.busy) return showNotice(t('editor.replay.recordingBusy'), true);
    if (videoRunning) return showNotice(t('videoExport.closeBusy'), true);
    if (askEquation(resumeLive)) return;
    if (dirty || titleEdited()) {
      resuming = true;
      leaving = true;
    } else close(goLive);
  }

  /** The note before (-1) or after (1) this one in the library's list; null at the ends or when there is no list. */
  function neighbour(step: -1 | 1): string | null {
    return place && pages ? (pages[place.index + step] ?? null) : null;
  }

  /** This editor shows another note, and the screen holding it follows. */
  function moveTo(target: string) {
    // Opening first: the editor's path is the new one by the time the screen's `path` catches up.
    void open(target);
    onpage?.(target);
  }

  /**
   * « Page précédente » / « Page suivante »: the next note of the library's list, here in the same
   * view, by the rules of `goTo`.
   */
  async function goPage(step: -1 | 1) {
    const target = neighbour(step);
    if (target !== null) await goTo(target, 'editor.pages.videoBusy');
  }

  /**
   * « Ouvrir l'original »: the source of this revision, here in the same editor, by the rules of
   * `goTo`. It is looked for again by its id first: it may have been moved or renamed, or be gone,
   * since this note was opened.
   */
  async function openOriginal() {
    const known = revision?.source;
    if (!revision || !known || leaving || openingOriginal) return;
    const [id, gen] = [revision.of, generation];
    openingOriginal = true;
    try {
      const found = await api.revisionSource(id).catch(() => known);
      if (!alive || gen !== generation || !revision) return;
      if (found === null) {
        revision = { ...revision, source: null };
        return showNotice(t('editor.revision.gone'), true);
      }
      await goTo(found.path, 'editor.revision.videoBusy');
    } finally {
      openingOriginal = false;
    }
  }

  /**
   * This editor moves on to the note at `target`. The rules of leaving the editor apply: nothing
   * while a narration is recorded or a video is written (`busy` is the notice for the video);
   * unsaved changes (or a title typed and not committed) ask first; writes under way are waited
   * for, and a rename that failed keeps the note here.
   */
  async function goTo(target: string, busy: 'editor.pages.videoBusy' | 'editor.revision.videoBusy') {
    if (leaving || equationAsk) return;
    if (recorder.busy) return showNotice(t('editor.replay.recordingBusy'), true);
    if (videoRunning) return showNotice(t(busy), true);
    if (askEquation(() => void goTo(target, busy))) return;
    const ask = () => {
      switching = target;
      closing = false;
      resuming = false;
      leaving = true;
    };
    if (dirty || titleEdited()) return ask();
    const gen = generation;
    const failures = renameFailures;
    // The title field's blur may have started a rename: it ends before the note goes.
    await settled();
    if (!alive || gen !== generation || renameFailures !== failures || leaving) return;
    if (dirty || titleEdited()) return ask();
    moveTo(target);
  }

  /** The window is asked to close: true holds it back (unsaved changes, or a write under way). */
  function holdClose(): boolean {
    if (alive && recorder.busy) {
      // A narration being recorded would be lost: the window stays until it is stopped.
      showNotice(t('editor.replay.recordingBusy'), true);
      return true;
    }
    if (alive && videoRunning) {
      // A video being written would be cut short: the window stays until it is done or cancelled.
      showNotice(t('videoExport.closeBusy'), true);
      return true;
    }
    if (!alive) return false;
    // An equation being written: asked about first (a browser tab cannot ask, its own prompt holds the close back).
    if (equationAsk) return true;
    if (equationUnsettled()) {
      if (!windowClose.destroy) return true;
      askEquation(() => {
        if (!holdClose()) void closeWindow();
      });
      return true;
    }
    if (!dirty && !titleEdited() && pendingWrites === 0) {
      if (!shapesSaver.busy) return false;
      // The setting of "Redresser les formes" is still being kept (the debounce, or a write under
      // way): in the app the window waits for it, then closes; a browser tab cannot wait.
      if (!windowClose.destroy) {
        void shapesSaver.flush();
        return false;
      }
      void closeWindow();
      return true;
    }
    if (windowClose.destroy) {
      if (dirty || titleEdited()) {
        // The last request is the one the question is about.
        closing = true;
        switching = null;
        resuming = false;
        leaving = true;
      } else {
        void closeWindow();
      }
    }
    return true;
  }

  async function closeWindow() {
    closing = false;
    leaving = false;
    const failures = renameFailures;
    await settled();
    // A rename that failed meanwhile: the window stays, its error in view.
    if (renameFailures !== failures) return;
    // The setting is kept before the window goes (a failed write is reported, and the window closes anyway).
    await shapesSaver.flush();
    alive = false;
    await windowClose.destroy?.();
  }

  async function saveAndLeave() {
    if (answered) return;
    answered = true;
    const failures = renameFailures;
    const ok = await save();
    await settled();
    // Read now: the window may have been asked to close, or another note opened, while the save ran.
    const fromWindow = closing;
    const target = switching;
    const resume = resuming;
    answered = false;
    leaving = false;
    closing = false;
    switching = null;
    resuming = false;
    // Nothing leaves while the save or the rename failed: their error stays in view.
    if (!ok || renameFailures !== failures) return followedHere();
    if (target !== null) moveTo(target);
    else if (fromWindow) await closeWindow();
    else if (resume) close(goLive);
    else close();
  }

  function discardAndLeave() {
    void drafts.discard(noteId);
    // « Ne pas enregistrer »: a sound kept for the note goes with its changes.
    void dropStaged();
    const fromWindow = closing;
    const target = switching;
    const resume = resuming;
    leaving = false;
    closing = false;
    switching = null;
    resuming = false;
    if (resume) close(goLive);
    else if (target !== null) moveTo(target);
    else if (fromWindow) void closeWindow();
    else close();
  }

  function stay() {
    if (answered) return;
    leaving = false;
    closing = false;
    resuming = false;
    switching = null;
    followedHere();
  }

  /** This note stays: a library screen that asked for another one goes back to following it. */
  function followedHere() {
    if (path !== currentPath) notifySaved(currentPath);
  }

  // --- Tools and style -------------------------------------------------------------------

  function showNotice(text: string, isError = false) {
    notice = text;
    noticeError = isError;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => (notice = null), NOTICE_MS);
  }

  function hiddenLayerNotice() {
    showNotice(t('editor.layers.hiddenActive'));
  }

  function setMode(mode: Mode) {
    // Another tool drops the equation being written: asked first when its code is not on the page.
    if (mode !== 'equation' && askEquation(() => setMode(mode))) return;
    if (mode !== 'text') endText();
    if (mode !== 'equation') cancelEquation();
    if (mode !== 'bookmark') endBookmark();
    tools = { ...tools, mode };
  }

  /**
   * The tool the user chose with its button or its key: the same tool again turns the selection tool from the rectangle
   * to the lasso and back (the other tools have only one way, and coming back to the selection tool from another one
   * gives the way used last: `selectPrefs`); anything else is `setMode`.
   */
  function chooseMode(mode: Mode) {
    if (mode === 'select' && tools.mode === 'select') selectPrefs.turn();
    else setMode(mode);
  }

  // --- Equations (the equation tool) ------------------------------------------------------------

  /**
   * A tap of the equation tool (or a double click on an equation): the panel for a new equation there, or for the one
   * tapped. A tap while a new equation is written, wherever it lands (on another equation too), moves where it will go:
   * the source typed stays.
   */
  function startEquation(request: { kind: 'new'; at: Vec } | { kind: 'edit'; index: number; at: Vec }) {
    if (!doc || !history || replaying || split || equationAsk) return;
    endText();
    endBookmark();
    if (tools.mode !== 'equation') tools = { ...tools, mode: 'equation' };
    if (equationEdit && equationEdit.id === null) {
      equationEdit = { ...equationEdit, at: request.at };
      return;
    }
    // The panel of an equation of the page is open: another one, or a new one, takes its place only once the changes
    // made to it are put down or let go.
    const reopened = request.kind === 'edit' ? objectsOf(doc.note)[request.index] : undefined;
    if (equationEdit && reopened?.id !== equationEdit.id) {
      if (
        askEquation(() => {
          cancelEquation();
          startEquation(request);
        })
      )
        return;
    }
    if (request.kind === 'new') {
      if (!canDraw(doc)) return hiddenLayerNotice();
      // The tool's size and colour are for the new equation, not for one selected before.
      reselect(clearSelection(doc));
      equationSessions += 1;
      equationEdit = { at: request.at, id: null, original: null, latex: '', session: equationSessions };
      return;
    }
    const object = objectsOf(doc.note)[request.index];
    if (!object || !isEquationObject(object)) return;
    if (equationEdit?.id === object.id) return;
    const box = objectBounds(object);
    // Selected while it is rewritten: the colours and the sizes act on it.
    reselect(selectItems(doc, [], [request.index]));
    equationSessions += 1;
    equationEdit = {
      at: { x: box.x, y: box.y + box.height },
      id: object.id,
      original: object,
      latex: object.latex,
      session: equationSessions,
    };
  }

  /**
   * « Poser » or « Mettre à jour » (Enter, Escape): one undoable step, none for an equation reopened and left as it was;
   * the equation selected afterwards; the panel closes.
   */
  function placeEquation(latex: string, drawing: EquationDrawing) {
    const edit = equationEdit;
    if (!edit || !doc || !history) return;
    const objects = objectsOf(doc.note);
    const index = edit.id === null ? -1 : objects.findIndex((o) => o.id === edit.id);
    const existing = index >= 0 ? objects[index] : undefined;
    if (existing && isEquationObject(existing)) {
      equationEdit = null;
      // Left as it was (Escape or « Mettre à jour » without a change): no step, as for a text frame.
      if (existing.latex === latex && existing.path === drawing.path) return reselect(selectItems(doc, [], [index]));
      const next = redrawnEquation(existing, latex, drawing);
      change(selectItems(replaceObjectAt(doc, index, next), [], [index]));
      return;
    }
    // A new one, or one that went meanwhile (deleted while its panel was open): put back as it was, rewritten. The
    // panel stays open, the source kept, while the chosen layer is hidden.
    if (!canDraw(doc)) return hiddenLayerNotice();
    equationEdit = null;
    const object = edit.original
      ? {
          ...redrawnEquation(edit.original, latex, drawing),
          layer: edit.original.layer < doc.note.layers.length ? edit.original.layer : doc.activeLayer,
        }
      : newEquationObject({
          id: newObjectId(),
          layer: doc.activeLayer,
          t: textTime(doc.note),
          at: edit.at,
          size: equationToolSize(tools),
          latex,
          drawing,
          color: tools.color,
        });
    const next = addObjectToDoc(doc, object);
    change(selectItems(next, [], [objectsOf(next.note).length - 1]));
  }

  /** The panel closes without changing anything. */
  function cancelEquation() {
    equationEdit = null;
  }

  /**
   * The panel is open and its field holds code that is not on the page: a new equation with some code, or an equation of the
   * page whose code was changed. An empty or unchanged field is nothing to lose.
   */
  function equationUnsettled(): boolean {
    const edit = equationEdit;
    if (!edit || !equationView) return false;
    const code = equationView.current().trim();
    return edit.id === null ? code !== '' : code !== edit.latex.trim();
  }

  /**
   * What would close the equation panel (another tool, undo, the replay, the split, another note, leaving the editor, the
   * window, an export) asks first when `equationUnsettled`: « L'équation en cours n'est pas posée. » with « Poser »
   * (when the code is valid: it is put down, and `proceed` goes on), « Abandonner » (the panel is dropped, `proceed` goes
   * on) and « Continuer l'écriture » (nothing changes; Escape gives this answer; `keep` runs). Returns true when it asks
   * (the caller stops: `proceed` is its way on), false when there is nothing to ask (the caller goes on itself).
   * `place` false leaves « Poser » out (undo and redo).
   */
  function askEquation(proceed: () => void, keep?: () => void, place = true): boolean {
    // A question under way (or being prepared: a second click meanwhile) takes the request: nothing is dropped behind it.
    if (equationAsk || equationChecking) return true;
    if (!equationUnsettled()) return false;
    const [view, edit] = [equationView, equationEdit];
    if (!view || !edit) return false;
    equationChecking = true;
    // The drawing of what is typed is made now, so that the question knows whether it can be put down.
    void view.settle().then((state) => {
      equationChecking = false;
      if (equationEdit !== edit) return proceed();
      equationAsk = { valid: place && state === 'valid', place, changed: edit.id !== null, proceed, keep };
    });
    return true;
  }

  /** `action`, once the equation being written is answered for (what an export or a copy of the page shows must have it). */
  function unlessWriting(action: () => void) {
    if (!askEquation(() => unlessWriting(action))) action();
  }

  /** « Poser » / « Mettre à jour » of the question: the code is put down, then what was asked goes on. */
  function answerEquationPlace() {
    const ask = equationAsk;
    if (!ask?.valid) return;
    equationAsk = null;
    equationView?.put();
    // A hidden layer keeps the panel open with its notice: nothing goes on then.
    if (equationEdit === null) ask.proceed();
    else void giveFieldBack();
  }

  /** « Abandonner »: the panel and its code are dropped, then what was asked goes on. */
  function answerEquationDrop() {
    const ask = equationAsk;
    if (!ask) return;
    equationAsk = null;
    cancelEquation();
    ask.proceed();
  }

  /** « Continuer l'écriture » (and Escape): nothing changes, the focus is back in the field. */
  function answerEquationKeep() {
    const ask = equationAsk;
    if (!ask) return;
    equationAsk = null;
    ask.keep?.();
    void giveFieldBack();
  }

  /** The focus back in the field once the dialog is gone (it gives the focus back to what had it before, after our call). */
  async function giveFieldBack() {
    await tick();
    equationView?.focusField();
  }

  /**
   * Escape: the panel ends as with Enter, the work kept (`EquationPanel.finish`): a valid code is put down or updates the
   * equation reopened, an empty field closes the panel with nothing put down, an invalid code keeps it open.
   */
  function endEquation() {
    if (equationView) equationView.finish();
    else cancelEquation();
  }

  /** The equation tool's size: the selected equations take it too. */
  function setEquationSize(size: number) {
    tools = { ...tools, equationSize: size };
    if (doc && equationTargets > 0) change(applyEquationSize(doc, size));
  }

  // --- Text frames (the text tool) ------------------------------------------------------------

  /** Where a new frame's time starts: as a stroke drawn now would (the sound's clock during a writing recording). */
  function textTime(note: Note): number {
    return writingClock ? Math.round(writingClock.noteTime(performance.now())) : nextStrokeBase(note, strokeNarration);
  }

  /** A tap of the text tool: typing in a frame of the chosen layer, or in a new frame put there. */
  function startText(request: { kind: 'new'; at: { x: number; y: number } } | { kind: 'edit'; index: number; caret: number }) {
    if (!doc || !history || !ink || replaying || split || equationAsk) return;
    if (
      askEquation(() => {
        cancelEquation();
        startText(request);
      })
    )
      return;
    cancelEquation();
    // The frame asked for, by its id: ending the typing of another one may remove that one (left empty) and move indices.
    const wanted = request.kind === 'edit' ? objectsOf(history.present.note)[request.index]?.id : undefined;
    endText();
    const current = history.present;
    if (tools.mode !== 'text') tools = { ...tools, mode: 'text' };
    textSessions += 1;
    if (request.kind === 'edit') {
      const base = current;
      const index = objectsOf(base.note).findIndex((o) => o.id === wanted);
      const frame = objectsOf(base.note)[index];
      if (!frame || !isTextObject(frame)) return;
      // The tool shows the frame's family, size and bold (what its buttons then change).
      tools = { ...tools, text: { font: frame.font, bold: frame.bold, size: frame.size } };
      history = replacePresent(history, selectItems(base, []));
      textEdit = { index, base, caret: request.caret, session: textSessions };
      return;
    }
    if (!canDraw(current)) return hiddenLayerNotice();
    const style = textSettings(tools);
    // The tap is the middle of the first line, at its left end; the lines wrap at the page's right edge.
    const object = newTextObject(ink.text, {
      id: newObjectId(),
      layer: current.activeLayer,
      t: textTime(current.note),
      x: request.at.x,
      y: request.at.y - (style.size * LINE_HEIGHT) / 2,
      text: '',
      font: style.font,
      bold: style.bold,
      size: style.size,
      color: tools.color,
      wrapWidth: newFrameWrap(current.note.page.width, request.at.x, style.size),
    });
    const next = addObjectToDoc(current, object);
    history = replacePresent(history, next);
    textEdit = { index: objectsOf(next.note).length - 1, base: current, caret: 0, session: textSessions };
  }

  /** What the frame being typed holds now: the present doc changes, without a step. */
  function typeText(text: string) {
    if (!textEdit || !history || !ink) return;
    const object = objectsOf(history.present.note)[textEdit.index];
    if (!object || !isTextObject(object) || object.text === text) return;
    history = replacePresent(history, replaceObjectAt(history.present, textEdit.index, measureText({ ...object, text }, ink.text)));
  }

  /** Two versions of the note hold the same objects and as many strokes, on the same page. */
  function sameContent(a: Doc, b: Doc): boolean {
    const content = (d: Doc) => JSON.stringify([d.note.strokes.length, objectsOf(d.note)]);
    return a.note.page === b.note.page && content(a) === content(b);
  }

  /**
   * `present` without the text frame or the bookmark being typed when it holds nothing: what a save writes while the typing
   * goes on, and what the end of the typing leaves (the doc before the typing when nothing else changed).
   */
  function withoutBlank(present: Doc): Doc {
    const edit = textEdit ?? bookmarkEdit;
    const object = edit ? objectsOf(present.note)[edit.index] : undefined;
    if (!edit || !object) return present;
    if (isTextObject(object) ? object.text.trim() !== '' : !isBookmarkObject(object) || cleanBookmarkLabel(object.label) !== '') return present;
    let without = unblanked.get(present);
    if (!without) {
      without = removeObjectAt(present, edit.index);
      if (sameContent(without, edit.base)) without = edit.base;
      unblanked.set(present, without);
    }
    return without;
  }

  /**
   * The end of the typing: one undoable step from the doc before it (none when nothing changed), the frame selected
   * afterwards; a frame left empty (or blank) goes.
   */
  function endText() {
    const edit = textEdit;
    if (!edit || !history) return;
    const present = withoutBlank(history.present);
    const kept = present === history.present;
    const object = objectsOf(present.note)[edit.index];
    textEdit = null;
    if (sameContent(present, edit.base)) {
      history = replacePresent(history, kept && object ? selectItems(edit.base, [], [edit.index]) : edit.base);
      return;
    }
    const selected = kept && object ? selectItems(present, [], [edit.index]) : present;
    history = commit(replacePresent(history, edit.base), selected);
  }

  /** The tool's family, size or bold: the frame typed in or the selected frames take it too. */
  function setTextStyle(style: Partial<TextSettings>) {
    tools = { ...tools, text: { ...textSettings(tools), ...style } };
    if (!doc || !history || !ink) return;
    if (textEdit) {
      history = replacePresent(history, { ...history.present, note: changeTexts(history.present.note, [textEdit.index], style, ink.text) });
    } else if (textTargets.length > 0) {
      change(applyTextStyle(doc, style, ink.text));
    }
  }

  // --- Bookmarks (the bookmark tool) ---------------------------------------------------------

  /** A tap of the bookmark tool: typing in the label of the bookmark under it, or in a new one put there. */
  function startBookmark(request: { kind: 'new'; at: { x: number; y: number } } | { kind: 'edit'; index: number }) {
    if (!doc || !history || !ink || replaying || split || equationAsk) return;
    if (
      askEquation(() => {
        cancelEquation();
        startBookmark(request);
      })
    )
      return;
    // The bookmark asked for, by its id: ending the typing of another one may remove that one (left empty) and move indices.
    const wanted = request.kind === 'edit' ? objectsOf(history.present.note)[request.index]?.id : undefined;
    endText();
    endBookmark();
    cancelEquation();
    const current = history.present;
    bookmarkSessions += 1;
    if (request.kind === 'edit') {
      const index = objectsOf(current.note).findIndex((o) => o.id === wanted);
      if (index < 0 || !isBookmarkObject(objectsOf(current.note)[index])) return;
      history = replacePresent(history, selectItems(current, [], [index]));
      bookmarkEdit = { index, base: current, session: bookmarkSessions };
      return;
    }
    // The tap is the middle of the bookmark's height, at its left end. A bookmark is put on the chosen layer, whatever it
    // shows (a bookmark is not hidden with its layer).
    const height = bookmarkLook('', ink.text).height;
    const object = newBookmarkObject(ink.text, {
      id: newObjectId(),
      layer: current.activeLayer,
      t: textTime(current.note),
      x: request.at.x,
      y: request.at.y - height / 2,
      label: '',
    });
    const next = addObjectToDoc(current, object);
    history = replacePresent(history, next);
    bookmarkEdit = { index: objectsOf(next.note).length - 1, base: current, session: bookmarkSessions };
  }

  /** What the bookmark being typed says now: the present doc changes, without a step. */
  function typeBookmark(label: string) {
    if (!bookmarkEdit || !history || !ink) return;
    const object = objectsOf(history.present.note)[bookmarkEdit.index];
    if (!object || !isBookmarkObject(object) || object.label === label) return;
    history = replacePresent(history, replaceObjectAt(history.present, bookmarkEdit.index, measureBookmark({ ...object, label }, ink.text)));
  }

  /**
   * The end of the typing: one undoable step from the doc before it (none when nothing changed), the bookmark selected
   * afterwards; a bookmark left without a label goes. The label is kept as `cleanBookmarkLabel` makes it.
   */
  function endBookmark() {
    const edit = bookmarkEdit;
    if (!edit || !history || !ink) return;
    let present = withoutBlank(history.present);
    const object = present === history.present ? objectsOf(present.note)[edit.index] : undefined;
    bookmarkEdit = null;
    const kept = object !== undefined && isBookmarkObject(object);
    if (kept) {
      const label = cleanBookmarkLabel(object.label);
      if (label !== object.label) present = replaceObjectAt(present, edit.index, measureBookmark({ ...object, label }, ink.text));
    }
    if (sameContent(present, edit.base)) {
      history = replacePresent(history, kept ? selectItems(edit.base, [], [edit.index]) : edit.base);
      return;
    }
    const selected = kept ? selectItems(present, [], [edit.index]) : present;
    history = commit(replacePresent(history, edit.base), selected);
  }

  /** The note opens at the bookmark `id` (the binder's summary): it is selected and shown at the middle of the editor. */
  async function showBookmark(id: string) {
    // The note, then the canvas that shows it, are in place after two ticks.
    await tick();
    await tick();
    if (!doc || !history) return;
    const index = objectsOf(doc.note).findIndex((o) => o.id === id && isBookmarkObject(o));
    if (index < 0) return showNotice(t('editor.bookmark.gone'));
    history = replacePresent(history, selectItems(doc, [], [index]));
    canvas?.centreOn(objectCentre(objectsOf(doc.note)[index]));
  }

  function setTool(tool: Tool) {
    widths[tools.tool] = tools.width;
    tools = { ...tools, tool, width: widths[tool] };
    if (doc && hasSelection) change(applyStyle(doc, { tool }));
  }

  function setColor(color: Rgba) {
    tools = { ...tools, color };
    if (textEdit && history && ink) {
      history = replacePresent(history, { ...history.present, note: changeTexts(history.present.note, [textEdit.index], { color }, ink.text) });
      return;
    }
    if (doc && hasSelection) change(applyStyle(doc, { color }));
  }

  function addCustomColor(color: Rgba) {
    customColors = rememberCustomColor(color, customColors);
    setColor({ ...color, a: 255 });
    // The colour picker took the focus: it goes back to the code being written (the keys typed next are the field's,
    // not the editor's shortcuts).
    equationView?.focusField();
  }

  function setWidth(width: number, done: boolean) {
    tools = { ...tools, width };
    if (done && doc && hasSelection) change(applyStyle(doc, { width }));
  }

  function setEraser(next: { mode?: EraserMode; radius?: number }) {
    tools = { ...tools, eraser: next.mode ?? tools.eraser, eraserRadius: next.radius ?? tools.eraserRadius };
  }

  function applyAll(what: 'color' | 'tool' | 'width') {
    if (!doc) return;
    const style = what === 'color' ? { color: tools.color } : what === 'tool' ? { tool: tools.tool } : { width: tools.width };
    change(applyStyle(doc, style, true));
  }

  /** An undoable change. */
  function change(next: Doc) {
    if (history) history = commit(history, next);
  }

  /** The frame typed in (the canvas shows its field), while one is. */
  const editing = $derived(textEdit ? { index: textEdit.index, caret: textEdit.caret, session: textEdit.session } : null);

  /** A change of selection or active layer: not an undo step. */
  function reselect(next: Doc) {
    if (history) history = replacePresent(history, next);
  }

  function doUndo() {
    if (equationAsk || askEquation(doUndo, undefined, false)) return;
    endText();
    endBookmark();
    cancelEquation();
    if (history && !split?.busy) history = undo(history);
  }

  function doRedo() {
    if (equationAsk || askEquation(doRedo, undefined, false)) return;
    endText();
    endBookmark();
    cancelEquation();
    if (history && !split?.busy) history = redo(history);
  }

  /** How long a clipboard key waits for the browser's event before using the clipboard API, milliseconds. */
  const CLIPBOARD_EVENT_WAIT_MS = 60;

  // --- Clipboard (M8): strokes travel as marked JSON text on the system clipboard, so that a
  // paste works in another note, window or session (`lib/editor/clipboard.ts`). The keys go
  // through the browser's copy / cut / paste events (no permission to ask); the buttons of the
  // selection panel use the asynchronous clipboard API.

  /** Whether the editing keys are free to act now (no dialog, split panel or replay). */
  function canEditNow(target: EventTarget | null): boolean {
    if (!doc || leaving || equationAsk || offer || exporting || printing || video || revisionDialog || share.panelOpen || modalOpen()) return false;
    return !split && !replaying && !isTyping(target);
  }

  /** Pastes strokes and text frames from the clipboard as one undoable step (the copies are then selected). */
  function pasteDecoded(strokes: Stroke[], objects: PageObject[] = []) {
    if (!doc) return;
    if (!canDraw(doc)) return hiddenLayerNotice();
    const engine = ink?.text;
    const measured = engine ? objects.map((o) => (isTextObject(o) ? measureText(o, engine) : isBookmarkObject(o) ? measureBookmark(o, engine) : o)) : objects;
    change(pasteStrokes(doc, strokes, pasteTime(doc.note), measured));
  }

  /**
   * When pasted strokes begin (M17): during a writing recording, at the sound's current time (O15); after a note-time
   * narration that ends after the ink, after it (O14); otherwise the editor's rule (undefined: after the note's ink).
   */
  function pasteTime(note: Note): number | undefined {
    if (writingClock) return writingClock.noteTime(performance.now());
    const end = noteSoundEnd(strokeNarration);
    return end !== null && end > lastTimeWithRoom(note, STROKE_ROOM_MS) ? nextStrokeBase(note, strokeNarration) : undefined;
  }

  /**
   * Whether a copy, cut or paste event came since the last clipboard key. Chromium raises them
   * for the key by itself; if one does not (nothing for it to copy on the page), the key falls
   * back on the asynchronous clipboard API a moment later.
   */
  let clipboardEventSeen = false;

  function expectClipboardEvent(kind: 'copy' | 'cut' | 'paste') {
    clipboardEventSeen = false;
    setTimeout(() => {
      if (clipboardEventSeen || !doc) return;
      if (kind === 'paste') void pasteFromClipboard(true);
      else if (hasSelection) void copyToClipboard(kind === 'cut');
    }, CLIPBOARD_EVENT_WAIT_MS);
  }

  function clipboardEvent(e: ClipboardEvent, cut: boolean) {
    clipboardEventSeen = true;
    if (!canEditNow(e.target) || !doc || !hasSelection) return;
    e.preventDefault();
    if (canvas?.dragging()) return;
    e.clipboardData?.setData('text/plain', encodeClipboard(selectedStrokes(doc), selectedObjects(doc)));
    if (cut) change(deleteSelection(doc));
  }

  function onpaste(e: ClipboardEvent) {
    clipboardEventSeen = true;
    if (!canEditNow(e.target)) return;
    const content = decodeClipboard(e.clipboardData?.getData('text/plain') ?? '');
    // Foreign content (text, an image…) is left alone.
    if (!content) return;
    e.preventDefault();
    if (!canvas?.dragging()) pasteDecoded(content.strokes, content.objects);
  }

  /** The selection panel's Copy and Cut buttons. */
  async function copyToClipboard(cut: boolean) {
    const source = doc;
    if (!source || !hasSelection) return;
    try {
      await navigator.clipboard.writeText(encodeClipboard(selectedStrokes(source), selectedObjects(source)));
    } catch {
      return showNotice(t('editor.clipboard.failed'), true);
    }
    // Cut deletes what was copied, unless the document changed while the clipboard was written.
    if (cut && doc === source) change(deleteSelection(source));
  }

  /** The selection panel's Paste button (or the Ctrl+V key, `quiet`: without a word when the clipboard is not ours). */
  async function pasteFromClipboard(quiet = false) {
    const gen = generation;
    let text = '';
    try {
      text = await navigator.clipboard.readText();
    } catch {
      return showNotice(t('editor.clipboard.failed'), true);
    }
    // Asked for the page as it was: not for another note, nor under a replay or the split panel, opened while it was read.
    if (gen !== generation || locked) return;
    const content = decodeClipboard(text);
    if (content) pasteDecoded(content.strokes, content.objects);
    else if (!quiet) showNotice(t('editor.clipboard.nothing'));
  }

  // --- Page format (M8) ------------------------------------------------------------------

  /** Tells the user when ink fell out of the page by a change of format (it is kept, not drawn). */
  function inkOutsideNotice(before: Doc, after: Doc) {
    const outside = strokesOutsidePage(after.note) - strokesOutsidePage(before.note);
    if (outside > 0) showNotice(outside === 1 ? t('editor.page.inkOutsideOne') : t('editor.page.inkOutsideMany', { count: outside }));
  }

  function changeFormat(next: Doc) {
    if (!doc || next === doc) return;
    const before = doc;
    change(next);
    inkOutsideNotice(before, next);
  }

  function duplicate() {
    if (!doc) return;
    if (!canDraw(doc)) return hiddenLayerNotice();
    change(duplicateSelection(doc));
  }

  // --- The page's context menu (a mouse's right click on the page, `Canvas.svelte`) --------------------------------

  /** The page menu, open at the right click: where (window pixels) and the page point under the pointer. */
  let pageMenu = $state<{ at: Point; page: Vec } | null>(null);

  /** « Modifier » of the one text frame, equation or bookmark selected: what a double click on it does. */
  function editSelected(at: Vec) {
    if (!doc || doc.selection.length > 0) return;
    const [index, ...others] = objectSelection(doc);
    const object = index === undefined ? undefined : objectsOf(doc.note)[index];
    if (!object || others.length > 0) return;
    if (isTextObject(object)) startText({ kind: 'edit', index, caret: object.text.length });
    else if (isEquationObject(object)) startEquation({ kind: 'edit', index, at });
    else if (isBookmarkObject(object)) startBookmark({ kind: 'edit', index });
  }

  /**
   * The entries of the page menu, of the commands the selection block and the keys already have. With a selection: copy, cut,
   * paste, duplicate, then « Modifier » (one frame, equation or bookmark), « Redresser les formes » (strokes selected), and
   * delete. Without: paste, select all, then undo and redo. « Coller » is always offered: the clipboard cannot be read
   * to know whether it holds strokes without asking its permission, and pasting what is not ours says so.
   */
  function pageMenuItems(menu: { page: Vec }): MenuItem[] {
    const current = doc;
    if (!current) return [];
    const paste: MenuItem = { id: 'paste', label: t('editor.selection.paste'), onselect: () => void pasteFromClipboard() };
    if (!anySelected(current)) {
      return [
        paste,
        { id: 'select-all', label: t('contextMenu.selectAll'), onselect: () => reselect(selectAll(current)) },
        {
          id: 'undo',
          label: t('contextMenu.page.undo'),
          separatorBefore: true,
          disabled: !history || !canUndo(history),
          onselect: doUndo,
        },
        { id: 'redo', label: t('contextMenu.page.redo'), disabled: !history || !canRedo(history), onselect: doRedo },
      ];
    }
    const objects = objectSelection(current);
    const lone = objects.length === 1 && current.selection.length === 0 ? objectsOf(current.note)[objects[0]] : undefined;
    const items: MenuItem[] = [
      { id: 'copy', label: t('editor.selection.copy'), onselect: () => void copyToClipboard(false) },
      { id: 'cut', label: t('editor.selection.cut'), onselect: () => void copyToClipboard(true) },
      paste,
      { id: 'duplicate', label: t('editor.selection.duplicate'), onselect: duplicate },
    ];
    if (lone && (isTextObject(lone) || isEquationObject(lone) || isBookmarkObject(lone))) {
      items.push({ id: 'edit', label: t('contextMenu.page.edit'), separatorBefore: true, onselect: () => editSelected(menu.page) });
    }
    if (current.selection.length > 0) {
      items.push({ id: 'straighten', label: t('editor.straighten.button'), separatorBefore: !lone, onselect: straighten });
    }
    items.push({
      id: 'delete',
      label: t('editor.selection.delete'),
      danger: true,
      separatorBefore: true,
      onselect: () => change(deleteSelection(current)),
    });
    return items;
  }

  /**
   * Puts a background image, switching the note's orientation first when the user asked to (one undoable step). While a
   * text frame or a bookmark is typed (the image was long to prepare), the typing goes on and the image is the step before
   * it: the typing starts from the note that has the image.
   */
  function setImage(image: BackgroundImage, pixels: PixelsRef, orientation?: Orientation) {
    if (!doc || !history || locked) return;
    const put = (to: Doc) => setBackgroundImage(orientation ? setOrientation(to, orientation) : to, image, pixels);
    const typing = textEdit ?? bookmarkEdit;
    if (!typing) return changeFormat(put(doc));
    const base = put(typing.base);
    history = replacePresent(commit(replacePresent(history, typing.base), base), put(doc));
    if (textEdit) textEdit = { ...textEdit, base };
    else if (bookmarkEdit) bookmarkEdit = { ...bookmarkEdit, base };
  }

  /**
   * An image starts to be prepared for this note: the answer tells, once it is ready, whether it may still be put here. Not on
   * another note opened meanwhile, nor under a replay or the split panel: a notice says it was not put.
   */
  function claimImage(): (name: string) => boolean {
    const gen = generation;
    return (name) => {
      if (!alive) return false;
      const why = gen !== generation ? 'background.editor.otherPage' : locked ? 'background.editor.pageLocked' : null;
      if (why !== null) showNotice(t(why, { name }), true);
      return why === null;
    };
  }

  /** The panel's values change (live): the preview follows, and they are kept soon. */
  function setShapes(next: ShapeSettings) {
    const values = clampShapeSettings(next);
    if (sameShapeSettings(values, shapes)) return;
    chosenShapes = values;
    shapesSaver.update(values);
  }

  /** The panel opens or closes; closing keeps the values at once. */
  function openShapes(open: boolean) {
    if (open) shapesOpen = true;
    else closeShapes(false);
  }

  /** Closes the panel without straightening; `refocus`: the focus goes back to its small button. */
  function closeShapes(refocus: boolean) {
    const wasOpen = shapesOpen;
    shapesOpen = false;
    void shapesSaver.flush();
    if (wasOpen && refocus) void tick().then(() => toolbar?.focusShapesButton());
  }

  /** "Redresser les formes" with the setting: one undoable step, or a notice saying why nothing changed. */
  function straighten() {
    if (!doc || !ink || split || replaying) return;
    if (!hasSelection) return showNotice(t('editor.straighten.disabledHint'));
    // The panel did its job: it goes (the focus back to its button when it was in the panel).
    if (shapesOpen) closeShapes(!!document.activeElement?.closest('[data-panel="straighten"]'));
    const { doc: next, shapes: count } = straightenSelection(doc, ink, toShapeTuning(shapes));
    if (count === 0) {
      const [line, closed] = [shapes.minSizeMm, closedMinMm(shapes.minSizeMm)].map((mm) => formatShapeNumber(mm, currentLocale()));
      return showNotice(t('editor.straighten.none', { line, closed }));
    }
    change(next);
    showNotice(count === 1 ? t('editor.straighten.doneOne') : t('editor.straighten.doneMany', { count }));
  }

  /** "Revenir à l'original", confirmed: the original's ink, as one undoable step. */
  function revertOriginal() {
    if (!doc || !original || original.source === 'none' || split || replaying) return;
    // The original's ink would replace the strokes timed on the sound being recorded (O20).
    if (recorder.busy) return showNotice(t('editor.replay.recordingBusy'), true);
    const next = revertToOriginal(doc, original);
    if (next === doc) return;
    change(next);
    const tabletPage = original.source === 'tablet';
    showNotice(
      tabletPage && original.strokes.length === 0
        ? t('editor.original.doneEmpty')
        : tabletPage && original.partial
          ? t('editor.original.donePartial')
          : t('editor.original.done'),
    );
  }

  // --- Export, copy, split ----------------------------------------------------------------

  /** The note as the user sees it, with the title shown in the title field. */
  function currentSource(): ExportSource | null {
    return doc ? { path: currentPath, note: { ...doc.note, title }, imageKey: doc.backgroundPixels?.key } : null;
  }

  function openExport() {
    const source = currentSource();
    if (source) exporting = [source];
  }

  function openPrint() {
    const source = currentSource();
    if (source) printing = [source];
  }

  /**
   * Ctrl + P: « Imprimer… » of the note, unless something else has the window (a dialog, the share, a question, the
   * split panel is not one: its button is open too). What is being typed goes into the note first, as leaving its field
   * does for the button.
   */
  function printFromKey() {
    if (!doc || leaving || offer || exporting || printing || video || share.panelOpen || revisionDialog || modalOpen()) return;
    endText();
    endBookmark();
    endEquation();
    openPrint();
  }

  function closeVideo() {
    video = null;
    // A dialog that goes away takes its export with it (or ends it): the window is free again.
    videoRunning = false;
  }

  function openVideo() {
    // The video is the timeline the recording is writing (O20).
    if (recorder.busy) return showNotice(t('editor.replay.recordingBusy'), true);
    const source = currentSource();
    if (source) video = source;
  }

  async function copyImage() {
    const source = currentSource();
    if (!source || copying) return;
    copying = true;
    try {
      await api.copyNoteImage(source, copyDpi(source));
      showNotice(t('editor.copyImage.done'));
    } catch (error) {
      showNotice(t('editor.copyImage.failed', { message: errorMessage(error) }), true);
    } finally {
      copying = false;
    }
  }

  function defaultSplitTitle(mode: SplitMode): string {
    const base = title.trim() || t('editor.untitled');
    return t(mode === 'time' ? 'editor.split.titleTime' : 'editor.split.titleZone', { title: base });
  }

  /** The split button: opens the panel, or closes it. */
  function toggleSplit() {
    if (!doc) return;
    if (split) return cancelSplit();
    // A split by time cuts the timeline the recording is writing (O20).
    if (recorder.busy) return showNotice(t('editor.replay.recordingBusy'), true);
    if (askEquation(toggleSplit)) return;
    cancelEquation();
    if (hasSelection) reselect(clearSelection(doc));
    const span = timeRange(doc.note);
    split = {
      mode: 'time',
      at: span ? Math.round((span.min + span.max) / 2) : 0,
      zone: null,
      title: defaultSplitTitle('time'),
      titleEdited: false,
      cutSound: false,
      overlapMs: SOUND_OVERLAP.initial,
      busy: false,
      error: null,
    };
    side.open();
  }

  function cancelSplit() {
    if (split && !split.busy) split = null;
  }

  function setSplitMode(mode: SplitMode) {
    if (!split || split.busy) return;
    split.mode = mode;
    split.error = null;
    if (!split.titleEdited) split.title = defaultSplitTitle(mode);
  }

  /**
   * Splits the note: the new note is created in the same binder and the kept part is saved over
   * this one (unsaved changes included). The editor then shows the kept part, saved, with a fresh
   * undo history. « Couper aussi le son »: Rust gives each note its part of the narration, in the same writes.
   */
  function confirmSplit() {
    const state = split;
    const cuts = cutsSound;
    const spec: SplitSpec | null =
      splitSpec?.kind === 'time' && state && cuts ? { ...splitSpec, soundOverlapMs: state.overlapMs } : splitSpec;
    if (!state || !spec || state.busy || !canSplit(preview)) return;
    state.busy = true;
    state.error = null;
    void enqueue(async () => {
      const present = history?.present;
      if (!present || !stamp) return;
      const gen = generation;
      const target = currentPath;
      // What the note holds of its tablet page differs from what the file says (Q27: gone back to the whole page, or that
      // undone, and not saved yet): saved first, the split itself leaves the file's mark as it is.
      if (partialNote && (present.partialPage === true) !== savedPartial && !(await writeNote())) return;
      if (gen !== generation) return;
      saving = true;
      try {
        const result = await api.splitNote(
          target,
          { ...present.note, title },
          stamp,
          spec,
          state.title.trim(),
          present.backgroundPixels?.key,
        );
        if (gen !== generation) return;
        const fresh = docFromNote(result.note, t('editor.layers.defaultName', { n: 1 }));
        // The kept part has the same background image, with the same pixels.
        const pixels = result.note.backgroundImage ? present.backgroundPixels : undefined;
        const start: Doc = {
          ...fresh,
          ...(pixels ? { backgroundPixels: pixels } : {}),
          ...(present.partialPage ? { partialPage: true } : {}),
        };
        // A frame or a bookmark being typed, an equation being written, belong to the doc that goes.
        textEdit = null;
        bookmarkEdit = null;
        equationEdit = null;
        history = createHistory(start);
        savedNote = start.note;
        stamp = result.stamp;
        conflict = null;
        saveError = null;
        disk = null;
        split = null;
        showNotice(t('editor.split.done', { title: result.created.title }));
        notifySaved(target);
        void refreshOriginal();
        // Its sound is shorter now, or gone.
        if (cuts) void loadNarration();
      } catch (error) {
        if (gen === generation) state.error = errorMessage(error);
      } finally {
        saving = false;
        state.busy = false;
      }
    }, undefined).then(() => {
      // Skipped (another note was opened meanwhile): nothing is left to wait for.
      state.busy = false;
    });
  }

  // --- Replay and narration ---------------------------------------------------------------

  function enterReplay() {
    if (!doc || split || replaying || canvas?.dragging()) return;
    // A writing recording is writing the timeline the replay would play (O20).
    if (recorder.busy) return showNotice(t('editor.replay.recordingBusy'), true);
    // An equation being written is dropped (the replay is read-only): asked about first.
    if (askEquation(enterReplay)) return;
    cancelEquation();
    // The replay shows Son (the narration) and gives the tab back when it ends. The forced view is not remembered:
    // leaving the editor during the replay must keep the view the user had (the stored one).
    sideBeforeReplay = side.snapshot();
    side.open('sound', { persist: false });
    player.load(doc.note);
    narrationError = null;
    // The writing recording's panel, if it was open, is not the replay's.
    recordOpen = false;
    confirmDelete = false;
    replaying = true;
    void loadNarration();
  }

  function leaveReplay() {
    // Leaving would drop a narration being recorded: stop or cancel it first.
    if (!replaying || recorder.busy) return;
    resetReplay();
  }

  function toggleReplay() {
    if (replaying) leaveReplay();
    else enterReplay();
  }

  /** Back to editing (also when another note is opened): the replay, its sound and a recording are dropped. */
  function resetReplay() {
    player.pause();
    replaying = false;
    narrationError = null;
    narrationLoading = false;
    recordOpen = false;
    confirmDelete = false;
    dropNarrationSound();
    if (sideBeforeReplay) {
      side.restore(sideBeforeReplay);
      sideBeforeReplay = null;
    }
  }

  /**
   * The editor lets go of a recording nobody stopped (it is closed, or opens another note): it is
   * saved into the note it was made for. If that fails Rust keeps it, pending, with a backup.
   */
  function salvageRecording() {
    if (recorder.phase !== 'recording') return;
    // A replay recording runs only in a replay; outside one it is a writing recording.
    if (!replaying) {
      // Kept by Rust in memory with its backup copy (the draft keeps the strokes). Without its clock, its own stop is
      // already on its way (« Annuler »).
      const writing = writingClock;
      writingClock = null;
      if (writing) void recorder.stop(true, null, null, writing.noteZeroWallMs);
      return;
    }
    player.pause();
    void recorder.stop(true, stamp, currentPath, replayStartedAt);
  }

  /** Reads the narration stored in the note (what the Son tab, the replay bar and the strokes' times go by). */
  async function loadNarration() {
    const gen = generation;
    const target = currentPath;
    try {
      const info = await api.narrationInfo(target);
      if (gen !== generation || target !== currentPath) return;
      narration = info;
      narrationError = null;
      if (!info) dropNarrationSound();
    } catch (error) {
      if (gen !== generation || target !== currentPath) return;
      narration = null;
      if (replaying) narrationError = t('replay.narrationFailed', { message: errorMessage(error) });
      dropNarrationSound();
    }
  }

  /** The "Lire avec la narration" switch: fetches the sound and takes the options it was recorded with. */
  async function playAlong(on: boolean) {
    const info = narration;
    if (!on || !info) return dropNarrationSound();
    const gen = generation;
    narrationLoading = true;
    narrationError = null;
    try {
      const sound = await api.narrationAudio(currentPath);
      if (gen !== generation || !replaying || narration !== info) return;
      const url = URL.createObjectURL(new Blob([sound], { type: narrationType(sound) }));
      dropNarrationSound();
      narrationUrl = url;
      player.setOptions({ speed: info.speed, maxPauseMs: info.maxPauseMs });
      // A sound that begins before instant 0 (live recordings do) gets a lead-in on the timeline.
      player.setNarrationSpan(Math.max(0, -info.startMs), info.startMs + info.durationMs);
    } catch (error) {
      if (gen === generation) narrationError = t('replay.narrationFailed', { message: errorMessage(error) });
    } finally {
      if (gen === generation) narrationLoading = false;
    }
  }

  /** The sound is no longer played along: the replay is as long as the drawing again. */
  function dropNarrationSound() {
    if (narrationUrl !== null) {
      try {
        URL.revokeObjectURL(narrationUrl);
      } catch {
        // Nothing to release.
      }
      narrationUrl = null;
    }
    player.setNarrationSpan(0, 0);
  }

  async function chooseMicrophone(device: string | null) {
    chosenMicrophone = device;
    try {
      const next = await api.setMicrophone(device);
      chosenMicrophone = next.microphone;
      onchange?.(next);
    } catch (error) {
      chosenMicrophone = undefined;
      showNotice(errorMessage(error), true);
    }
  }

  /** « Démarrer »: the replay plays from the start, with the options it has now, while the microphone records. */
  async function startRecording() {
    if (!replaying || recorder.busy) return;
    dropNarrationSound();
    player.pause();
    const { speed, maxPauseMs } = player.options;
    const started = await recorder.start(microphone, { kind: 'replay', path: currentPath, speed, maxPauseMs, startMs: 0 });
    if (!started) return;
    player.seek(0);
    player.play();
    // The replay is at instant 0 and playing from now on (a position other than 0 is allowed for).
    replayStartedAt = Date.now() - player.position;
  }

  /** Stops the recording; saved, it goes into the note's file and the note's stamp changes. */
  async function stopRecording(save: boolean) {
    if (recorder.phase !== 'recording') return;
    // The replay ends with the recording. Closing the panel now, while it is still busy, keeps its
    // microphone picker from listening again in between.
    player.pause();
    if (save) recordOpen = false;
    const result = await enqueue(
      async () => {
        // The note's current path (it may have been renamed) and stamp, and the replay's time origin.
        const outcome = await recorder.stop(
          save,
          save ? stamp : null,
          save ? currentPath : null,
          save ? replayStartedAt : null,
        );
        if (outcome.saved?.stamp) stamp = outcome.saved.stamp;
        return outcome;
      },
      { ok: false, saved: null },
    );
    if (!result.ok || !result.saved) return;
    // « Remplacer » was answered: a sound kept for the next save would overwrite this one, it goes now that this one is in.
    await dropStaged();
    showNotice(t('narration.record.saved', { duration: clock(result.saved.durationMs) }));
    await loadNarration();
  }

  /**
   * « Démarrer » outside a replay (« Pendant que j'écris », M17): the sound is recorded in note time, after the ink the
   * note holds (`writingOrigin`); from the moment Rust answered, the strokes drawn take their times from its clock.
   */
  async function startWriting() {
    if (replaying || recorder.busy || !history) return;
    // « Remplacer » was answered: a sound kept for the next save stays until this one is stopped and kept.
    const started = await recorder.start(microphone, { kind: 'writing', path: currentPath });
    if (!started || !alive || !history) return;
    writingClock = new WritingClock(writingOrigin(history.present.note), performance.now(), Date.now());
  }

  /**
   * « Arrêter » (`keep`) or « Annuler » of a writing recording. Stopped and kept, Rust keeps the sound in memory and the
   * note is saved with it at once (O10); cancelled, the sound goes and the strokes stay (O16).
   */
  async function stopWriting(keep: boolean) {
    const clockNow = writingClock;
    if (recorder.phase !== 'recording' || !clockNow) return;
    // Strokes begun from now on follow the editor's rule; one being drawn keeps the sound's clock to its end.
    writingClock = null;
    const end = clockNow.noteTime(performance.now());
    if (keep) recordOpen = false;
    const gen = generation;
    const outcome = await recorder.stop(keep, null, null, keep ? clockNow.noteZeroWallMs : null);
    const key = outcome.saved?.staged;
    if (!keep || !key || !alive || gen !== generation) return;
    const durationMs = outcome.saved?.durationMs ?? 0;
    stagedNarration = {
      key,
      durationMs,
      // The sound ended when « Arrêter » was pressed: it lies before that in note time (Rust's own start is read back).
      info: { durationMs, base: 'note', speed: 1, maxPauseMs: null, startMs: Math.round(end - durationMs) },
    };
    savingSound = true;
    let saved: boolean;
    try {
      saved = await save();
    } finally {
      savingSound = false;
    }
    if (!alive || gen !== generation) return;
    if (saved) showNotice(t('editor.sound.saved', { duration: clock(durationMs) }));
    else showNotice(t('editor.sound.notSaved'), true);
  }

  /** « Réessayer »: the kept recording goes into the note as it is now (its current path and stamp). */
  async function retryRecording() {
    const saved = await enqueue(async () => {
      const result = await recorder.retry(currentPath, stamp);
      if (result?.stamp) stamp = result.stamp;
      return result;
    }, null);
    if (!saved) return;
    recordOpen = false;
    // As at the stop of a recording: a sound kept for the next save would overwrite this one.
    await dropStaged();
    dropNarrationSound();
    showNotice(t('narration.record.saved', { duration: clock(saved.durationMs) }));
    await loadNarration();
  }

  async function deleteNarration() {
    confirmDelete = false;
    await enqueue(async () => {
      if (!stamp) return;
      try {
        stamp = await api.deleteNarration(currentPath, stamp);
        dropNarrationSound();
        showNotice(t('narration.stored.deleted'));
      } catch (error) {
        showNotice(t('narration.stored.deleteFailed', { message: errorMessage(error) }), true);
      }
    }, undefined);
    await loadNarration();
  }

  // --- Keyboard ---------------------------------------------------------------------------

  function isTyping(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (target instanceof HTMLInputElement) {
      return !['checkbox', 'radio', 'range', 'color', 'button'].includes(target.type);
    }
    return target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement || target.isContentEditable;
  }

  /** Space presses buttons, toggles checkboxes and radios…: it pans only elsewhere. */
  function spaceActivates(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (
      target instanceof HTMLButtonElement ||
      target instanceof HTMLInputElement ||
      target instanceof HTMLSelectElement ||
      target instanceof HTMLTextAreaElement ||
      target instanceof HTMLAnchorElement ||
      target.isContentEditable
    ) {
      return true;
    }
    const role = target.getAttribute('role') ?? '';
    return ['button', 'checkbox', 'radio', 'switch', 'link', 'tab', 'option', 'menuitem', 'menuitemcheckbox', 'menuitemradio'].includes(role);
  }

  /** In replay mode Space also works on the timeline (a range input); buttons and fields keep it. */
  function spacePlays(target: EventTarget | null): boolean {
    if (target instanceof HTMLInputElement && target.type === 'range') return true;
    return !spaceActivates(target);
  }

  /**
   * What `action` (the key mapping, `lib/editor/keys.ts`) does here once the gates of `onkeydown` let it through.
   * `close`, `save`, `previousPage` and `nextPage` are handled before (or, with a modal open, belong to the modal).
   */
  function runEditorKey(e: KeyboardEvent, action: EditorKeyAction) {
    if (!doc) return;
    switch (action.kind) {
      case 'leaveReplay':
        e.preventDefault();
        leaveReplay();
        break;
      case 'playPause':
        if (spacePlays(e.target)) {
          e.preventDefault();
          // The replay of a recording runs on its own.
          if (!recorder.busy) player.toggle();
        }
        break;
      case 'fit':
        e.preventDefault();
        canvas?.fit();
        break;
      case 'fitWidth':
        e.preventDefault();
        canvas?.fitWidth();
        break;
      // Copy, cut and paste: the browser's clipboard events do the work (see `onpaste`).
      case 'copy':
      case 'cut':
      case 'paste':
        expectClipboardEvent(action.kind);
        break;
      case 'undo':
        e.preventDefault();
        doUndo();
        break;
      case 'redo':
        e.preventDefault();
        doRedo();
        break;
      case 'selectAll':
        e.preventDefault();
        reselect(selectAll(doc));
        break;
      case 'delete':
        if (hasSelection) {
          e.preventDefault();
          change(deleteSelection(doc));
        }
        break;
      // Escape is `onescape`'s: it never gets here.
      case 'escape':
        break;
      case 'panHold':
        // Space on a focused control (button, checkbox, radio…) works it; elsewhere it pans while held.
        if (!spaceActivates(e.target)) {
          e.preventDefault();
          spaceDown = true;
        }
        break;
      case 'select':
        // Held down, the key does not go round the two ways: one turn per press.
        if (!(e.repeat && tools.mode === 'select')) chooseMode('select');
        break;
      case 'pen':
      case 'eraser':
      case 'text':
      case 'equation':
      case 'bookmark':
      case 'pan':
        setMode(action.kind);
        break;
      case 'replay':
        enterReplay();
        break;
      case 'straighten':
        straighten();
        break;
      case 'close':
      case 'save':
      case 'print':
      case 'previousPage':
      case 'nextPage':
        break;
      default:
        action.kind satisfies never;
    }
  }

  /**
   * Escape, by steps (`lib/editor/escape.ts`): one press does the smallest step that applies. Dialogs, and a field typed
   * in, keep their own Escape; a key held down does one step only.
   */
  function onescape(e: KeyboardEvent) {
    if (!doc) return;
    const step = escapeStep({
      leaving,
      owned: modalOpen() || !!exporting || !!printing || !!video || share.panelOpen || !!revisionDialog || !!offer,
      dragging: canvas?.dragging() ?? false,
      editingText: textEdit !== null || bookmarkEdit !== null,
      editingEquation: equationEdit !== null,
      split: split !== null,
      settings: shapesPanel,
      typing: isTyping(e.target),
      question: confirmDelete || (backgroundSection?.questionOpen() ?? false),
      replaying,
      cropping: tools.mode === 'crop',
      selected: selectionCount(doc),
    });
    if (step === 'ignore') return;
    e.preventDefault();
    switch (step) {
      case 'stay':
        return stay();
      case 'cancelDrag':
        return canvas?.cancelGesture();
      case 'endText':
        endText();
        return endBookmark();
      case 'endEquation':
        return endEquation();
      case 'closeSplit':
        return cancelSplit();
      case 'closeSettings':
        return closeShapes(true);
      case 'question':
        if (confirmDelete) confirmDelete = false;
        else backgroundSection?.cancelQuestion();
        return;
      case 'leaveReplay':
        // Leaving the replay would drop the narration being recorded: say so rather than do nothing.
        return recorder.busy ? showNotice(t('editor.replay.recordingBusy'), true) : leaveReplay();
      case 'leaveCrop':
        return setMode('select');
      case 'deselect':
        return reselect(clearSelection(doc));
      case 'leave':
        return back();
      default:
        step satisfies never;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    const action = editorKeyAction(e, { replaying });
    // Ctrl + W and Ctrl + F4 close what is open here; a dialog's are its own (`Modal`).
    const closes = action?.kind === 'close' && !modalOpen();
    if (!doc) {
      if (closes) {
        e.preventDefault();
        back();
      }
      return;
    }
    if (action?.kind === 'save') {
      e.preventDefault();
      // `dirty` ignores the title: a title typed alone is renamed by `save` too.
      if (dirty || titleEdited()) void save();
      return;
    }
    // Ctrl + P: Ardoise's printing of the note, like the toolbar's button (never the web view's; held down it asks once).
    if (action?.kind === 'print') {
      e.preventDefault();
      if (!e.repeat) printFromKey();
      return;
    }
    if (e.key === 'Escape' && !e.ctrlKey && !e.metaKey && !e.altKey) {
      if (!e.repeat && !e.defaultPrevented) onescape(e);
      return;
    }
    if (leaving || equationAsk) return;
    // A dialog or the split panel is open: the editing keys wait; Ctrl + W closes the panel.
    // The recovery question (`offer`) and any other modal too: their answer comes first.
    if (exporting || printing || video || share.panelOpen || revisionDialog || offer || modalOpen()) return;
    if (split) {
      if (closes) {
        e.preventDefault();
        cancelSplit();
      }
      return;
    }
    if (closes) {
      e.preventDefault();
      // A gesture under way commits first; replay is left before the note.
      if (canvas?.dragging()) return;
      if (replaying) leaveReplay();
      else back();
      return;
    }
    if (isTyping(e.target)) return;
    // Alt + ← / →: the previous / next page (not while the pen is down, nor with other modifiers).
    if (action?.kind === 'previousPage' || action?.kind === 'nextPage') {
      e.preventDefault();
      if (!canvas?.dragging()) void goPage(action.kind === 'previousPage' ? -1 : 1);
      return;
    }
    // A gesture under way commits on top of the doc it started from: changing the doc meanwhile
    // (undo, redo, delete, paste, select all…) would be overwritten, so those keys wait (Escape drops the gesture).
    if (canvas?.dragging() && (e.ctrlKey || e.metaKey || ['Delete', 'Backspace'].includes(e.key))) {
      e.preventDefault();
      return;
    }
    if (action) runEditorKey(e, action);
  }

  function onkeyup(e: KeyboardEvent) {
    if (e.key === ' ') spaceDown = false;
  }
</script>

<svelte:window
  {onkeydown}
  {onkeyup}
  {onpaste}
  oncopy={(e) => clipboardEvent(e, false)}
  oncut={(e) => clipboardEvent(e, true)}
  onblur={() => (spaceDown = false)} />

<section class="editor" data-path={currentPath} data-library={app.library} data-dirty={dirty ? 'yes' : 'no'}>
  <header class="editor-top">
    <button type="button" class="button ghost" title={t('editor.backTitle')} onclick={back}>
      <span aria-hidden="true">←</span>
      {t('editor.back')}
    </button>
    <label class="title-field">
      <span class="visually-hidden">{t('editor.title')}</span>
      <input
        type="text"
        bind:value={titleDraft}
        placeholder={t('editor.untitled')}
        disabled={!doc || recorder.busy}
        onblur={retitle}
        onkeydown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur();
          if (e.key === 'Escape') {
            titleDraft = title;
            e.currentTarget.blur();
          }
        }}
      />
    </label>
    {#if place}
      <div class="page-nav" role="group" aria-label={t('editor.pages.label')} data-slot="page-nav">
        <button
          type="button"
          class="button ghost"
          data-action="page-previous"
          disabled={place.index === 0}
          title={t('editor.pages.previousTitle')}
          aria-label={t('editor.pages.previous')}
          onclick={() => void goPage(-1)}><span aria-hidden="true">‹</span></button
        >
        <span class="page-position" data-slot="page-position" title={t('editor.pages.position', { n: place.index + 1, count: place.count })}>
          {place.index + 1} / {place.count}
        </span>
        <button
          type="button"
          class="button ghost"
          data-action="page-next"
          disabled={place.index === place.count - 1}
          title={t('editor.pages.nextTitle')}
          aria-label={t('editor.pages.next')}
          onclick={() => void goPage(1)}><span aria-hidden="true">›</span></button
        >
      </div>
    {/if}
    <span class="status" class:unsaved={dirty} role="status">
      {#if saving}
        {t('editor.saving')}
      {:else if doc}
        {dirty ? t('editor.unsaved') : t('editor.saved')}
      {/if}
    </span>
    <div class="top-actions">
      <button
        type="button"
        class="button ghost"
        disabled={!history || !canUndo(history) || replaying}
        title={t('editor.undo')}
        aria-label={t('editor.undo')}
        onclick={doUndo}><span aria-hidden="true">↶</span></button
      >
      <button
        type="button"
        class="button ghost"
        disabled={!history || !canRedo(history) || replaying}
        title={t('editor.redo')}
        aria-label={t('editor.redo')}
        onclick={doRedo}><span aria-hidden="true">↷</span></button
      >
      <button type="button" class="button primary" disabled={!dirty || saving} onclick={save} title={t('editor.saveShortcut')}>
        {t('editor.save')}
      </button>
    </div>
  </header>

  {#if revision}
    <RevisionBar
      {revision}
      onopen={() => void openOriginal()}
      onchanges={() => (revisionDialog = 'account')}
      oncompare={() => (revisionDialog = 'compare')}
    />
  {/if}

  {#if conflict}
    <div class="banner error editor-banner" role="alert">
      <strong>{t('editor.conflictTitle')}</strong>
      <p>{conflict === 'missing' ? t('editor.conflictMissing') : t('editor.conflictChanged')}</p>
      <button type="button" class="button small-button primary" disabled={saving || recorder.busy} onclick={saveCopy}>{t('editor.saveCopy')}</button>
      <button type="button" class="button small-button" onclick={() => (conflict = null)}>{t('editor.dismiss')}</button>
    </div>
  {:else if disk}
    <div class="banner editor-banner" role="status" data-disk={disk}>
      <strong>{disk === 'missing' ? t('editor.disk.missingTitle') : t('editor.disk.changedTitle')}</strong>
      <p>{disk === 'missing' ? t('editor.disk.missing') : dirty ? t('editor.disk.changedDirty') : t('editor.disk.changedClean')}</p>
      {#if disk === 'changed' && !dirty}
        <button type="button" class="button small-button primary" disabled={recorder.busy} onclick={reload}>{t('editor.disk.reload')}</button>
      {:else}
        <button type="button" class="button small-button primary" disabled={saving || recorder.busy} onclick={saveCopy}>{t('editor.saveCopy')}</button>
      {/if}
      <button type="button" class="button small-button" onclick={() => (disk = null)}>{t('editor.dismiss')}</button>
    </div>
  {/if}
  {#if partialNote && doc?.partialPage && !partialDismissed}
    <div class="banner notice editor-banner" role="status" data-slot="partial-page">
      <strong>{t('editor.partialPage.title')}</strong>
      <p>{t('editor.partialPage.text')}</p>
      <p>
        {t(partialReadable ? 'editor.partialPage.readable' : 'editor.partialPage.later', {
          tab: t('side.tabs.page'),
          button: t('editor.original.button'),
        })}
      </p>
      <button type="button" class="button small-button" onclick={() => (partialDismissed = true)}>{t('editor.dismiss')}</button>
    </div>
  {/if}
  {#if saveError}
    <div class="banner error editor-banner" role="alert">
      <p>{t('editor.saveError', { message: saveError })}</p>
      <button type="button" class="button small-button" onclick={() => (saveError = null)}>{t('editor.dismiss')}</button>
    </div>
  {/if}
  {#if notice}
    <p class="banner editor-banner editor-notice" class:error={noticeError} role={noticeError ? 'alert' : 'status'}>{notice}</p>
  {/if}
  {#if titleError}
    <div class="banner error editor-banner" role="alert">
      <p>{t('editor.retitleError', { message: titleError })}</p>
      <button type="button" class="button small-button" onclick={() => (titleError = null)}>{t('editor.dismiss')}</button>
    </div>
  {/if}

  {#if loadError}
    <p class="banner error" role="alert">{t('editor.loadError', { message: loadError })}</p>
  {:else if !doc || !ink}
    <p class="loading">{t('editor.loading')}</p>
  {:else}
    <Toolbar
      bind:this={toolbar}
      {tools}
      {customColors}
      {hasSelection}
      onmode={chooseMode}
      ontool={setTool}
      oncolor={setColor}
      oncustomcolor={addCustomColor}
      onwidth={setWidth}
      oneraser={setEraser}
      ontext={setTextStyle}
      {charactersShown}
      oncharacters={toggleCharacters}
      textTargets={textTargets.length}
      onequationsize={setEquationSize}
      {equationTargets}
      onapplyall={applyAll}
      splitting={split !== null}
      locked={split !== null || replaying}
      {replaying}
      replayDisabled={split !== null || recorder.busy}
      {copying}
      resumeDisabled={resumeHint !== null || recorder.busy || videoRunning}
      {resumeHint}
      onresume={onresume ? resumeLive : undefined}
      onsplit={toggleSplit}
      oncopy={() => unlessWriting(copyImage)}
      onexport={() => unlessWriting(openExport)}
      onprint={() => unlessWriting(openPrint)}
      onreplay={toggleReplay}
      onvideo={() => unlessWriting(openVideo)}
      onstraighten={straighten}
      {shapes}
      snapAvailable={snap.grid !== null}
      shapesOpen={shapesPanel}
      shapesSelected={straightenPreview?.selected ?? doc.selection.length}
      shapesFound={straightenPreview?.groups.length ?? 0}
      onshapesopen={openShapes}
      onshapes={setShapes}
      onshapesdefaults={() => setShapes({ ...DEFAULT_SHAPE_SETTINGS })}
    />
    {#if replaying}
      <ReplayBar
        {player}
        {narration}
        audioUrl={narrationUrl}
        loading={narrationLoading}
        locked={recorder.busy}
        error={narrationError}
        onnarration={playAlong}
      />
    {/if}
    <div class="editor-main">
      <Canvas
        bind:this={canvas}
        doc={replayDoc ?? doc}
        tools={replaying ? replayTools : tools}
        {ink}
        spacePan={spaceDown}
        readonly={replaying}
        onchange={change}
        onselect={reselect}
        oncropped={() => setMode('select')}
        onblocked={hiddenLayerNotice}
        straighten={straightenPreview}
        snapGrid={snap.grid}
        split={split ? { preview, tracing: split.mode === 'zone' && !split.busy, zone: split.mode === 'zone' ? split.zone : null } : null}
        onzone={(polygon) => {
          if (split && split.mode === 'zone') {
            split.zone = polygon;
            split.error = null;
          }
        }}
        strokeClock={writingClock}
        narration={strokeNarration}
        {editing}
        ontext={startText}
        ontextinput={typeText}
        ontextblur={endText}
        onequation={startEquation}
        equationAnchor={equationEdit && !replaying ? equationEdit.at : null}
        {equationPanel}
        bookmarkEditing={bookmarkEdit ? { index: bookmarkEdit.index, session: bookmarkEdit.session } : null}
        onbookmark={startBookmark}
        onbookmarkinput={typeBookmark}
        onbookmarkenter={endBookmark}
        onbookmarkblur={endBookmark}
        oncontext={(request) => (pageMenu = request)}
        oninprogress={(event) => {
          if (pageProjection.presentation) pageProjection.stroke(event);
        }}
        onvisible={(rect) => pageProjection.visible(rect)}
        projected={pageProjection.frame}
      />
      <aside class="editor-side" aria-label={t('side.label')}>
        <SidePanel where="editor" panel={side} {badges} above={(split || (hasSelection && !replaying)) ? aboveBlock : undefined}>
          {#snippet layers()}
            <LayersZone
              where="editor"
              layers={doc.note.layers}
              chosen={doc.activeLayer}
              disabled={locked}
              onchoose={(i) => reselect(setActiveLayer(doc!, i))}
              onvisible={(i, visible) => change(setLayerVisible(doc!, i, visible))}
              onrename={(i, name) => change(renameLayer(doc!, i, name))}
              onmove={(from, to) => change(moveLayer(doc!, from, to))}
              onmerge={(i) => change(mergeDown(doc!, i))}
              onadd={() => change(addLayer(doc!, t('editor.layers.defaultName', { n: doc!.note.layers.length + 1 })))}
            />
          {/snippet}
          {#snippet page()}
            <PagePanel
              background={doc.note.background}
              page={doc.note.page}
              cropping={tools.mode === 'crop'}
              disabled={locked}
              onbackground={(b) => change(setBackground(doc!, b))}
              onorientation={(orientation, scaleInk) => changeFormat(setOrientation(doc!, orientation, scaleInk))}
              onresize={(size, scaleInk) => changeFormat(resizePage(doc!, size, scaleInk))}
              onrotate={(direction) => change(rotate(doc!, direction))}
              onautocrop={() => change(autoCrop(doc!))}
              onmanualcrop={() => setMode(tools.mode === 'crop' ? 'select' : 'crop')}
            />
            {#key currentPath}
              <OriginalPanel {original} error={originalError} disabled={locked} onrevert={revertOriginal} />
            {/key}
          {/snippet}
          {#snippet background()}
            <BackgroundImageSection
              bind:this={backgroundSection}
              page={doc.note.page}
              image={doc.note.backgroundImage}
              pixels={doc.backgroundPixels}
              disabled={locked}
              claim={claimImage}
              onset={(image, pixels, orientation) => setImage(image, pixels, orientation)}
              onturn={(direction) => change(rotateBackgroundImage(doc!, direction))}
              onfit={(fit) => change(setImageFit(doc!, fit))}
              onopacity={(opacity) => change(setImageOpacity(doc!, opacity))}
              onremove={() => change(removeBackgroundImage(doc!))}
            />
          {/snippet}
          {#snippet sound()}
            <EditorSound
              {replaying}
              {narration}
              staged={stagedNarration && !savingSound ? stagedNarration.durationMs : null}
              {recorder}
              bind:open={recordOpen}
              bind:confirmDelete
              device={microphone}
              ondevice={chooseMicrophone}
              onstart={() => void (replaying ? startRecording() : startWriting())}
              onstop={() => void (replaying ? stopRecording(true) : stopWriting(true))}
              oncancel={() => void (replaying ? stopRecording(false) : stopWriting(false))}
              onretry={() => void retryRecording()}
              ondelete={deleteNarration}
              onreplay={enterReplay}
              replayDisabled={split !== null || recorder.busy}
              {recordInfo}
              unsavedWarning={dirty}
              replayPlaying={player.playing}
            />
          {/snippet}
          {#snippet projection()}
            <EditorProjectionTab projection={pageProjection} />
          {/snippet}
          {#snippet characters()}
            {@const style = textSettings(tools)}
            <CharactersTab
              font={style.font}
              bold={style.bold}
              textTool={tools.mode === 'text'}
              ontexttool={() => setMode('text')}
              disabled={locked}
            />
          {/snippet}
          {#snippet help()}
            <ShortcutsHelp where="editor" shortcuts={EDITOR_SHORTCUTS} />
          {/snippet}
        </SidePanel>
      </aside>
    </div>
    {#snippet equationPanel(place: { left: number; top: number; width: number; maxHeight: number }, ground: InkGround)}
      {#if equationEdit}
        {@const under = zoneAt(ground, equationPoint)}
        {#key equationEdit.session}
          <EquationPanel
            bind:this={equationView}
            latex={equationEdit.latex}
            editing={equationEdit.id !== null}
            color={inkColor(ground, null, equationColor, equationPoint)}
            paper="rgb({under.rgb.join(', ')})"
            darkPaper={under.dark}
            left={place.left}
            top={place.top}
            width={place.width}
            maxHeight={place.maxHeight}
            onplace={placeEquation}
            oncancel={cancelEquation}
          />
        {/key}
      {/if}
    {/snippet}
    {#snippet aboveBlock()}
      {#if split}
        <SplitPanel
          mode={split.mode}
          {range}
          at={split.at}
          hasZone={split.zone !== null}
          {preview}
          bind:title={split.title}
          dirty={dirty}
          narrated={strokeNarration !== null}
          soundWaits={stagedNarration !== null}
          cutSound={split.cutSound}
          overlapMs={split.overlapMs}
          sounds={splitSounds}
          busy={split.busy}
          error={split.error}
          onmode={setSplitMode}
          onat={(value) => {
            if (split) split.at = value;
          }}
          oncutsound={(cut) => {
            if (split) split.cutSound = cut;
          }}
          onoverlap={(ms) => {
            if (split) split.overlapMs = ms;
          }}
          onedittitle={() => {
            if (split) split.titleEdited = true;
          }}
          onclearzone={() => {
            if (split) split.zone = null;
          }}
          onconfirm={confirmSplit}
          oncancel={cancelSplit}
        />
      {/if}
      {#if hasSelection && !replaying}
        <section class="pane-block" aria-labelledby="editor-selection-heading" data-section="selection">
          <h3 class="pane-title" id="editor-selection-heading">{t('editor.selection.label')}</h3>
          <div class="selection-head">
            <p class="pane-help">
              {#if doc && objectSelection(doc).length > 0}
                {t('editor.selection.countMixed', { strokes: doc.selection.length, texts: objectSelection(doc).length })}
              {:else}
                {t('editor.selection.count', { count: doc?.selection.length ?? 0 })}
              {/if}
            </p>
            <button
              type="button"
              class="button ghost selection-clear"
              data-action="clear-selection"
              aria-label={t('editor.selection.clear')}
              title={t('editor.selection.clear')}
              onclick={() => reselect(clearSelection(doc!))}><span aria-hidden="true">✕</span></button
            >
          </div>
          <div class="pane-actions">
            <button type="button" class="button small-button" data-action="copy-selection" onclick={() => void copyToClipboard(false)}>
              {t('editor.selection.copy')}
            </button>
            <button type="button" class="button small-button" data-action="cut-selection" onclick={() => void copyToClipboard(true)}>
              {t('editor.selection.cut')}
            </button>
            <button type="button" class="button small-button" data-action="paste-selection" onclick={() => void pasteFromClipboard()}>
              {t('editor.selection.paste')}
            </button>
            <button type="button" class="button small-button" data-action="duplicate-selection" onclick={duplicate}>
              {t('editor.selection.duplicate')}
            </button>
            <button
              type="button"
              class="button small-button"
              data-action="straighten-selection"
              title={t('editor.straighten.hint')}
              onclick={straighten}
            >
              {t('editor.straighten.button')}
            </button>
            <button type="button" class="button small-button danger" data-action="delete-selection" onclick={() => change(deleteSelection(doc!))}>
              {t('editor.selection.delete')}
            </button>
          </div>
        </section>
      {/if}
    {/snippet}
  {/if}

  {#if pageMenu && doc}
    <ContextMenu label={t('contextMenu.page.label')} items={pageMenuItems(pageMenu)} at={pageMenu.at} onclose={() => (pageMenu = null)} />
  {/if}

  {#if exporting}
    <ExportDialog
      sources={exporting}
      subject={t('export.subjectNote', { title: title.trim() || t('editor.untitled') })}
      onclose={() => (exporting = null)}
    />
  {/if}

  {#if printing}
    <PrintDialog
      sources={printing}
      subject={t('export.subjectNote', { title: title.trim() || t('editor.untitled') })}
      onclose={() => (printing = null)}
    />
  {/if}

  {#if video}
    <VideoExportDialog
      source={video}
      subject={title.trim() || t('editor.untitled')}
      onclose={closeVideo}
      onrunning={(running) => (videoRunning = running)}
    />
  {/if}

  {#if equationAsk}
    <Modal title={t('editor.equation.ask.title')} onclose={answerEquationKeep} role="alertdialog">
      <p data-slot="equation-ask-message">
        {equationAsk.changed ? t('editor.equation.ask.messageEdit') : t('editor.equation.ask.message')}
      </p>
      {#if equationAsk.place && !equationAsk.valid}
        <p class="muted" data-slot="equation-ask-invalid">{t('editor.equation.ask.invalid')}</p>
      {/if}
      <div class="actions">
        {#if equationAsk.place}
          <button
            type="button"
            class="button primary"
            data-action="equation-ask-place"
            data-autofocus={equationAsk.valid ? '' : undefined}
            disabled={!equationAsk.valid}
            onclick={answerEquationPlace}
          >
            {equationAsk.changed ? t('editor.equation.ask.update') : t('editor.equation.ask.place')}
          </button>
        {/if}
        <button type="button" class="button danger" data-action="equation-ask-drop" onclick={answerEquationDrop}>
          {t('editor.equation.ask.drop')}
        </button>
        <button
          type="button"
          class="button"
          data-action="equation-ask-keep"
          data-autofocus={equationAsk.valid ? undefined : ''}
          onclick={answerEquationKeep}
        >
          {t('editor.equation.ask.keep')}
        </button>
      </div>
    </Modal>
  {/if}

  {#if leaving}
    <Modal title={t('editor.leave.title')} onclose={stay} role="alertdialog">
      <p>{t('editor.leave.message')}</p>
      <div class="actions">
        <button type="button" class="button primary" data-autofocus onclick={saveAndLeave} disabled={saving || answered}>
          {resuming ? t('editor.leave.saveResume') : switching !== null ? t('editor.leave.saveSwitch') : closing ? t('editor.leave.saveClose') : t('editor.leave.save')}
        </button>
        <button type="button" class="button danger" onclick={discardAndLeave} disabled={answered}>
          {resuming ? t('editor.leave.discardResume') : switching !== null ? t('editor.leave.discardSwitch') : closing ? t('editor.leave.discardClose') : t('editor.leave.discard')}
        </button>
        <button type="button" class="button" onclick={stay} disabled={answered}>{t('editor.leave.cancel')}</button>
      </div>
    </Modal>
  {/if}

  {#if revision && revisionDialog === 'account'}
    <RevisionAccount {revision} onclose={() => (revisionDialog = null)} />
  {:else if revision && revisionDialog === 'compare' && revision.source}
    <RevisionCompare {revision} path={currentPath} {dirty} onclose={() => (revisionDialog = null)} />
  {/if}

  {#if offer}
    <RecoveryDialog
      {offer}
      busy={recovering}
      error={recoveryError}
      onrestore={restoreDraft}
      oncopy={restoreDraftAsCopy}
      ondiscard={discardDraft}
      onlater={back}
    />
  {/if}
</section>

<style>
  /* The selection block's count, with its « ✕ » beside it. */
  .selection-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }

  .selection-head p {
    margin: 0;
  }

  .selection-clear {
    padding: 0.1rem 0.45rem;
  }
</style>
