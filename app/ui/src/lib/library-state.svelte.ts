/**
 * State and actions of the library screen: the listing, the current view, search, order,
 * selection, and every operation on notes (each followed by a refresh). Components read it and
 * call its methods; the pure parts are in `library-logic.ts`.
 */
import { api, errorMessage, followHandwritingStatus, onLibraryChanged } from './api';
import { dragOutSupported } from './drag-out';
import type { HandwritingHit, IndexStatus } from './handwriting';
import { currentLocale, t, tn } from './i18n.svelte';
import { LibraryActivity } from './library-activity.svelte';
import { sameStamp, type BatchFailure, type TurnDirection } from './library-batch';
import { fileNameOf, placeBack, rememberOrders, withoutIds, type MovedNote, type OrderMemory } from './library-move';
import { TagColorState } from './tag-colors.svelte';
import type { NoteVersion } from './undone-versions';
import {
  arrangeByBinderOrder,
  binderChain,
  binderPathBelow,
  buildBinderTree,
  displayTitle,
  idsOf,
  isInBinder,
  listedTitles,
  mergeTags,
  moveByStep,
  moveToSpot,
  oldestFirst,
  orderIn,
  parseTags,
  queryWords,
  sameTag,
  sameView,
  sortChoices,
  visibleNotes,
  type DropSpot,
  type LibraryView,
  type MoveStep,
  type OrderChange,
  type SortOrder,
  summaryRows,
  type SummaryChoices,
  type SummaryRow,
} from './library-logic';
import type { ExportSource, FileStamp, LibraryListing, MergeLayout, NoteSummary, TrashEntry } from './note';

/** Rearrangements one can undo one after the other, at most. */
const MAX_ORDER_STEPS = 50;

/** One rearrangement of a binder's free order, as the undo needs it (`LibraryState.undoOrder`). */
interface OrderStep {
  /** Number of its notice, which `activity.forget` takes away. */
  id: number;
  binder: string;
  /** The order before the move, and the order the move wrote (what the file must hold for the undo to be done). */
  before: string[];
  after: string[];
  /** The notes that moved: their paths (a held key extends the step of the same cards) and their titles. */
  paths: string[];
  titles: string[];
}

/** A move of notes to a binder, as the undo needs it (`LibraryState.undoMove`). */
interface BinderMove {
  /** The notes that changed binder, each with where it came from and where it went. */
  moved: MovedNote[];
  /** The binder they went to (`''` is the root). */
  target: string;
  /** The free orders of the binders they came from, as they were. */
  memory: Map<string, OrderMemory>;
}

/** A note a drop gave something to: its file before the drop, and what the drop wrote. */
interface GivenNote {
  id: string;
  /** No other file had its id when it was given. */
  alone: boolean;
  title: string;
  before: NoteVersion;
  wrote: NoteVersion;
}

/** Thumbnails kept: at least this many, and enough for the whole library (up to the maximum). */
const THUMBNAIL_CACHE_MIN = 400;
const THUMBNAIL_CACHE_MAX = 2000;
/** The cached pictures are data URLs: past this many characters (about as many bytes) the oldest go. */
const THUMBNAIL_CACHE_CHARS = 64_000_000;

/** Pause after a keystroke before the handwriting is searched; tests set it to 0. */
export const handwritingSearch = { delayMs: 120 };

const NO_HITS: ReadonlyMap<string, HandwritingHit> = new Map();

/** Whether two queries have the same words (case, accents and spaces aside). */
function sameWords(a: string, b: string): boolean {
  return queryWords(a).join(' ') === queryWords(b).join(' ');
}

export class LibraryState {
  listing = $state<LibraryListing | null>(null);
  trash = $state<TrashEntry[]>([]);
  /** The trash entry's menu asked « Vider la corbeille… »: the trash view, once shown, asks for the confirmation (and clears this). */
  emptyTrashAsked = $state(false);
  /** Message of the last failed operation, shown in a banner. */
  error = $state<string | null>(null);
  #view = $state<LibraryView>({ kind: 'all' });
  /**
   * The tags the notes shown must all carry, on top of the view (user request 2026-11-15): « Classe » with « physique »
   * and « 3e B » shows the notes of Classe that carry both. They stay when another binder is shown.
   */
  tagFilter = $state<string[]>([]);
  #query = $state('');
  #order = $state<SortOrder>('date-desc');
  /**
   * The rearrangements of the free order made in the binder shown, newest last: what Ctrl+Z puts back one by one. Dropped
   * with the view of the binder or the sort: what Ctrl+Z undoes is what is in front of the user.
   */
  #orderSteps: OrderStep[] = [];
  /** Paths of the selected notes. */
  selected = $state<string[]>([]);
  /** True while cards are being dragged (sidebar drop targets light up). */
  dragging = $state(false);
  /** Notes can be dragged out of the app to other programs (drag-out.ts); Rust decides. */
  dragOutSupported = $state(false);
  /** Confirmation of the last operation that created a note, shown in a banner. */
  notice = $state<string | null>(null);
  /**
   * The export, print or assemble dialog, with the notes it was opened for (displayed order). With `binder`, it is
   * « Exporter le classeur en PDF » or « Imprimer le classeur » of that binder (`''` never): the notes are the binder's,
   * in its order, and the dialog offers its sub-binders as an option (`binderNotes`).
   */
  dialog = $state<{ kind: 'export' | 'print' | 'assemble'; notes: NoteSummary[]; binder?: string } | null>(null);
  /** « Changer la date… » is open on this note. */
  dateNote = $state<NoteSummary | null>(null);
  /** « Déplacer vers… » is open on these notes (paths). */
  moveDialog = $state<string[] | null>(null);
  /** « Étiquettes… » is open on these notes (paths). */
  tagDialog = $state<string[] | null>(null);
  /** The summary of this binder is open (`''` never: only a binder has one). */
  summaryBinder = $state<string | null>(null);
  /** The place between two cards a drag would drop at, and the one a screen reader was last told about. */
  insertion = $state<DropSpot | null>(null);
  /** What a screen reader is told after a card moved (an `aria-live` region of the grid). */
  announcement = $state('');
  /** Operations on several notes: progress, failures, « Annuler » (`library-activity.svelte.ts`). */
  readonly activity = new LibraryActivity(
    () => this.refresh(),
    (write) => this.inOrder(write, false),
  );
  /** Colours of the tags (`_ardoise/tags.json`), loaded by the sidebar (`tag-colors.svelte.ts`). */
  readonly tagColors = new TagColorState((message) => (this.error = message));

  /** What is shown: all notes, a binder, a tag, the trash. Leaving the binder drops the rearrangements it could undo. */
  get view(): LibraryView {
    return this.#view;
  }

  set view(next: LibraryView) {
    const here = this.#view;
    if (!(here.kind === 'binder' && next.kind === 'binder' && here.binder === next.binder)) this.#forgetOrderSteps();
    this.#view = next;
  }

  /** The order the user chose; what is shown is `effectiveOrder` (the free order of a binder only applies to one). */
  get order(): SortOrder {
    return this.#order;
  }

  set order(next: SortOrder) {
    if (next !== this.#order) this.#forgetOrderSteps();
    this.#order = next;
  }

  /** The writes of the order of a binder under way, and the last of them (`applyOrder`). */
  #orderWrites = 0;
  #orderChain: Promise<void> = Promise.resolve();
  /** Changes at each move and each write of an order: a listing read before the change is older than what the grid shows. */
  #orderEpoch = 0;

  /** Paths being dragged; kept here because a drag event's data is not readable until the drop. */
  private dragPaths: string[] = [];
  private anchor: string | null = null;
  private sequence = 0;
  /** The newest refresh asked, and the number of the one whose listing is shown. */
  #newest: Promise<void> = Promise.resolve();
  #shown = 0;
  /** Counts the writes made in their turn (`inOrder`), and those the listing shown was read after. */
  #written = 0;
  #read = 0;
  /** The notes on their way to the trash. */
  #trashing = new Set<string>();
  /** The message `refresh` put in `error` when the listing could not be read: only that one goes when it is read again. */
  #refreshError: string | null = null;
  private thumbnails = new Map<string, Promise<string | null>>();
  /** Length of each cached picture once known, and their total. */
  private thumbnailChars = new Map<string, number>();
  private thumbnailTotal = 0;

  // Handwriting search (milestone M7): the desktop app says which query words the handwriting
  // of each note has; the search of titles, tags and binders combines them (`matchesSearch`).
  /** The background indexing of the handwriting; null until known. */
  handwriting = $state<IndexStatus | null>(null);
  #hitsFound = $state.raw<ReadonlyMap<string, HandwritingHit>>(NO_HITS);
  #hitsQuery = $state('');
  #searchTimer: ReturnType<typeof setTimeout> | null = null;
  #searchSequence = 0;
  /** What the handwriting search found for the current query, by path (none while it runs). */
  readonly hits = $derived(sameWords(this.#hitsQuery, this.#query) ? this.#hitsFound : NO_HITS);

  readonly notes = $derived(this.listing?.notes ?? []);
  readonly tree = $derived(buildBinderTree(this.listing?.binders ?? [], this.notes));
  /** The order shown: the user's, except that the free order of a binder falls back to the date outside a binder. */
  readonly effectiveOrder = $derived(orderIn(this.order, this.view));
  /** The orders the sort menu offers in this view. */
  readonly sortChoices = $derived(sortChoices(this.view));
  readonly visible = $derived(
    visibleNotes(
      this.notes,
      this.view,
      this.#query,
      this.order,
      currentLocale(),
      this.hits,
      { tree: this.tree, orders: this.listing?.orders ?? {} },
      this.tagFilter,
    ),
  );
  /**
   * Cards can be moved among each other: the free order of a binder is shown and nothing narrows the notes (a search
   * would hide cards whose places matter).
   */
  readonly canReorder = $derived(
    this.effectiveOrder === 'binder' && this.view.kind === 'binder' && this.#query.trim() === '' && this.tagFilter.length === 0,
  );
  /** `selected` as a set: every card asks whether it is selected. */
  readonly #selectedSet = $derived(new Set(this.selected));
  readonly selectedNotes = $derived(this.notes.filter((n) => this.#selectedSet.has(n.path)));
  /** The selected notes as the grid shows them; those the search hides come last. */
  readonly selectedDisplayed = $derived.by(() => {
    const shown = this.visible.filter((n) => this.#selectedSet.has(n.path));
    const shownPaths = new Set(shown.map((n) => n.path));
    const rest = this.selectedNotes.filter((n) => !shownPaths.has(n.path));
    return [...shown, ...rest];
  });
  readonly #selectedPaths = $derived(this.selectedDisplayed.map((n) => n.path));

  // --- Loading -------------------------------------------------------------------------------

  /** The search text; changing it searches the handwriting too, after a short pause. */
  get query(): string {
    return this.#query;
  }

  set query(value: string) {
    this.#query = value;
    this.searchHandwritingSoon();
  }

  /** Loads the library and starts following changes on disk. Returns the function that stops it. */
  start(): () => void {
    let stopped = false;
    let unlisten: (() => void) | null = null;
    void this.refresh();
    void dragOutSupported().then((supported) => (this.dragOutSupported = supported));
    void onLibraryChanged(() => void this.refresh()).then((stop) => {
      if (stopped) stop();
      else unlisten = stop;
    });
    // More notes become searchable as the indexing goes on.
    const unfollow = followHandwritingStatus((status) => {
      this.handwriting = status;
      if (queryWords(this.#query).length > 0) this.searchHandwritingSoon(false);
    });
    return () => {
      stopped = true;
      unlisten?.();
      unfollow();
      if (this.#searchTimer) clearTimeout(this.#searchTimer);
    };
  }

  /**
   * Asks the desktop app, after a short pause, what the handwriting has of the query. A typed
   * query restarts the pause; a change of the library or of the indexing (`restart` false) keeps
   * a search already planned, so that frequent changes cannot put it off for ever.
   */
  private searchHandwritingSoon(restart = true): void {
    if (this.#searchTimer && !restart) return;
    if (this.#searchTimer) clearTimeout(this.#searchTimer);
    this.#searchTimer = null;
    const query = this.#query;
    if (queryWords(query).length === 0) {
      this.#searchSequence += 1;
      this.#hitsFound = NO_HITS;
      this.#hitsQuery = '';
      return;
    }
    this.#searchTimer = setTimeout(() => {
      this.#searchTimer = null;
      void this.searchHandwriting(this.#query);
    }, handwritingSearch.delayMs);
  }

  private async searchHandwriting(query: string): Promise<void> {
    const mine = ++this.#searchSequence;
    try {
      const hits = await api.handwritingSearch(query);
      if (mine !== this.#searchSequence) return;
      this.#hitsFound = new Map(hits.map((hit) => [hit.path, hit]));
      this.#hitsQuery = query;
    } catch {
      // No recognition: the search keeps to titles, tags and binders (the notice says why).
    }
  }

  /**
   * Reads the library again. Once this is over, the listing shown was read after the call, whatever other refreshes ran at
   * the same time: an older reading never replaces a newer one, and one that failed waits for the newest.
   */
  refresh(): Promise<void> {
    const reading = this.#readListing(++this.sequence);
    this.#newest = reading;
    return reading;
  }

  async #readListing(mine: number): Promise<void> {
    const epoch = this.#orderEpoch;
    const written = this.#written;
    try {
      const [listing, trash] = await Promise.all([api.libraryList(), api.trashList()]);
      if (mine < this.#shown) return;
      this.#shown = mine;
      this.#read = written;
      // A move made while the listing was being read: the orders it holds are older than the grid's, which wins.
      this.listing = epoch === this.#orderEpoch || !this.listing ? listing : { ...listing, orders: this.listing.orders };
      this.trash = trash;
      // The list is back: its loading error is over (the errors of actions are the user's to dismiss).
      if (this.#refreshError !== null && this.error === this.#refreshError) this.error = null;
      this.#refreshError = null;
      const known = new Set(listing.notes.map((n) => n.path));
      if (this.selected.some((path) => !known.has(path))) {
        this.selected = this.selected.filter((path) => known.has(path));
      }
      const view = this.view;
      if (view.kind === 'binder' && !this.hasBinder(view.binder)) this.view = { kind: 'all' };
      // A tag no note carries any more leaves the filter.
      const kept = this.tagFilter.filter((tag) => listing.tags.some((t) => sameTag(t.tag, tag)));
      if (kept.length !== this.tagFilter.length) this.tagFilter = kept;
      // Notes may have moved or changed: their handwriting hits too.
      if (queryWords(this.#query).length > 0) this.searchHandwritingSoon(false);
    } catch (error) {
      if (mine !== this.sequence) return this.#newest;
      this.error = errorMessage(error);
      this.#refreshError = this.error;
    }
  }

  private hasBinder(binder: string): boolean {
    return binder === '' || (this.listing?.binders ?? []).some((b) => b === binder);
  }

  /** Runs an operation, shows its error, and refreshes whatever happened. */
  private async run<T>(action: () => Promise<T>): Promise<T | undefined> {
    this.error = null;
    try {
      return await action();
    } catch (error) {
      this.error = errorMessage(error);
      return undefined;
    } finally {
      await this.refresh();
    }
  }

  #writes: Promise<unknown> = Promise.resolve();

  /**
   * Runs `job`, which writes notes, once the writes asked before it are over and the listing was read again: a note then
   * carries the path and the stamp its file has now (two quick writes on one note, with the stamp of before the first, would
   * be refused as « modified meanwhile »; a note moved while its tags wait would be gone). `job` never asks for a turn itself.
   * With `read` false (one note of a long operation, which finds its note by itself), the listing is left for the next job
   * to read.
   */
  private inOrder<T>(job: () => Promise<T>, read = true): Promise<T> {
    const next = this.#writes.then(async () => {
      if (read && this.#read !== this.#written) await this.refresh();
      try {
        return await job();
      } finally {
        this.#written += 1;
        if (read) await this.refresh();
      }
    });
    this.#writes = next.catch(() => undefined);
    return next;
  }

  /**
   * `run`, in its turn among the writes of notes (`inOrder`). The error on display goes when the action is asked, never when
   * its turn comes: it is then that of an action asked before, which nobody has read.
   */
  private runInOrder<T>(action: () => Promise<T>): Promise<T | undefined> {
    this.error = null;
    return this.inOrder(async () => {
      try {
        return await action();
      } catch (error) {
        this.error = errorMessage(error);
        return undefined;
      }
    });
  }

  /** `note` is listed, and no other file carries its id: a copy made by the sync carries the id of its original. */
  #isAlone(note: { id: string; path: string }): boolean {
    const same = this.notes.filter((one) => one.id === note.id);
    return same.length === 1 && same[0].path === note.path;
  }

  /**
   * To be called when an action is asked on `note`: returns what gives, when its turn comes, the note as the library holds
   * it then. At its path, else (moved or renamed since) under its id, if it alone had it when the action was asked: what is
   * asked on a copy that goes meanwhile is never done to its original. `note` itself when it is not found.
   */
  #follow(note: NoteSummary): () => NoteSummary {
    const alone = this.#isAlone(note);
    return () => {
      const same = this.notes.filter((now) => now.id === note.id);
      return same.find((now) => now.path === note.path) ?? (alone && same.length === 1 ? same[0] : note);
    };
  }

  /** Where each of `notes`, asked for by its path now, is when its turn comes. */
  #following(notes: NoteSummary[]): (path: string) => string {
    const asked = new Map(notes.map((note) => [note.path, this.#follow(note)]));
    return (path) => asked.get(path)?.().path ?? path;
  }

  /**
   * Applies `action` to each note (as the library holds it when its turn comes), keeps going after a failure and reports
   * the first one. Returns the notes it was done for, as they were, each with what `action` returned.
   */
  private each<R>(notes: NoteSummary[], action: (note: NoteSummary) => Promise<R>): Promise<{ note: NoteSummary; result: R }[]> {
    const asked = notes.map((note) => this.#follow(note));
    this.error = null;
    return this.inOrder(async () => {
      let first: string | null = null;
      const done: { note: NoteSummary; result: R }[] = [];
      for (const current of asked) {
        const note = current();
        try {
          done.push({ note, result: await action(note) });
        } catch (error) {
          first ??= errorMessage(error);
        }
      }
      if (first) this.error = first;
      return done;
    });
  }

  dismissError(): void {
    this.error = null;
  }

  dismissNotice(): void {
    this.notice = null;
  }

  /** Opens the export, print or assemble dialog over `notes` (the card menu's), else over the notes selected now. */
  openDialog(kind: 'export' | 'print' | 'assemble', notes: NoteSummary[] = this.selectedDisplayed): void {
    this.dialog = { kind, notes: [...notes] };
  }

  /** Opens « Déplacer vers… » over these notes. */
  openMove(paths: string[]): void {
    this.moveDialog = [...paths];
  }

  closeMove(): void {
    this.moveDialog = null;
  }

  /** Opens « Étiquettes… » over these notes. */
  openTags(paths: string[]): void {
    this.tagDialog = [...paths];
  }

  closeTags(): void {
    this.tagDialog = null;
  }

  /** Opens « Exporter le classeur en PDF » or « Imprimer le classeur » over `binder`. */
  openBinderDialog(kind: 'export' | 'print', binder: string): void {
    this.dialog = { kind, notes: this.binderNotes(binder, false), binder };
  }

  /** Whether `binder` has a sub-binder (the dialogs offer to include them only then). */
  hasSubBinders(binder: string): boolean {
    return binderChain(this.tree, binder).length > 1;
  }

  /**
   * What exporting or printing `binder` takes: its notes (`binderNotes`) as sources, each with the bookmark it gets in a
   * PDF. `withDates` names an untitled note by its date, else « Note sans titre » (`listedTitles`).
   */
  binderSources(binder: string, includeSub: boolean, withDates: boolean): ExportSource[] {
    const notes = this.binderNotes(binder, includeSub);
    const titles = listedTitles(notes, currentLocale(), withDates, t('editor.untitled'));
    return notes.map((note) => ({
      path: note.path,
      outline: { path: binderPathBelow(binder, note.binder), title: titles.get(note.path) ?? '' },
    }));
  }

  /**
   * The summary of `binder` (SPEC §4.3) for `choices` (« Dans le sommaire »): sub-binder headings, note lines and bookmarks in
   * the binder's order (`binderNotes`; the sub-binders only when `includeSub`), as `summaryRows` lays them out. A note line
   * is named by its title, or by its date when `choices.notes` says so and it has no title (« Note sans titre » otherwise).
   */
  binderSummaryRows(binder: string, includeSub: boolean, choices: SummaryChoices): SummaryRow[] {
    const notes = this.binderNotes(binder, includeSub);
    const titles = listedTitles(notes, currentLocale(), choices.notes === 'titleOrDate', t('editor.untitled'));
    return summaryRows(notes, binder, choices, titles);
  }

  /** Whether a note of `binder` (and below it when `includeSub`) has a bookmark: what decides the first summary's defaults. */
  binderHasBookmarks(binder: string, includeSub: boolean): boolean {
    return this.binderNotes(binder, includeSub).some((note) => (note.bookmarks?.length ?? 0) > 0);
  }

  /**
   * The notes of `binder` in its free order, with those of its sub-binders after them (each in its own order, the
   * sub-binders as the sidebar shows them) when `includeSub`: what exporting or printing a binder takes, whatever sort
   * is on screen.
   */
  binderNotes(binder: string, includeSub: boolean): NoteSummary[] {
    const chain = includeSub ? binderChain(this.tree, binder) : [binder];
    const shown = this.notes.filter((n) => chain.includes(n.binder));
    return arrangeByBinderOrder(shown, binder, { tree: this.tree, orders: this.listing?.orders ?? {} }, currentLocale());
  }

  closeDialog(): void {
    this.dialog = null;
  }

  /**
   * Assembles notes (oldest first) into a new note, which becomes the selection. The error, if
   * any, goes back to the caller (the dialog shows it).
   */
  async assemble(notes: NoteSummary[], layout: MergeLayout, title: string): Promise<NoteSummary> {
    this.notice = null;
    const created = await api.mergeNotes(
      oldestFirst(notes).map((n) => n.path),
      layout,
      title.trim(),
    );
    await this.refresh();
    this.selected = [created.path];
    this.anchor = created.path;
    this.notice = t('library.assemble.done', { title: displayTitle(created, currentLocale()) });
    return created;
  }

  // --- View ----------------------------------------------------------------------------------

  setView(view: LibraryView): void {
    if (sameView(view, this.view)) return;
    this.view = view;
    this.clearSelection();
  }

  /** True when `tag` is one of the tags the notes shown must carry. */
  hasTagFilter(tag: string): boolean {
    return this.tagFilter.some((t) => sameTag(t, tag));
  }

  /**
   * A click on a tag of the sidebar: it is added to the tags the notes shown must all carry, or removed when it was one.
   * The binder (or Favoris, Non classées…) shown stays; from the trash, the notes come back.
   */
  toggleTagFilter(tag: string): void {
    this.tagFilter = this.hasTagFilter(tag) ? this.tagFilter.filter((t) => !sameTag(t, tag)) : [...this.tagFilter, tag];
    if (this.view.kind === 'trash') this.view = { kind: 'all' };
    this.clearSelection();
  }

  /** « Afficher » of a tag, or a click on a card's tag: the tag joins the filter (nothing when it is in it already). */
  showTag(tag: string): void {
    if (this.view.kind === 'trash') this.view = { kind: 'all' };
    if (this.hasTagFilter(tag)) return;
    this.tagFilter = [...this.tagFilter, tag];
    this.clearSelection();
  }

  /** Removes every tag from the filter. */
  clearTagFilter(): void {
    if (this.tagFilter.length === 0) return;
    this.tagFilter = [];
    this.clearSelection();
  }

  /** The binder new notes go to: the one being viewed, else the root. */
  get currentBinder(): string {
    return this.view.kind === 'binder' ? this.view.binder : '';
  }

  // --- Selection -----------------------------------------------------------------------------

  isSelected(path: string): boolean {
    return this.#selectedSet.has(path);
  }

  /** True when a range selection can start from the last toggled note. */
  get hasAnchor(): boolean {
    return this.anchor !== null;
  }

  clearSelection(): void {
    this.selected = [];
    this.anchor = null;
  }

  toggle(path: string): void {
    this.selected = this.isSelected(path) ? this.selected.filter((p) => p !== path) : [...this.selected, path];
    this.anchor = path;
  }

  /**
   * Selects the notes from the last toggled one to `path`, in display order. With no such note (nothing was ticked
   * or Ctrl-clicked, or it is no longer shown), the range starts at the first note shown, as in the Explorer.
   */
  selectRange(path: string): void {
    const paths = this.visible.map((n) => n.path);
    const to = paths.indexOf(path);
    if (to < 0) {
      this.selected = [path];
      this.anchor = path;
      return;
    }
    let from = this.anchor ? paths.indexOf(this.anchor) : -1;
    if (from < 0) {
      from = 0;
      this.anchor = paths[0];
    }
    const range = paths.slice(Math.min(from, to), Math.max(from, to) + 1);
    this.selected = [...new Set([...this.selected, ...range])];
  }

  selectAll(): void {
    this.selected = this.visible.map((n) => n.path);
  }

  // --- Drag and drop -------------------------------------------------------------------------

  /** A drag starts on `path`: it carries the whole selection when the card is part of it. */
  beginDrag(path: string): string[] {
    this.dragPaths = this.isSelected(path) ? [...this.selected] : [path];
    this.dragging = true;
    return this.dragPaths;
  }

  /** The notes a drag out to another program carries from the card of `path`: the selection if it is part of it. */
  dragOutPaths(path: string): string[] {
    return this.isSelected(path) ? [...this.#selectedPaths] : [path];
  }

  /** How many notes a drag out from the card of `path` carries. */
  dragOutCount(path: string): number {
    return this.isSelected(path) ? this.#selectedPaths.length : 1;
  }

  endDrag(): void {
    this.dragPaths = [];
    this.dragging = false;
    this.insertion = null;
  }

  /**
   * A drag is over the left or right half of the card `path`: the mark shows where the dragged cards would land.
   * Returns whether they may land there (the free order is shown, and the cards of the dragged notes' binder are next
   * to the spot); the card then accepts the drop.
   */
  hoverSpot(path: string, side: 'before' | 'after'): boolean {
    const spot = this.canReorder && this.dragging ? { path, side } : null;
    if (!spot || !moveToSpot(this.visible, this.dragPaths, spot)) {
      this.insertion = null;
      return false;
    }
    if (this.insertion?.path !== path || this.insertion.side !== side) this.insertion = spot;
    return true;
  }

  /** The pointer left the card `path`: its mark goes (the next card sets its own). */
  leaveSpot(path: string): void {
    if (this.insertion?.path === path) this.insertion = null;
  }

  /** The dragged cards are dropped at the place the mark shows: they move there, in their binder's order. */
  async dropAtSpot(): Promise<void> {
    const spot = this.insertion;
    const paths = this.dragPaths;
    const change = spot ? moveToSpot(this.visible, paths, spot) : null;
    this.endDrag();
    if (change) this.applyOrder(change, paths, false);
  }

  /**
   * The keyboard's way to reorder: the card `path` (or the whole selection when it is part of it) goes one place
   * earlier or later among the notes of its binder, or to its start or end. Said aloud through `announcement`.
   * `repeat`: the key is held down, and the moves of a held key are one step of the undo. Returns whether anything moved.
   */
  async moveCards(path: string, step: MoveStep, repeat = false): Promise<boolean> {
    if (!this.canReorder) return false;
    const paths = this.isSelected(path) ? [...this.selected] : [path];
    const change = moveByStep(this.visible, paths, step);
    if (!change) {
      this.announcement = t(step === 'earlier' || step === 'start' ? 'library.order.atStart' : 'library.order.atEnd');
      return false;
    }
    this.applyOrder(change, paths, repeat);
    return true;
  }

  /**
   * Stores a new order of one binder: the grid follows at once (so the caller can put the focus back on the card without
   * waiting for the file), and the file is written behind it.
   */
  private applyOrder(change: OrderChange, paths: string[], repeat: boolean): void {
    this.error = null;
    const titles = paths.map((p) => this.titleOf(p));
    this.announcement =
      titles.length === 1
        ? t('library.order.moved', { title: titles[0], position: change.position, count: change.count })
        : t('library.order.movedMany', { count: titles.length, position: change.position, total: change.count });
    const before = idsOf(this.visible, change.binder);
    const step = this.#recordOrderStep({ binder: change.binder, before, after: change.ids, paths, titles }, this.announcement, repeat);
    if (this.listing) this.listing = { ...this.listing, orders: { ...this.listing.orders, [change.binder]: change.ids } };
    // One write after the other, in the order the moves were made: a key held down makes moves faster than the files
    // are written, and two writes at once could end with the older order. The listing is read again once the last
    // write is over (reading it between two would bring the older order back for a moment).
    this.#orderWrites += 1;
    this.#orderEpoch += 1;
    const write = this.#orderChain.then(async () => {
      try {
        await api.setBinderOrder(change.binder, change.ids);
      } catch (error) {
        this.error = errorMessage(error);
        this.announcement = '';
        // What was not written cannot be undone.
        this.#dropOrderStep(step);
      }
    });
    this.#orderChain = write;
    void write.then(async () => {
      this.#orderWrites -= 1;
      this.#orderEpoch += 1;
      if (this.#orderWrites === 0) await this.refresh();
    });
  }

  /**
   * Keeps the move for the undo and shows its notice with « Annuler » (replacing the one of the move before). A held key's
   * moves are one step: they take over the step of the same cards, if it is the newest thing there is to undo.
   */
  #recordOrderStep(move: Omit<OrderStep, 'id'>, message: string, repeat: boolean): OrderStep {
    const last = this.#orderSteps.at(-1);
    const held =
      repeat &&
      last !== undefined &&
      last.binder === move.binder &&
      last.id === this.activity.nextUndoId &&
      [...last.paths].sort().join(',') === [...move.paths].sort().join(',')
        ? last
        : null;
    const step: OrderStep = held ? { ...move, before: held.before, id: 0 } : { ...move, id: 0 };
    if (held) {
      this.#orderSteps.pop();
      this.activity.forget(held.id);
    }
    step.id = this.activity.show(message, () => this.undoOrder(step), { keep: true, group: 'order', silent: true });
    this.#orderSteps.push(step);
    while (this.#orderSteps.length > MAX_ORDER_STEPS) {
      const oldest = this.#orderSteps.shift();
      if (oldest) this.activity.forget(oldest.id);
    }
    return step;
  }

  #dropOrderStep(step: OrderStep): void {
    this.#orderSteps = this.#orderSteps.filter((other) => other !== step);
    this.activity.forget(step.id);
  }

  #forgetOrderSteps(): void {
    if (this.#orderSteps.length === 0) return;
    this.#orderSteps = [];
    this.activity.forget({ group: 'order' });
  }

  /**
   * Whether the order the library holds for the binder of `step` is the one the step wrote, as far as the notes that still
   * are there go: ids of notes gone since (a copy the undo of its duplication put in the trash) do not count, a note listed
   * that the step did not write (a copy still there, a note another computer put in) does.
   */
  #holdsOrderOf(step: OrderStep, held: string[]): boolean {
    const known = new Set(this.notes.filter((note) => note.binder === step.binder).map((note) => note.id));
    const mine = (ids: string[]) => ids.filter((id) => known.has(id));
    const [now, wrote] = [mine(held), mine(step.after)];
    return now.length === wrote.length && now.every((id, i) => id === wrote[i]);
  }

  /**
   * Ctrl+Z or « Annuler » after a rearrangement: the order before it is written again, through the queue of the writes
   * (after those of the moves, so that the file holds the order this step wrote), and only over the order the library
   * holds (`expected`, which the library checks again on the file it replaces): an order that changed meanwhile (another
   * computer, a sync, a newer version of Ardoise, a note copied) is never overwritten, the undo is refused with a sentence
   * and the older steps of the binder, which could not be applied either, are forgotten. Says what was undone; the older
   * step then undoes over the order just put back.
   */
  private undoOrder(step: OrderStep): Promise<void> {
    this.#orderSteps = this.#orderSteps.filter((other) => other !== step);
    this.#orderWrites += 1;
    this.#orderEpoch += 1;
    const run = this.#orderChain.then(async () => {
      try {
        const held = this.listing?.orders[step.binder] ?? [];
        if (!this.#holdsOrderOf(step, held)) throw { code: 'orderChanged', message: step.binder };
        await api.setBinderOrder(step.binder, step.before, held);
        if (this.listing) this.listing = { ...this.listing, orders: { ...this.listing.orders, [step.binder]: step.before } };
        // The file holds what the older step of the binder expects to find: the order put back.
        const older = this.#orderSteps.filter((other) => other.binder === step.binder).at(-1);
        if (older) older.after = step.before;
        this.activity.undone(tn('library.order.undone', step.titles.length, { title: step.titles[0] }));
      } catch (error) {
        for (const stale of this.#orderSteps.filter((other) => other.binder === step.binder)) this.#dropOrderStep(stale);
        const code = typeof error === 'object' && error !== null && 'code' in error ? error.code : null;
        this.activity.refused(
          code === 'orderChanged' ? t('library.order.undoRefused') : t('library.order.undoFailed', { message: errorMessage(error) }),
        );
      }
    });
    this.#orderChain = run;
    return run.then(async () => {
      this.#orderWrites -= 1;
      this.#orderEpoch += 1;
      if (this.#orderWrites === 0) await this.refresh();
    });
  }

  /** Moves the dragged notes into `binder` (`''` is the library root). */
  async dropOn(binder: string): Promise<void> {
    const paths = this.dragPaths.filter((p) => this.notes.find((n) => n.path === p)?.binder !== binder);
    this.endDrag();
    if (paths.length > 0) await this.moveNotes(paths, binder);
  }

  /**
   * The dragged notes are dropped on « Favoris »: they become favourites (those that are already stay so). The notice
   * offers « Annuler »: the undo takes the star off the notes this made favourites, and only them.
   */
  async dropOnFavorites(): Promise<void> {
    const notes = this.draggedNotes().filter((note) => !note.favorite);
    this.endDrag();
    if (notes.length === 0) return;
    const done = await this.each(notes, (note) => api.setNoteFavorite(note.path, true, note.stamp));
    const given = this.#given(done);
    if (given.length === 0) return;
    const message = tn('library.favoriteDrop.done', given.length, { title: given[0].title });
    this.activity.show(
      message,
      () => this.takeBack(given, 'library.favoriteDrop', {}, (note) => (note.favorite ? api.setNoteFavorite(note.path, false, note.stamp) : null)),
      { keep: true },
    );
  }

  /**
   * The dragged notes are dropped on a tag of the sidebar: they get that tag (it is never taken off this way). The notice
   * offers « Annuler »: the undo takes the tag off the notes that did not have it before, and only them.
   */
  async dropOnTag(tag: string): Promise<void> {
    const added = parseTags(tag);
    const notes = this.draggedNotes().filter((note) => added.some((one) => !note.tags.some((had) => sameTag(had, one))));
    this.endDrag();
    if (notes.length === 0 || added.length === 0) return;
    const done = await this.each(notes, (note) => api.setNoteTags(note.path, mergeTags(note.tags, added), note.stamp));
    const given = this.#given(done);
    if (given.length === 0) return;
    const message = tn('library.tagDrop.done', given.length, { title: given[0].title, tag: added[0] });
    const has = (note: NoteSummary) => note.tags.some((had) => added.some((one) => sameTag(had, one)));
    this.activity.show(
      message,
      () =>
        this.takeBack(given, 'library.tagDrop', { tag: added[0] }, (note) =>
          has(note) ? api.setNoteTags(note.path, note.tags.filter((had) => !added.some((one) => sameTag(had, one))), note.stamp) : null,
        ),
      { keep: true },
    );
  }

  #given(done: { note: NoteSummary; result: FileStamp }[]): GivenNote[] {
    return done.map(({ note, result }) => ({
      id: note.id,
      alone: this.#isAlone(note),
      title: displayTitle(note, currentLocale()),
      before: { path: note.path, stamp: note.stamp },
      wrote: { path: note.path, stamp: result },
    }));
  }

  /**
   * The undo of a drop on « Favoris » or on a tag: `change` takes back what the drop gave to each note (`items`), read as
   * the library holds it now (null: nothing to take back, the note no longer has it). A note that is no longer in the library,
   * or that cannot be written, is listed and stays as it is; the others are done. Says what became of the notes.
   */
  private async takeBack(
    items: GivenNote[],
    key: string,
    params: Record<string, string>,
    change: (note: NoteSummary) => Promise<FileStamp> | null,
  ): Promise<void> {
    const failed: BatchFailure[] = [];
    const done: string[] = [];
    this.error = null;
    try {
      await this.inOrder(async () => {
        const { notes } = await api.libraryList();
        for (const item of items) {
          const expected = this.activity.versions.latest(item.wrote);
          // The file that got it: under its id only if no other file had it (a conflict copy carries the same).
          const same = notes.filter((note) => note.id === item.id);
          const note = same.find((one) => one.path === expected.path) ?? (item.alone && same.length === 1 ? same[0] : undefined);
          if (!note) {
            failed.push({ path: item.id, title: item.title, message: t('library.undoGone') });
            continue;
          }
          try {
            const stamp = await change(note);
            if (stamp) {
              const untouched = note.path === expected.path && sameStamp(note.stamp, expected.stamp);
              // Changed since by a later action: that action's undo finds its note, without what this one took back.
              this.activity.versions.handOver(untouched ? item.before : note, { path: note.path, stamp });
            }
            done.push(item.title);
          } catch (error) {
            failed.push({ path: note.path, title: item.title, message: errorMessage(error) });
          }
        }
      });
    } catch (error) {
      this.activity.refused(t(`${key}.undoError`, { message: errorMessage(error) }));
      return;
    }
    if (failed.length > 0) this.activity.failures = { heading: tn(`${key}.undoFailed`, failed.length), items: failed };
    if (done.length > 0) this.activity.undone(tn(`${key}.undone`, done.length, { title: done[0], ...params }));
  }

  private draggedNotes(): NoteSummary[] {
    return this.dragPaths.map((p) => this.notes.find((n) => n.path === p)).filter((n): n is NoteSummary => n !== undefined);
  }

  // --- Thumbnails ----------------------------------------------------------------------------

  thumbnail(path: string, stamp: FileStamp): Promise<string | null> {
    const key = `${path}|${stamp.modified.secs_since_epoch}.${stamp.modified.nanos_since_epoch}|${stamp.len}`;
    let found = this.thumbnails.get(key);
    if (!found) {
      found = api
        .noteThumbnail(path, stamp)
        .catch(() => {
          // A file held for a moment (a sync, an antivirus): the card asks again the next time it is refreshed.
          this.thumbnails.delete(key);
          return null;
        })
        .then((url) => {
          // Only what is still cached counts (the entry may have been evicted meanwhile).
          if (url !== null && this.thumbnails.has(key) && !this.thumbnailChars.has(key)) {
            this.thumbnailChars.set(key, url.length);
            this.thumbnailTotal += url.length;
            this.trimThumbnails();
          }
          return url;
        });
      this.thumbnails.set(key, found);
      this.trimThumbnails();
    }
    return found;
  }

  /** Drops the oldest pictures beyond what the library needs and the memory budget allows. */
  private trimThumbnails(): void {
    const limit = Math.min(Math.max(THUMBNAIL_CACHE_MIN, this.notes.length + 100), THUMBNAIL_CACHE_MAX);
    while (
      this.thumbnails.size > 1 &&
      (this.thumbnails.size > limit || this.thumbnailTotal > THUMBNAIL_CACHE_CHARS)
    ) {
      const oldest = this.thumbnails.keys().next().value;
      if (oldest === undefined) break;
      this.thumbnails.delete(oldest);
      this.thumbnailTotal -= this.thumbnailChars.get(oldest) ?? 0;
      this.thumbnailChars.delete(oldest);
    }
  }

  // --- Operations on notes -------------------------------------------------------------------

  #creating = false;

  /** Creates a note in the current binder and returns it; asked again while one is being made, it makes none (an empty note nobody opens). */
  async createNote(): Promise<NoteSummary | undefined> {
    if (this.#creating) return undefined;
    this.#creating = true;
    try {
      return await this.run(() => api.createNote(this.currentBinder, ''));
    } finally {
      this.#creating = false;
    }
  }

  /** Creates a binder in `parent` (`''` is the root); the error (a name taken, say) goes back to the caller, which shows it by the name field. */
  async createBinder(parent: string, name: string): Promise<void> {
    this.error = null;
    try {
      await api.createBinder(parent ? `${parent}/${name.trim()}` : name.trim());
    } finally {
      // Refused too: a binder of that name, made outside Ardoise, may not be in the list yet.
      await this.refresh();
    }
  }

  /**
   * Moves notes into `binder` (`''` is the root): every way of moving goes through here (a drop on the sidebar, « Déplacer
   * vers… »). The notice says where they went and offers « Annuler », which puts each back in the binder it came from
   * (`undoMove`): the step is kept beyond the notice (Ctrl+Z), and it does not depend on the view, since the notes leave
   * the binder being shown. Notes that could not move are listed.
   */
  async moveNotes(paths: string[], binder: string): Promise<void> {
    const locale = currentLocale();
    const where = this.#following(this.#listed(paths));
    this.clearSelection();
    this.activity.dismissFailures();
    let asked: NoteSummary[] = [];
    let memory = new Map<string, OrderMemory>();
    const done = await this.runInOrder(() => {
      const now = paths.map(where);
      asked = this.#listed(now);
      memory = rememberOrders(asked, this.notes, this.listing?.orders ?? {}, locale);
      return api.moveNotes(now, binder);
    });
    if (!done) return;
    const byPath = new Map(asked.map((note) => [note.path, note]));
    this.activity.listFailures(tn('library.move.failed', done.failed.length), done.failed, (path) => {
      const note = byPath.get(path);
      return note ? displayTitle(note, locale) : fileNameOf(path);
    });
    const moved: MovedNote[] = [];
    for (const { from, to, stamp } of done.moved) {
      const note = byPath.get(from);
      // A note already there stays (from = to); one whose new stamp is unknown cannot be checked by the undo.
      if (!note || from === to || !stamp) continue;
      moved.push({ id: note.id, title: displayTitle(note, locale), binder: note.binder, from, to, stamp });
    }
    if (moved.length === 0) return;
    const step: BinderMove = { moved, target: binder, memory };
    this.activity.show(
      tn('library.move.done', moved.length, { title: moved[0].title, binder: this.binderName(binder) }),
      () => this.undoMove(step),
      { keep: true },
    );
  }

  /** The notes the library lists at `paths`. */
  #listed(paths: string[]): NoteSummary[] {
    return paths.flatMap((path) => this.notes.filter((note) => note.path === path));
  }

  /** What the notices call a binder: its path, and for the root what the move panel calls it. */
  private binderName(binder: string): string {
    return binder === '' ? t('library.root') : binder;
  }

  /**
   * Ctrl+Z or « Annuler » after a move: each note goes back to the binder it came from, under its file name, if its file
   * is still the one that was moved (a note changed, moved again, trashed or deleted since stays, and is listed with
   * the reason; the others of the step still go back). A name taken in the source binder gives a numbered name, a
   * binder deleted meanwhile is made again: both are said. The note also gets its place back in the source binder's
   * free order (`placeBack`) and leaves the target's order, through the queue of the order writes, over the order
   * the library holds (never over a newer one: an order that changed meanwhile keeps the note at the end of its binder).
   * Says what became of the notes.
   */
  private undoMove(step: BinderMove): Promise<void> {
    return this.inOrder(async () => {
      this.#orderWrites += 1;
      this.#orderEpoch += 1;
      const run = this.#orderChain.then(async () => {
        try {
          await this.#putBack(step);
        } catch (error) {
          this.activity.refused(t('library.move.undoError', { message: errorMessage(error) }));
        }
      });
      this.#orderChain = run;
      await run;
      this.#orderWrites -= 1;
      this.#orderEpoch += 1;
      if (this.#orderWrites === 0) await this.refresh();
    }, false);
  }

  async #putBack(step: BinderMove): Promise<void> {
    const locale = currentLocale();
    const existed = new Set(this.listing?.binders ?? []);
    const { versions } = this.activity;
    const now = step.moved.map((note) => ({ note, ...versions.latest({ path: note.to, stamp: note.stamp }) }));
    const byWhere = new Map(now.map((item) => [item.path, item]));
    const done = await api.moveNotesBack(now.map(({ note, path, stamp }) => ({ path, stamp, original: note.from })));
    const returned = done.moved.flatMap(({ from, to, stamp }) => {
      const item = byWhere.get(from);
      if (!item) return [];
      // A move does not rewrite the file: before it, the note had the stamp it had after it.
      versions.handOver({ path: item.note.from, stamp: item.note.stamp }, { path: to, stamp: stamp ?? item.stamp });
      return [{ note: item.note, to }];
    });
    const failed: BatchFailure[] = done.failed.map(({ path, error }) => ({
      path,
      title: byWhere.get(path)?.note.title ?? fileNameOf(path),
      message:
        error.code === 'noteConflict'
          ? t('library.move.changed')
          : error.code === 'noteNotFound'
            ? t('library.move.gone')
            : errorMessage(error),
    }));
    if (failed.length > 0) this.activity.failures = { heading: tn('library.move.undoFailed', failed.length), items: failed };
    if (returned.length === 0) return;

    // Their places in the free orders: the source binders get them back, the target forgets them.
    const fresh = await api.libraryList();
    const atEnd = new Set<string>();
    for (const binder of new Set(returned.map(({ note }) => note.binder))) {
      const ids = returned.filter(({ note }) => note.binder === binder).map(({ note }) => note.id);
      const held = fresh.orders[binder];
      const placement = placeBack(step.memory.get(binder), ids, held, fresh.notes.filter((note) => note.binder === binder), locale);
      if (placement.kind !== 'write' || !held) continue;
      try {
        await api.setBinderOrder(binder, placement.ids, held);
        for (const id of placement.atEnd) atEnd.add(id);
      } catch {
        // The order changed again meanwhile, or cannot be written: the notes come back after the listed ones, and nothing is lost.
      }
    }
    const heldTarget = fresh.orders[step.target];
    const without = withoutIds(heldTarget, returned.map(({ note }) => note.id));
    if (without && heldTarget) {
      try {
        await api.setBinderOrder(step.target, without, heldTarget);
      } catch {
        // An id of a note that left stays listed, which does no harm: the order ignores it.
      }
    }

    const binders = [...new Set(returned.map(({ note }) => note.binder))];
    let message =
      binders.length === 1
        ? tn('library.move.undone', returned.length, { title: returned[0].note.title, binder: this.binderName(binders[0]) })
        : tn('library.move.undoneMixed', returned.length);
    const renamed = returned.filter(({ note, to }) => fileNameOf(to) !== fileNameOf(note.from));
    if (renamed.length > 0) message += ` ${tn('library.move.renamed', renamed.length, { name: fileNameOf(renamed[0].to) })}`;
    const made = binders.filter((binder) => binder !== '' && !existed.has(binder));
    if (made.length > 0) message += ` ${tn('library.move.recreated', made.length, { binder: made[0] })}`;
    if (atEnd.size > 0) message += ` ${tn('library.move.atEnd', atEnd.size)}`;
    this.activity.undone(message);
  }

  /** Puts notes in the trash; those already on their way there (Delete pressed twice) are not asked again. */
  async trashNotes(paths: string[]): Promise<void> {
    const wanted = paths.filter((path) => !this.#trashing.has(path));
    if (wanted.length === 0) return;
    for (const path of wanted) this.#trashing.add(path);
    const where = this.#following(this.#listed(wanted));
    this.activity.dismissFailures();
    const titles = new Map<string, string>();
    try {
      const done = await this.runInOrder(() => {
        const now = wanted.map(where);
        for (const path of now) titles.set(path, this.titleOf(path));
        return api.trashNotes(now);
      });
      if (!done) return;
      // The notes that could not go stay selected, ready for another try.
      const gone = new Set(done.trashed.map((t) => t.path));
      this.selected = this.selected.filter((p) => !gone.has(p));
      this.activity.trashed(done, (path) => titles.get(path) ?? path);
    } finally {
      for (const path of wanted) this.#trashing.delete(path);
    }
  }

  /**
   * Writes a copy of each note next to it (same binder and date, `(copie)` after the title) one after the other, with
   * progress; offers to delete the copies.
   */
  async duplicateNotes(notes: NoteSummary[]): Promise<void> {
    this.error = null;
    await this.activity.duplicate(
      notes.map((note) => ({ path: note.path, title: displayTitle(note, currentLocale()) })),
      t('library.duplicate.word'),
      this.#following(notes),
    );
  }

  /** Opens the summary of `binder`. */
  openSummary(binder: string): void {
    this.summaryBinder = binder;
  }

  closeSummary(): void {
    this.summaryBinder = null;
  }

  /** Opens « Changer la date… » on `note`. */
  openDate(note: NoteSummary): void {
    this.dateNote = note;
  }

  closeDate(): void {
    this.dateNote = null;
  }

  /**
   * Sets the creation date of `note` (Unix milliseconds) and offers to put the old one back. The error, if any, goes
   * back to the caller (the dialog shows it).
   */
  async setCreated(note: NoteSummary, created: number): Promise<void> {
    const current = this.#follow(note);
    const { now, wrote } = await this.inOrder(async () => {
      const now = current();
      const wrote = await api.setNoteCreated(now.path, created, now.stamp);
      this.#renamed(now.path, wrote.path);
      return { now, wrote };
    });
    this.activity.dateChanged(displayTitle(now, currentLocale()), now.created, now, wrote);
  }

  /** Turns each note a quarter turn, as the editor does; offers to turn them back. */
  async turnNotes(notes: NoteSummary[], direction: TurnDirection): Promise<void> {
    this.error = null;
    await this.activity.turn(
      notes.map((note) => ({ path: note.path, title: displayTitle(note, currentLocale()) })),
      direction,
      this.#following(notes),
    );
  }

  // --- Binders (milestone M10) ----------------------------------------------------------------

  /**
   * Renames a binder; the view follows it. Returns its new path; the error (a name taken, say)
   * goes back to the caller, which shows it by the name field.
   */
  async renameBinder(binder: string, name: string): Promise<string> {
    this.error = null;
    return this.inOrder(async () => {
      await this.#orderChain;
      const renamed = await api.renameBinder(binder, name.trim());
      const view = this.view;
      if (view.kind === 'binder' && isInBinder(view.binder, binder)) {
        this.view = { kind: 'binder', binder: renamed + view.binder.slice(binder.length) };
      }
      return renamed;
    });
  }

  /**
   * Deletes a binder: its notes go to the trash (restorable to it), then its empty folders go. Their free orders go with
   * them: the undo puts them back after the notes.
   */
  async deleteBinder(binder: string, name: string): Promise<void> {
    let orders: [string, string[]][] = [];
    this.activity.dismissFailures();
    const done = await this.runInOrder(async () => {
      await this.#orderChain;
      orders = Object.entries(this.listing?.orders ?? {}).filter(([of]) => isInBinder(of, binder));
      const deleted = await api.deleteBinder(binder);
      if (this.view.kind === 'binder' && isInBinder(this.view.binder, binder)) this.view = { kind: 'all' };
      return deleted;
    });
    if (done) this.activity.binderDeleted(binder, name, done, () => this.#putOrdersBack(orders));
  }

  /**
   * Writes back the free orders of a binder brought back and of its sub-binders. A binder that has an order already (its
   * folder was kept, or someone arranged it since) keeps it, and one that did not come back has none to get. Returns why an
   * order could not be written, or null.
   */
  async #putOrdersBack(orders: [string, string[]][]): Promise<string | null> {
    let refusal: string | null = null;
    for (const [binder, ids] of orders) {
      try {
        await api.setBinderOrder(binder, ids, []);
      } catch (error) {
        const code = typeof error === 'object' && error !== null && 'code' in error ? error.code : null;
        if (code !== 'orderChanged' && code !== 'binderNotFound') refusal ??= errorMessage(error);
      }
    }
    return refusal;
  }

  private titleOf(path: string): string {
    const note = this.notes.find((n) => n.path === path);
    return note ? displayTitle(note, currentLocale()) : path;
  }

  async toggleFavorite(note: NoteSummary): Promise<void> {
    const current = this.#follow(note);
    await this.runInOrder(() => {
      const now = current();
      return api.setNoteFavorite(now.path, !now.favorite, now.stamp);
    });
  }

  async setFavorite(notes: NoteSummary[], favorite: boolean): Promise<void> {
    await this.each(
      notes.filter((n) => n.favorite !== favorite),
      (note) => api.setNoteFavorite(note.path, favorite, note.stamp),
    );
  }

  /** Adds `tags` (text such as `a, b`) to each note. */
  async addTags(notes: NoteSummary[], text: string): Promise<void> {
    const added = parseTags(text);
    if (added.length === 0) return;
    await this.each(notes, (note) => {
      const tags = mergeTags(note.tags, added);
      return tags.length === note.tags.length ? Promise.resolve(note.stamp) : api.setNoteTags(note.path, tags, note.stamp);
    });
  }

  async removeTag(notes: NoteSummary[], tag: string): Promise<void> {
    await this.each(
      notes.filter((n) => n.tags.some((t) => sameTag(t, tag))),
      (note) =>
        api.setNoteTags(
          note.path,
          note.tags.filter((t) => !sameTag(t, tag)),
          note.stamp,
        ),
    );
  }

  /** Renames a note; returns its new path. The selection follows it. */
  async retitle(note: NoteSummary, title: string): Promise<string | undefined> {
    const current = this.#follow(note);
    return this.runInOrder(async () => {
      const now = current();
      const { path } = await api.retitleNote(now.path, title.trim(), now.stamp);
      this.#renamed(now.path, path);
      return path;
    });
  }

  /**
   * The file `from` is now `to`: a note still selected stays so. To be called before the library is listed again, which
   * drops from the selection the paths that are gone.
   */
  #renamed(from: string, to: string): void {
    if (this.isSelected(from)) this.selected = this.selected.map((path) => (path === from ? to : path));
    if (this.anchor === from) this.anchor = to;
  }

  // --- Trash ---------------------------------------------------------------------------------

  async restore(id: string): Promise<void> {
    await this.run(() => api.trashRestore(id));
  }

  async purge(id: string): Promise<void> {
    await this.run(() => api.trashPurge(id));
  }

  /**
   * Deletes for good the entries the user confirmed, one by one: a note trashed meanwhile
   * (on another PC, say) stays in the trash instead of being deleted unseen.
   */
  async emptyTrash(ids: string[]): Promise<void> {
    this.error = null;
    let first: string | null = null;
    for (const id of ids) {
      try {
        await api.trashPurge(id);
      } catch (error) {
        first ??= errorMessage(error);
      }
    }
    if (first) this.error = first;
    await this.refresh();
  }
}
